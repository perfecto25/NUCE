//! Shared helpers for the integration tests.
#![allow(dead_code)] // each test binary uses a subset

use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use nuce_render::{
    FontConfig, FontLoader, FontSource, GpuOptions, Image, RenderError, Renderer, RendererOptions,
    SystemFallback,
};

pub fn golden_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

pub const SANS: &str = "Noto Sans";
pub const MONO: &str = "Noto Sans Mono";

/// The vendored OFL/Apache test fonts: UI sans and monospace (main dir), plus CJK, Arabic and
/// color emoji (`extra/`).
pub fn main_fonts() -> Vec<PathBuf> {
    let d = golden_dir().join("fonts");
    vec![
        d.join("NotoSans-Regular-subset.ttf"),
        d.join("NotoSansMono-Regular-subset.ttf"),
    ]
}

/// Bold and italic faces for styled-run tests: Noto Sans Mono Bold, Noto Sans Bold, Noto Sans
/// Italic and Noto Sans Bold Italic. Noto Sans Mono has no italic, and `main_fonts` has no
/// bold, so these exercise both real faces and fallback to the regular one.
pub fn styled_extra_fonts() -> Vec<PathBuf> {
    let d = golden_dir().join("fonts");
    vec![
        d.join("NotoSansMono-Bold-subset.ttf"),
        d.join("NotoSans-Bold-subset.ttf"),
        d.join("NotoSans-Italic-subset.ttf"),
        d.join("NotoSans-BoldItalic-subset.ttf"),
    ]
}

pub fn extra_fonts_dir() -> PathBuf {
    golden_dir().join("fonts/extra")
}

pub fn extra_fonts() -> Vec<PathBuf> {
    let d = extra_fonts_dir();
    vec![
        d.join("DroidSansFallback-subset.ttf"),
        d.join("NotoSansArabic-Regular-subset.ttf"),
        d.join("NotoColorEmoji-subset.ttf"),
    ]
}

/// Golden font configuration: only the vendored fonts, system fallback disabled, so output
/// never depends on what is installed on the machine.
pub fn golden_fonts() -> FontConfig {
    FontConfig {
        sources: main_fonts()
            .into_iter()
            .chain(extra_fonts())
            .map(FontSource::Path)
            .collect(),
        defaults: None,
        sans_family: SANS.to_owned(),
        monospace_family: MONO.to_owned(),
        system_fallback: SystemFallback::Disabled,
    }
}

/// [`golden_fonts`] plus the bold and italic faces of [`styled_extra_fonts`].
pub fn styled_golden_fonts() -> FontConfig {
    let mut config = golden_fonts();
    config
        .sources
        .extend(styled_extra_fonts().into_iter().map(FontSource::Path));
    config
}

static GPU_LOCK: Mutex<()> = Mutex::new(());

/// Serializes GPU use inside one test binary. The Vulkan loader crashes (SIGSEGV in
/// `SetDebugUtilsObjectNameEXT`) when several instances/devices are created and used by
/// concurrent test threads, so every test that touches the GPU holds this for its duration.
pub fn gpu_lock() -> MutexGuard<'static, ()> {
    GPU_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A renderer that holds the process-wide GPU lock for as long as it lives.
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

/// An offscreen renderer on a software adapter when one exists (deterministic output), else on
/// whatever adapter is available. `None` means no adapter at all (test is skipped).
pub fn renderer(config: FontConfig) -> Option<Held> {
    let lock = gpu_lock();
    let renderer = renderer_unlocked(config)?;
    Some(Held {
        renderer,
        _lock: lock,
    })
}

fn renderer_unlocked(config: FontConfig) -> Option<Renderer> {
    offscreen_software_or_default(config, None)
}

/// An offscreen renderer preferring the software adapter, else the default one (macOS has no
/// software adapter; Windows has WARP). The caller must hold [`gpu_lock`]. `None` means no
/// adapter at all (skipped; a failure when `CI` is set).
pub fn offscreen_software_or_default(
    config: FontConfig,
    waker: Option<nuce_render::Waker>,
) -> Option<Renderer> {
    let software = RendererOptions {
        gpu: GpuOptions {
            force_software: true,
        },
        waker: waker.clone(),
    };
    match Renderer::new_offscreen(FontLoader::spawn(config.clone()), software) {
        Ok(r) => Some(r),
        Err(RenderError::NoAdapter) => {
            let default = RendererOptions {
                gpu: GpuOptions::default(),
                waker,
            };
            match Renderer::new_offscreen(FontLoader::spawn(config), default) {
                Ok(r) => Some(r),
                Err(RenderError::NoAdapter) => {
                    assert!(
                        std::env::var_os("CI").is_none(),
                        "no graphics adapter but CI is set"
                    );
                    eprintln!("skipping: no graphics adapter");
                    None
                }
                Err(e) => panic!("{e}"),
            }
        }
        Err(e) => panic!("{e}"),
    }
}

/// Whether pixel comparison against the committed goldens is meaningful here. The goldens are
/// generated under Mesa lavapipe, so they are only compared on Linux.
pub const GOLDENS_COMPARABLE: bool = cfg!(target_os = "linux");

/// Like [`renderer`] but, on Linux, requires a software adapter (goldens are generated under
/// lavapipe). On macOS and Windows goldens are not compared (see [`GOLDENS_COMPARABLE`]), so the
/// non-comparison assertions run on whatever adapter [`renderer`] finds (WARP if present).
pub fn software_renderer(config: FontConfig) -> Option<Held> {
    let r = renderer(config)?;
    if !GOLDENS_COMPARABLE {
        return Some(r);
    }
    if r.adapter_kind() == nuce_render::AdapterKind::Software {
        Some(r)
    } else {
        assert!(
            std::env::var_os("CI").is_none(),
            "goldens need a software adapter but CI got a hardware one"
        );
        eprintln!("skipping: goldens need a software adapter (lavapipe/WARP)");
        None
    }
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
