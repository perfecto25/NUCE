//! Nuce's GPU renderer: wgpu quad and glyph pipelines, a glyph atlas, cosmic-text shaping and a
//! flat scene API in logical pixels. It draws to a window surface (given as a raw window
//! handle, so this crate has no windowing dependency) or to an offscreen RGBA8 image.

mod atlas;
pub mod codicon;
mod error;
mod fonts;
mod gpu;
mod lookup;
mod renderer;
mod scene;
mod surface;
mod xconn;

pub use error::RenderError;
pub use fonts::{
    BUNDLED_DEFAULT_FAMILY, BUNDLED_DEFAULT_FONT, FontConfig, FontDefaults, FontLoader, FontOrigin,
    FontSource, Fonts, GlyphCluster, GlyphInfo, ResolvedDefaults, SystemFallback, Waker,
};
pub use gpu::{AdapterKind, ENV_FORCE_NO_ADAPTER, ENV_FORCE_SOFTWARE, GpuOptions, GpuTimings};
pub use lookup::{ENV_FORCE_LOOKUP_FAILURE, Hit, lookup};
pub use renderer::{FrameStatus, Image, Renderer, RendererOptions, RendererTimings};
pub use scene::{Color, Item, Rect, Scene, SpanStyle, TextStyle};
