//! Windowing, CLI and process-level platform services for Nuce (no GPU code).
//!
//! * [`cli`]: command-line parsing (lexopt) and exit codes.
//! * [`window`]: the main window and event loop, driven through the [`window::App`] trait so
//!   that a renderer (which only needs a raw window handle) can be attached by the binary.

pub mod cli;
pub mod window;

pub use window::{App, FramePresented, MAX_CONSECUTIVE_SKIPS, PhysicalSize, Waker, Window, run};
