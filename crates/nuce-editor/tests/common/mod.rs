//! Shared helpers for the editor's integration tests.
#![allow(dead_code)] // each test binary uses a subset

use nuce_editor::{Editor, EditorOptions};
use nuce_render::{
    BUNDLED_DEFAULT_FAMILY, BUNDLED_DEFAULT_FONT, Color, FontConfig, FontLoader, FontSource, Fonts,
    GpuOptions, Image, Item, RenderError, Renderer, RendererOptions, Scene, SystemFallback,
};
use nuce_text::{Document, Eol};
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

/// Only the bundled Droid Sans Mono, no lookups and no system fallback: output never depends on
/// the machine's fonts.
pub fn font_config() -> FontConfig {
    FontConfig {
        sources: vec![FontSource::Data(Arc::new(BUNDLED_DEFAULT_FONT.to_vec()))],
        defaults: None,
        sans_family: BUNDLED_DEFAULT_FAMILY.to_owned(),
        monospace_family: BUNDLED_DEFAULT_FAMILY.to_owned(),
        system_fallback: SystemFallback::Disabled,
    }
}

pub fn fonts() -> Fonts {
    FontLoader::spawn(font_config()).join(None)
}

/// Default options with the editor font pinned to the bundled font, at the non-macOS metrics
/// (font size 14, line height 19) so geometry never depends on the platform defaults.
pub fn options() -> EditorOptions {
    EditorOptions {
        font_family: vec![BUNDLED_DEFAULT_FAMILY.to_owned()],
        font_size: 14.0,
        line_height: 19.0,
        ..EditorOptions::default()
    }
}

/// A focused editor of `w` x `h` logical pixels at `scale`, already painted once so the font is
/// measured and the layout is final.
pub fn editor(
    text: &str,
    options: EditorOptions,
    size: (f64, f64),
    scale: f64,
    fonts: &mut Fonts,
) -> Editor {
    let mut e = Editor::new(Document::from_text(text, Eol::Lf), options);
    e.set_size(size.0, size.1, scale);
    e.set_focus(true);
    let _ = e.paint(fonts, std::time::Instant::now());
    e
}

/// Like [`editor`] with a color theme by label (for example `Dark Modern`).
pub fn editor_themed(
    text: &str,
    options: EditorOptions,
    size: (f64, f64),
    scale: f64,
    fonts: &mut Fonts,
    theme: &str,
) -> Editor {
    let theme = nuce_syntax::ColorTheme::load(theme).expect("built-in theme");
    let mut e = Editor::with_theme(Document::from_text(text, Eol::Lf), options, theme);
    e.set_size(size.0, size.1, scale);
    e.set_focus(true);
    let _ = e.paint(fonts, std::time::Instant::now());
    e
}

/// A focused editor tokenizing `text` as `language` with the worker in manual mode, painted once
/// (so the viewport is known) and, when `complete`, stepped until every line has tokens.
pub fn syntax_editor(
    text: &str,
    language: &str,
    options: EditorOptions,
    size: (f64, f64),
    fonts: &mut Fonts,
    complete: bool,
) -> Editor {
    let registry = Arc::new(nuce_syntax::Registry::new(vec![Arc::new(
        nuce_syntax::BuiltinSource,
    )]));
    let mut e = Editor::new(Document::from_text(text, Eol::Lf), options);
    e.set_language_with(
        registry,
        &nuce_syntax::LanguageId::new(language),
        nuce_syntax::WorkerMode::Manual,
    );
    e.set_size(size.0, size.1, 1.0);
    e.set_focus(true);
    let _ = e.paint(fonts, std::time::Instant::now());
    if complete {
        finish_tokenizing(&mut e, fonts);
    }
    e
}

/// Steps the manual tokenizer to completion and paints once so its results are applied.
pub fn finish_tokenizing(e: &mut Editor, fonts: &mut Fonts) {
    while e
        .tokenizer_mut()
        .is_some_and(nuce_syntax::TokenizedDocument::run_worker_step)
    {}
    let _ = e.paint(fonts, std::time::Instant::now());
}

// --- scene inspection ---

