//! Renderer errors.

use std::fmt;

/// Why the renderer could not be created or could not draw.
#[derive(Debug)]
pub enum RenderError {
    /// No graphics adapter (hardware or software) is available.
    NoAdapter,
    /// The logical device could not be created.
    Device(String),
    /// The window surface could not be created or used.
    Surface(String),
    /// Reading a rendered image back from the GPU failed.
    Readback(String),
}

impl RenderError {
    /// Message printed to stderr by the application for [`RenderError::NoAdapter`].
    pub const NO_ADAPTER_MESSAGE: &'static str = "no compatible graphics adapter found";
}

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RenderError::NoAdapter => f.write_str(Self::NO_ADAPTER_MESSAGE),
            RenderError::Device(e) => write!(f, "failed to create graphics device: {e}"),
            RenderError::Surface(e) => write!(f, "graphics surface error: {e}"),
            RenderError::Readback(e) => write!(f, "image readback failed: {e}"),
        }
    }
}

impl std::error::Error for RenderError {}
