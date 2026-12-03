//! The application: owns the renderer and draws the placeholder scene.

use std::io::Write;
use std::sync::Arc;

use crate::measure::{ProcessStart, Report};
use nuce_platform::{App, FramePresented, PhysicalSize, Waker, Window};
use nuce_render::{
    Color, FontConfig, FontLoader, FrameStatus, Rect, RenderError, Renderer, RendererOptions,
    Scene, TextStyle, codicon,
};

/// Editor background (VS Code Dark Modern `editor.background`).
const BACKGROUND: Color = Color::hex(0x001F_1F1F);

pub struct NuceApp {
    /// Font worker, started before the event loop so it overlaps window and GPU setup.
    fonts: Option<FontLoader>,
    renderer: Option<Renderer>,
    report: bool,
    /// Wakes the event loop from the font-discovery worker.
    waker: Option<Waker>,
    /// `--measure-startup`: the process start; `None` in normal runs.
    measure: Option<ProcessStart>,
    /// Set once the measurement was printed; ends the event loop.
    done: bool,
}

impl NuceApp {
    pub fn new(measure: Option<ProcessStart>) -> Self {
        Self {
            fonts: Some(FontLoader::spawn(FontConfig::default())),
            renderer: None,
            report: std::env::var_os("NUCE_TEST_REPORT").is_some_and(|v| v == "1"),
            waker: None,
            measure,
            done: false,
        }
    }

    /// Placeholder scene until the workbench exists: a bordered panel, a label and an icon.
    fn scene() -> Scene {
        let mut scene = Scene::new(BACKGROUND);
        let panel = Rect::new(24.0, 24.0, 220.0, 72.0);
        scene.rect_with_border(panel, Color::hex(0x0025_2526), 1.0, Color::hex(0x002B_2B2B));
        scene.icon(
            codicon::code_point("files").unwrap_or('\u{eaf0}'),
            Rect::new(32.0, 32.0, 56.0, 56.0),
            24.0,
            Color::hex(0x00CC_CCCC),
        );
        scene.text(
            100.0,
            64.0,
            "Nuce",
            &TextStyle::new("monospace", 14.0, Color::hex(0x00CC_CCCC)),
        );
        scene
    }
}

fn fail(e: &RenderError) -> ! {
    eprintln!("nuce: {e}");
    std::process::exit(1);
}

impl App for NuceApp {
    fn on_window_created(&mut self, window: &Arc<Window>) {
        let Some(fonts) = self.fonts.take() else {
            return;
        };
        let size = window.inner_size();
        let waker = self.waker.clone();
        let options = RendererOptions {
            waker: waker.map(|w| -> nuce_render::Waker { Arc::new(move || w.wake()) }),
            ..RendererOptions::default()
        };
        match Renderer::new_for_window(window, (size.width, size.height), fonts, options) {
            Ok(r) => {
                if self.report {
                    let info = r.adapter_info();
                    println!("adapter kind={:?} name={}", r.adapter_kind(), info.name);
                }
                self.renderer = Some(r);
            }
            // No adapter at all (or no usable device): report and exit 1 instead of panicking.
            Err(e) => fail(&e),
        }
    }

    fn exit_requested(&self) -> bool {
        self.done
    }

    fn on_waker(&mut self, waker: Waker) {
        self.waker = Some(waker);
    }

    fn on_resized(&mut self, size: PhysicalSize<u32>, _scale_factor: f64) {
        if let Some(r) = &mut self.renderer {
            r.resize((size.width, size.height));
        }
    }

    fn on_redraw(&mut self, size: PhysicalSize<u32>, scale_factor: f64) -> FramePresented {
        let Some(r) = &mut self.renderer else {
            return FramePresented::Presented;
        };
        match r.render_window(&Self::scene(), (size.width, size.height), scale_factor) {
            Ok(FrameStatus::Presented { width, height }) => {
                // Right after present returned: the first_frame_ms timestamp.
                let presented_at = std::time::Instant::now();
                if let Some(start) = self.measure.filter(|_| !self.done) {
                    let report = Report::new(
                        start.elapsed_at(presented_at),
                        r.timings().gpu.gpu_init,
                        r.adapter_kind(),
                    );
                    let mut out = std::io::stdout().lock();
                    let _ = out.write_all(report.render().as_bytes());
                    let _ = out.flush();
                    self.done = true;
                }
                if self.report {
                    println!("frame n={} size={width}x{height}", r.frames_presented());
                    if r.frames_presented() == 1 {
                        let t = r.timings();
                        let (defaults, enumerated) = {
                            let f = r.fonts();
                            (f.defaults().clone(), f.full_enumeration_happened())
                        };
                        println!(
                            "fonts monospace={:?} ui={:?} full_enumeration={enumerated}",
                            defaults.monospace, defaults.ui
                        );
                        println!(
                            "startup gpu_init_ms={:.1} font_init_ms={:.1}",
                            t.gpu.gpu_init.as_secs_f64() * 1000.0,
                            t.font_init.map_or(-1.0, |d| d.as_secs_f64() * 1000.0),
                        );
                    }
                }
                FramePresented::Presented
            }
            // Nothing to draw (minimized): do not make the platform spin on redraws.
            // Not visible (minimized/hidden/covered): report Presented so the window gets shown
            // instead of being retried forever. Trade-off (macOS Metal reports Occluded for a
            // still-hidden window): it may appear briefly unpainted and is painted when the
            // platform redraws on Occluded(false).
            Ok(FrameStatus::ZeroSized | FrameStatus::Occluded) => FramePresented::Presented,
            Ok(FrameStatus::Skipped) => FramePresented::Skipped,
            Err(e) => fail(&e),
        }
    }
}
