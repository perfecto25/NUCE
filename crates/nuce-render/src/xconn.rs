//! The display/window handle pair given to wgpu.
//!
//! On X11 (Linux) the Vulkan surface is created on a **private X connection** instead of the
//! window system's. Reason: Mesa's WSI (`x11_manage_event_queue`) blocks in
//! `xcb_wait_for_special_event` on the connection it was given; reading the socket there moves
//! ordinary events (`ClientMessage` close requests, `ConfigureNotify` resizes) into xcb's queue
//! without waking winit's poll loop, which checks `XPending` and then sleeps in `epoll` without
//! a timeout. Those events would then sit unprocessed until the next unrelated socket activity,
//! which broke clean shutdown and resize handling. A separate connection keeps Mesa's reads away
//! from winit's events.
//!
//! On other platforms (and when the private connection cannot be opened) the window's own handles
//! are used unchanged.

use std::sync::Arc;

use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle,
};

#[cfg(target_os = "linux")]
mod x11 {
    use std::ffi::{c_char, c_int, c_void};
    use std::ptr::NonNull;

    use raw_window_handle::RawDisplayHandle;

    type OpenFn = unsafe extern "C" fn(*const c_char) -> *mut c_void;
    type NameFn = unsafe extern "C" fn(*mut c_void) -> *const c_char;
    type CloseFn = unsafe extern "C" fn(*mut c_void) -> c_int;

    /// A private Xlib connection, closed on drop (`XCloseDisplay`). The library stays loaded
    /// for as long as the connection lives.
    pub struct OwnDisplay {
        _lib: libloading::Library,
        pub(super) display: NonNull<c_void>,
        pub(super) screen: c_int,
        close: CloseFn,
    }

    // SAFETY: sharing this `Display*` across threads is sound because:
    // - the window system (winit) has already called `XInitThreads` process-wide before any
    //   Xlib call, so our `XOpenDisplay` returns a thread-locked `Display` (this relies on the
    //   caller's window system having done so; `nuce-render` is generic over `W`);
    // - Mesa's Vulkan WSI uses the connection only through `XGetXCBConnection`, and xcb is
    //   thread-safe;
    // - we ourselves only call `XCloseDisplay`, exactly once, when the last `Arc` drops.
    unsafe impl Send for OwnDisplay {}
    unsafe impl Sync for OwnDisplay {}

    impl Drop for OwnDisplay {
        fn drop(&mut self) {
            // SAFETY: `display` came from `XOpenDisplay` and is closed exactly once.
            unsafe { (self.close)(self.display.as_ptr()) };
        }
    }

    impl OwnDisplay {
        /// Open a second connection to the server `theirs` is connected to. `None` if the
        /// handle is not Xlib or the connection cannot be opened.
        pub fn open_like(theirs: RawDisplayHandle) -> Option<Self> {
            let RawDisplayHandle::Xlib(x) = theirs else {
                return None;
            };
            let theirs = x.display?;
            // SAFETY: the symbols have the documented Xlib signatures; `theirs` is the live
            // display of the window, valid for the duration of this call.
            unsafe {
                let lib = libloading::Library::new("libX11.so.6").ok()?;
                let open: OpenFn = *lib.get(b"XOpenDisplay\0").ok()?;
                let name: NameFn = *lib.get(b"XDisplayString\0").ok()?;
                let close: CloseFn = *lib.get(b"XCloseDisplay\0").ok()?;
                let display = NonNull::new(open(name(theirs.as_ptr())))?;
                Some(Self {
                    _lib: lib,
                    display,
                    screen: x.screen,
                    close,
                })
            }
        }
    }
}

/// The window's window handle, plus (on X11) the display handle of a private connection.
///
/// Every clone shares the connection through an `Arc`: it is closed when the last user (the
/// wgpu instance, the surface and its recreate closure) is gone. wgpu drops a surface's
/// swapchain before the handle source it holds, so the connection outlives the teardown.
pub struct Target<W> {
    window: Arc<W>,
    #[cfg(target_os = "linux")]
    own: Option<Arc<x11::OwnDisplay>>,
}

impl<W> Clone for Target<W> {
    fn clone(&self) -> Self {
        Self {
            window: self.window.clone(),
            #[cfg(target_os = "linux")]
            own: self.own.clone(),
        }
    }
}

impl<W> std::fmt::Debug for Target<W> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Target")
    }
}

impl<W: HasDisplayHandle> Target<W> {
    /// Wrap `window`; on X11 this opens the private connection (so call it outside of timed
    /// GPU initialization). Falls back to the window's own handles with a warning.
    pub fn new(window: &Arc<W>) -> Self {
        #[cfg(target_os = "linux")]
        {
            let own = window.display_handle().ok().and_then(|h| {
                let raw = h.as_raw();
                if !matches!(raw, raw_window_handle::RawDisplayHandle::Xlib(_)) {
                    return None;
                }
                let own = x11::OwnDisplay::open_like(raw);
                if own.is_none() {
                    eprintln!(
                        "nuce: warning: could not open a private X connection; using the window's"
                    );
                }
                own
            });
            Self {
                window: window.clone(),
                own: own.map(Arc::new),
            }
        }
        #[cfg(not(target_os = "linux"))]
        Self {
            window: window.clone(),
        }
    }
}

impl<W: HasDisplayHandle> HasDisplayHandle for Target<W> {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        #[cfg(target_os = "linux")]
        if let Some(d) = &self.own {
            let raw = raw_window_handle::RawDisplayHandle::Xlib(
                raw_window_handle::XlibDisplayHandle::new(Some(d.display), d.screen),
            );
            // SAFETY: the connection lives as long as `self` (it is held by the `Arc`).
            return Ok(unsafe { DisplayHandle::borrow_raw(raw) });
        }
        self.window.display_handle()
    }
}

impl<W: HasWindowHandle> HasWindowHandle for Target<W> {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        self.window.window_handle()
    }
}