#[derive(Debug, Clone, Copy)]
pub struct R {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl R {
    pub fn right(&self) -> f64 {
        self.x + self.w
    }
}

/// Filled rectangles of exactly `color`, in draw order.
pub fn fills(scene: &Scene, color: Color) -> Vec<R> {
    scene
        .commands()
        .iter()
        .filter_map(|i| match i {
            Item::Rect {
                rect,
                fill,
                border_width,
                ..
            } if *fill == color && *border_width == 0.0 => Some(R {
                x: f64::from(rect.x),
                y: f64::from(rect.y),
                w: f64::from(rect.w),
                h: f64::from(rect.h),
            }),
            _ => None,
        })
        .collect()
}

/// Border-only rectangles of exactly `color`: `(rect, border width)`.
pub fn borders(scene: &Scene, color: Color) -> Vec<(R, f64)> {
    scene
        .commands()
        .iter()
        .filter_map(|i| match i {
            Item::Rect {
                rect,
                fill,
                border,
                border_width,
            } if *border == color && fill.a == 0 && *border_width > 0.0 => Some((
                R {
                    x: f64::from(rect.x),
                    y: f64::from(rect.y),
                    w: f64::from(rect.w),
                    h: f64::from(rect.h),
                },
                f64::from(*border_width),
            )),
            _ => None,
        })
        .collect()
}

#[derive(Debug, Clone)]
pub struct T {
    pub x: f64,
    pub baseline: f64,
    pub text: String,
    pub color: Color,
}

/// The text items of the scene. A styled run (the editor draws each line as one) is reported
/// with the color of its first span.
pub fn texts(scene: &Scene) -> Vec<T> {
    scene
        .commands()
        .iter()
        .filter_map(|i| match i {
            Item::Text {
                x,
                baseline,
                text,
                style,
            } => Some(T {
                x: f64::from(*x),
                baseline: f64::from(*baseline),
                text: text.clone(),
                color: style.color,
            }),
            Item::StyledText {
                x,
                baseline,
                text,
                spans,
                ..
            } => Some(T {
                x: f64::from(*x),
                baseline: f64::from(*baseline),
                text: text.clone(),
                color: spans.first()?.1.color,
            }),
            _ => None,
        })
        .collect()
}

/// `(x, baseline, text, spans)` of a styled run.
pub type StyledRun = (
    f64,
    f64,
    String,
    Vec<(std::ops::Range<usize>, nuce_render::SpanStyle)>,
);

/// The styled runs of the scene: `(x, baseline, text, spans)`.
pub fn styled_runs(scene: &Scene) -> Vec<StyledRun> {
    scene
        .commands()
        .iter()
        .filter_map(|i| match i {
            Item::StyledText {
                x,
                baseline,
                text,
                spans,
                ..
            } => Some((
                f64::from(*x),
                f64::from(*baseline),
                text.clone(),
                spans.clone(),
            )),
            _ => None,
        })
        .collect()
}

/// Texts drawn in `color` at or right of `min_x`.
pub fn texts_in(scene: &Scene, color: Color, min_x: f64) -> Vec<T> {
    texts(scene)
        .into_iter()
        .filter(|t| t.color == color && t.x >= min_x)
        .collect()
}

pub fn lines_text(n: usize) -> String {
    (0..n).map(|i| format!("line {i}\n")).collect()
}

// --- GPU ---

static GPU_LOCK: Mutex<()> = Mutex::new(());

/// Serializes GPU use inside one test binary (the Vulkan loader crashes when several
/// instances are used from concurrent test threads).
pub fn gpu_lock() -> MutexGuard<'static, ()> {
    GPU_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A renderer that holds the GPU lock for as long as it lives.
pub struct Held {
    // Declared first so the renderer is dropped (device destroyed) before the lock is released.
    renderer: Renderer,
    _lock: MutexGuard<'static, ()>,
}

impl Deref for Held {
    type Target = Renderer;
    fn deref(&self) -> &Renderer {
        &self.renderer
    }
}

impl DerefMut for Held {
    fn deref_mut(&mut self) -> &mut Renderer {
        &mut self.renderer
    }
}

fn offscreen(software: bool) -> Result<Renderer, RenderError> {
    Renderer::new_offscreen(
        FontLoader::spawn(font_config()),
        RendererOptions {
            gpu: GpuOptions {
                force_software: software,
            },
            waker: None,
        },
    )
}

/// An offscreen renderer on a software adapter when there is one, else on any adapter. `None`
/// means no adapter at all: the test is skipped (and fails when `CI` is set).
pub fn renderer() -> Option<Held> {
    let lock = gpu_lock();
    let renderer = match offscreen(true) {
        Ok(r) => r,
        Err(RenderError::NoAdapter) => match offscreen(false) {
            Ok(r) => r,
            Err(RenderError::NoAdapter) => {
                assert!(
                    std::env::var_os("CI").is_none(),
                    "no graphics adapter but CI is set"
                );
                eprintln!("skipping: no graphics adapter");
                return None;
            }
            Err(e) => panic!("{e}"),
        },
        Err(e) => panic!("{e}"),
    };
    Some(Held {
        renderer,
        _lock: lock,
    })
}

/// Goldens are generated under Mesa lavapipe, so they are only compared on Linux.
pub const GOLDENS_COMPARABLE: bool = cfg!(target_os = "linux");

/// Like [`renderer`], but on Linux requires a software adapter (the goldens' source).
pub fn software_renderer() -> Option<Held> {
    let r = renderer()?;
    if !GOLDENS_COMPARABLE || r.adapter_kind() == nuce_render::AdapterKind::Software {
        return Some(r);
    }
    assert!(
        std::env::var_os("CI").is_none(),
        "goldens need a software adapter but CI got a hardware one"
    );
    eprintln!("skipping: goldens need a software adapter (lavapipe)");
    None
}

pub fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

pub fn read_png(path: &Path) -> Image {
    let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).unwrap()));
    let mut reader = decoder.read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    assert_eq!(info.color_type, png::ColorType::Rgba, "{}", path.display());
    buf.truncate(info.buffer_size());
    Image {
        width: info.width,
        height: info.height,
        rgba: buf,
    }
}

pub fn write_png(path: &Path, img: &Image) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let file = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
    let mut enc = png::Encoder::new(file, img.width, img.height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()
        .unwrap()
        .write_image_data(&img.rgba)
        .unwrap();
}

pub fn rgba(c: Color) -> [u8; 4] {
    [c.r, c.g, c.b, c.a]
}
