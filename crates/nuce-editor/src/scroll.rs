//! Scroll state: scroll size, clamping, wheel handling, reveal logic and scrollbar geometry.
//!
//! Mirrors VS Code's `ViewLayout._getContentHeight`, `ScrollableElement`
//! (`SCROLL_WHEEL_SENSITIVITY` = 50) and `ScrollbarState` (`scrollbarState.ts`). MIT, Microsoft
//! Corporation. All values are logical pixels. Positive deltas scroll toward larger offsets
//! (down / right).

use crate::js_round;
use crate::layout::{HORIZONTAL_SCROLLBAR_HEIGHT, VERTICAL_SCROLLBAR_WIDTH};
use crate::options::{EditorOptions, IS_MAC};

/// `SCROLL_WHEEL_SENSITIVITY` in `scrollableElement.ts`.
pub const SCROLL_WHEEL_SENSITIVITY: f64 = 50.0;
/// Minimum slider length.
pub const MIN_SLIDER_LENGTH: f64 = 20.0;

/// Options that affect scrolling.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollParams {
    pub scroll_beyond_last_line: bool,
    /// `scrollBeyondLastColumn` in columns.
    pub scroll_beyond_last_column: f64,
    pub wheel_sensitivity: f64,
    pub fast_scroll_sensitivity: f64,
    /// Wrapping is on: no horizontal scrolling.
    pub wrapping: bool,
    /// Shift does not swap the wheel axes on macOS.
    pub mac: bool,
}

impl ScrollParams {
    #[must_use]
    pub fn from_options(o: &EditorOptions) -> Self {
        Self {
            scroll_beyond_last_line: o.scroll_beyond_last_line,
            scroll_beyond_last_column: f64::from(o.scroll_beyond_last_column),
            wheel_sensitivity: o.mouse_wheel_scroll_sensitivity,
            fast_scroll_sensitivity: o.fast_scroll_sensitivity,
            wrapping: o.word_wrap != crate::options::WordWrap::Off,
            mac: IS_MAC,
        }
    }
}

/// Unit of a wheel delta.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WheelUnit {
    Lines,
    Pixels,
}

/// Slider geometry along one track.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slider {
    pub track_length: f64,
    pub viewport: f64,
    pub scroll_size: f64,
}

impl Slider {
    /// Whether the content overflows (a slider is shown).
    #[must_use]
    pub fn visible(&self) -> bool {
        self.scroll_size > self.viewport && self.track_length > 0.0
    }

    /// Slider length: proportional to viewport / scroll size, at least 20.
    #[must_use]
    pub fn length(&self) -> f64 {
        if !self.visible() {
            return self.track_length;
        }
        js_round(self.track_length * self.viewport / self.scroll_size)
            .max(MIN_SLIDER_LENGTH)
            .min(self.track_length)
    }

    fn ratio(&self) -> f64 {
        let range = self.scroll_size - self.viewport;
        if range <= 0.0 {
            0.0
        } else {
            (self.track_length - self.length()) / range
        }
    }

    /// Slider start along the track for `scroll_pos`.
    #[must_use]
    pub fn position(&self, scroll_pos: f64) -> f64 {
        scroll_pos * self.ratio()
    }

    fn scroll_for_slider_position(&self, slider_pos: f64) -> f64 {
        let ratio = self.ratio();
        if ratio == 0.0 {
            0.0
        } else {
            slider_pos / ratio
        }
    }

    /// Scroll position after dragging the slider by `delta` track pixels from `start_scroll`.
    #[must_use]
    pub fn drag(&self, start_scroll: f64, delta: f64) -> f64 {
        self.scroll_for_slider_position(self.position(start_scroll) + delta)
    }

    /// Scroll position after pressing the track at `point`: the slider centers on it.
    #[must_use]
    pub fn track_press(&self, point: f64) -> f64 {
        self.scroll_for_slider_position(point - self.length() / 2.0)
    }
}

/// Scroll positions and the dimensions they depend on.
#[derive(Clone, Debug, PartialEq)]
pub struct ScrollState {
    top: f64,
    left: f64,
    /// Viewport width for horizontal scrolling (the content width).
    pub viewport_width: f64,
    pub viewport_height: f64,
    pub line_height: f64,
    pub typical_halfwidth: f64,
    view_line_count: u32,
    max_line_width: f64,
    pub params: ScrollParams,
}

impl ScrollState {
    #[must_use]
    pub fn new(params: ScrollParams, line_height: f64, typical_halfwidth: f64) -> Self {
        Self {
            top: 0.0,
            left: 0.0,
            viewport_width: 0.0,
            viewport_height: 0.0,
            line_height,
            typical_halfwidth,
            view_line_count: 1,
            max_line_width: 0.0,
            params,
        }
    }

    #[must_use]
    pub fn top(&self) -> f64 {
        self.top
    }

    #[must_use]
    pub fn left(&self) -> f64 {
        self.left
    }

    #[must_use]
    pub fn view_line_count(&self) -> u32 {
        self.view_line_count
    }

    pub fn set_view_line_count(&mut self, n: u32) {
        self.view_line_count = n.max(1);
        self.clamp();
    }

    pub fn set_viewport(&mut self, width: f64, height: f64) {
        self.viewport_width = width.max(0.0);
        self.viewport_height = height.max(0.0);
        self.clamp();
    }

    /// Records the width of a painted line; the maximum only grows.
    pub fn note_line_width(&mut self, width: f64) {
        if width > self.max_line_width {
            self.max_line_width = width;
        }
    }

    /// Forgets the painted widths (wrap toggle or font change).
    pub fn reset_max_line_width(&mut self) {
        self.max_line_width = 0.0;
        self.clamp();
    }

    /// Scroll width: widest painted line plus `scrollBeyondLastColumn` columns plus the vertical
    /// scrollbar width (`ViewLayout._computeContentWidth`); the viewport width when wrapping.
    #[must_use]
    pub fn scroll_width(&self) -> f64 {
        if self.params.wrapping {
            return self.viewport_width;
        }
        self.max_line_width
            + self.params.scroll_beyond_last_column * self.typical_halfwidth
            + VERTICAL_SCROLLBAR_WIDTH
    }

    /// Scroll height (`ViewLayout._getContentHeight`, no padding). With
    /// `scrollBeyondLastLine` off, a visible horizontal scrollbar adds its height, like VS Code.
    #[must_use]
    pub fn scroll_height(&self) -> f64 {
        let mut h = f64::from(self.view_line_count) * self.line_height;
        if self.params.scroll_beyond_last_line {
            h += (self.viewport_height - self.line_height).max(0.0);
        } else if self.horizontal_scrollbar_visible() {
            h += HORIZONTAL_SCROLLBAR_HEIGHT;
        }
        h
    }

    #[must_use]
    pub fn horizontal_scrollbar_visible(&self) -> bool {
        !self.params.wrapping && self.scroll_width() > self.viewport_width
    }

    #[must_use]
    pub fn vertical_scrollbar_visible(&self) -> bool {
        self.scroll_height() > self.viewport_height
    }

    #[must_use]
    pub fn max_top(&self) -> f64 {
        (self.scroll_height() - self.viewport_height).max(0.0)
    }

    #[must_use]
    pub fn max_left(&self) -> f64 {
        if self.params.wrapping {
            0.0
        } else {
            (self.scroll_width() - self.viewport_width).max(0.0)
        }
    }

    fn clamp(&mut self) {
        self.top = self.top.clamp(0.0, self.max_top());
        self.left = self.left.clamp(0.0, self.max_left());
    }

    pub fn set_top(&mut self, top: f64) {
        self.top = top.clamp(0.0, self.max_top());
    }

    pub fn set_left(&mut self, left: f64) {
        self.left = left.clamp(0.0, self.max_left());
    }

    /// Handles a wheel event. `dx`/`dy` are in notches (`Lines`) or logical pixels (`Pixels`);
    /// positive scrolls down/right. Alt multiplies by `fastScrollSensitivity`; Shift swaps the
    /// axes except on macOS. Returns true when a scroll position changed.
    #[allow(clippy::float_cmp)]
    pub fn wheel(&mut self, dx: f64, dy: f64, unit: WheelUnit, alt: bool, shift: bool) -> bool {
        let (mut dx, mut dy) = (dx, dy);
        // scrollableElement.ts `_onMouseWheel`: Shift converts a purely vertical wheel to
        // horizontal (not on macOS, where the OS already does it).
        if shift && !self.params.mac && dx == 0.0 {
            dx = dy;
            dy = 0.0;
        }
        let mut mul = self.params.wheel_sensitivity;
        if unit == WheelUnit::Lines {
            mul *= SCROLL_WHEEL_SENSITIVITY;
        }
        if alt {
            mul *= self.params.fast_scroll_sensitivity;
        }
        let before = (self.top, self.left);
        self.set_top(self.top + dy * mul);
        self.set_left(self.left + dx * mul);
        before != (self.top, self.left)
    }

    /// `scrollLineUp` / `scrollLineDown`: one line height. Returns true when the position changed.
    #[allow(clippy::float_cmp)]
    pub fn scroll_lines(&mut self, down: bool) -> bool {
        let before = self.top;
        self.set_top(
            self.top
                + if down {
                    self.line_height
                } else {
                    -self.line_height
                },
        );
        before != self.top
    }

    /// Minimal vertical reveal of a whole view line.
    pub fn reveal_line(&mut self, view_line: u32) {
        let top = f64::from(view_line) * self.line_height;
        let bottom = top + self.line_height;
        if top < self.top {
            self.set_top(top);
        } else if bottom > self.top + self.viewport_height {
            self.set_top(bottom - self.viewport_height);
        }
    }

    /// Minimal horizontal reveal of content x (relative to the content start): keeps it within
    /// `[left, left + viewport_width - 14]`. No-op when wrapping.
    pub fn reveal_x(&mut self, x: f64) {
        if self.params.wrapping {
            return;
        }
        let visible = (self.viewport_width - VERTICAL_SCROLLBAR_WIDTH).max(0.0);
        if x < self.left {
            self.set_left(x);
        } else if x > self.left + visible {
            self.set_left(x - visible);
        }
    }

    /// Reveals a position: minimal vertical and horizontal reveal.
    pub fn reveal_position(&mut self, view_line: u32, x: f64) {
        self.reveal_line(view_line);
        self.reveal_x(x);
    }

    /// `revealRangeInCenterIfOutsideViewport`: centers the line vertically unless it is fully
    /// inside the viewport.
    pub fn reveal_line_centered_if_outside(&mut self, view_line: u32) {
        let top = f64::from(view_line) * self.line_height;
        let bottom = top + self.line_height;
        if top >= self.top && bottom <= self.top + self.viewport_height {
            return;
        }
        self.set_top(top + self.line_height / 2.0 - self.viewport_height / 2.0);
    }

    /// `revealRangeInCenter`: centers the line vertically, even if it is already visible.
    pub fn reveal_line_centered(&mut self, view_line: u32) {
        let top = f64::from(view_line) * self.line_height;
        self.set_top(top + self.line_height / 2.0 - self.viewport_height / 2.0);
    }

    /// Vertical slider geometry for a track of `track_length` pixels.
    #[must_use]
    pub fn vertical_slider(&self, track_length: f64) -> Slider {
        Slider {
            track_length,
            viewport: self.viewport_height,
            scroll_size: self.scroll_height(),
        }
    }

    /// Horizontal slider geometry for a track of `track_length` pixels.
    #[must_use]
    pub fn horizontal_slider(&self, track_length: f64) -> Slider {
        Slider {
            track_length,
            viewport: self.viewport_width,
            scroll_size: self.scroll_width(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(lines: u32, height: f64, beyond: bool) -> ScrollState {
        let mut s = ScrollState::new(
            ScrollParams {
                scroll_beyond_last_line: beyond,
                scroll_beyond_last_column: 4.0,
                wheel_sensitivity: 1.0,
                fast_scroll_sensitivity: 5.0,
                wrapping: false,
                mac: false,
            },
            19.0,
            8.0,
        );
        s.set_viewport(800.0, height);
        s.set_view_line_count(lines);
        s
    }

    // spec: editor-view/scrolling
    #[test]
    fn one_wheel_notch() {
        let mut s = state(1000, 400.0, true);
        assert!(s.wheel(0.0, 1.0, WheelUnit::Lines, false, false));
        assert_eq!(s.top(), 50.0);
        // pixel deltas and sensitivity
        s.wheel(0.0, 30.0, WheelUnit::Pixels, false, false);
        assert_eq!(s.top(), 80.0);
        s.params.wheel_sensitivity = 2.0;
        s.wheel(0.0, 1.0, WheelUnit::Lines, false, false);
        assert_eq!(s.top(), 180.0);
    }

    // spec: editor-view/scrolling
    #[test]
    fn fast_scroll_with_alt() {
        let mut s = state(1000, 400.0, true);
        s.wheel(0.0, 1.0, WheelUnit::Lines, true, false);
        assert_eq!(s.top(), 250.0);
    }

    // spec: editor-view/scrolling
    #[test]
    fn scroll_beyond_last_line() {
        let mut s = state(100, 400.0, true);
        s.wheel(0.0, 1000.0, WheelUnit::Lines, false, false);
        assert_eq!(s.top(), 100.0 * 19.0 + (400.0 - 19.0) - 400.0);
        assert_eq!(s.top(), 1881.0);
    }

    // spec: editor-view/scrolling
    #[test]
    fn scroll_beyond_last_line_off() {
        let mut s = state(100, 400.0, false);
        s.wheel(0.0, 1000.0, WheelUnit::Lines, false, false);
        assert_eq!(s.top(), 1500.0);
    }

    // spec: editor-view/scrolling
    #[test]
    fn short_document_does_not_scroll() {
        let mut s = state(5, 400.0, false);
        assert!(!s.wheel(0.0, 1.0, WheelUnit::Lines, false, false));
        assert_eq!(s.top(), 0.0);
    }

    // spec: editor-view/scrolling
    #[test]
    fn shift_swaps_axes_except_on_mac() {
        let mut s = state(1000, 400.0, true);
        s.note_line_width(5000.0);
        s.wheel(0.0, 1.0, WheelUnit::Lines, false, true);
        assert_eq!((s.top(), s.left()), (0.0, 50.0));
        s.params.mac = true;
        s.wheel(1.0, 0.0, WheelUnit::Lines, false, true);
        assert_eq!(s.left(), 100.0);
    }

    // spec: editor-view/scrolling
    #[test]
    fn scroll_width_and_clamping() {
        let mut s = state(10, 400.0, true);
        s.note_line_width(1000.0);
        s.note_line_width(500.0);
        assert_eq!(s.scroll_width(), 1000.0 + 4.0 * 8.0 + 14.0);
        s.set_left(1e9);
        assert_eq!(s.left(), 1046.0 - 800.0);
        s.set_left(-5.0);
        assert_eq!(s.left(), 0.0);
        s.params.wrapping = true;
        assert_eq!(s.max_left(), 0.0);
    }

    // spec: editor-view/scrolling
    #[test]
    fn horizontal_scrollbar_height_counts_without_scroll_beyond_last_line() {
        let mut s = state(100, 400.0, false);
        assert_eq!(s.max_top(), 100.0 * 19.0 - 400.0);
        s.note_line_width(2000.0);
        assert!(s.horizontal_scrollbar_visible());
        assert_eq!(s.max_top(), 100.0 * 19.0 + 12.0 - 400.0);
        assert_eq!(s.scroll_width(), 2000.0 + 32.0 + 14.0);
    }

    // spec: editor-view/scrolling
    #[test]
    fn shift_wheel_with_horizontal_delta_is_not_converted() {
        let mut s = state(1000, 400.0, true);
        s.note_line_width(5000.0);
        s.wheel(1.0, 1.0, WheelUnit::Lines, false, true);
        assert_eq!((s.top(), s.left()), (50.0, 50.0));
    }

    // spec: editor-view/scrolling
    #[test]
    fn scroll_line_up_down_does_not_need_cursors() {
        let mut s = state(100, 400.0, true);
        assert!(s.scroll_lines(true));
        assert_eq!(s.top(), 19.0);
        assert!(s.scroll_lines(false));
        assert!(!s.scroll_lines(false));
        assert_eq!(s.top(), 0.0);
    }

    // spec: editor-view/revealing-the-primary-cursor
    #[test]
    fn moving_down_past_the_bottom() {
        let mut s = state(1000, 40.0 * 19.0, true);
        s.reveal_line(39);
        assert_eq!(s.top(), 0.0);
        s.reveal_line(40);
        assert_eq!(s.top(), 41.0 * 19.0 - 760.0);
        // above the viewport: becomes the top line
        s.set_top(500.0);
        s.reveal_line(3);
        assert_eq!(s.top(), 3.0 * 19.0);
    }

    // spec: editor-view/revealing-the-primary-cursor
    #[test]
    fn cursor_already_visible() {
        let mut s = state(1000, 760.0, true);
        s.set_top(190.0);
        s.reveal_position(15, 100.0);
        assert_eq!((s.top(), s.left()), (190.0, 0.0));
    }

    // spec: editor-view/revealing-the-primary-cursor
    #[test]
    fn horizontal_reveal_keeps_x_in_view() {
        let mut s = state(10, 400.0, true);
        s.note_line_width(5000.0);
        s.reveal_x(1000.0);
        assert_eq!(s.left(), 1000.0 - (800.0 - 14.0));
        s.reveal_x(10.0);
        assert_eq!(s.left(), 10.0);
    }

    #[test]
    fn center_if_outside_viewport() {
        let mut s = state(5000, 400.0, true);
        s.reveal_line_centered_if_outside(10);
        assert_eq!(s.top(), 0.0);
        s.reveal_line_centered_if_outside(2499);
        assert_eq!(s.top(), 2499.0 * 19.0 + 9.5 - 200.0);
        let before = s.top();
        s.reveal_line_centered_if_outside(2499);
        assert_eq!(s.top(), before);
    }

    // spec: editor-view/scrollbars
    #[test]
    fn slider_geometry_drag_and_track_press() {
        let s = state(1000, 400.0, true);
        let sl = s.vertical_slider(400.0);
        assert!(sl.visible());
        assert!(sl.length() >= MIN_SLIDER_LENGTH);
        let range = s.scroll_height() - 400.0;
        let travel = 400.0 - sl.length();
        // half the available travel scrolls half the range
        let top = sl.drag(0.0, travel / 2.0);
        assert!((top - range / 2.0).abs() <= 1.0, "{top} {range}");
        // track press at 75%: slider center lands on the point
        let top = sl.track_press(300.0);
        let center = sl.position(top.clamp(0.0, range)) + sl.length() / 2.0;
        assert!((center - 300.0).abs() <= 1.0, "{center}");
    }

    #[test]
    fn small_content_has_no_slider() {
        let s = state(3, 400.0, false);
        assert!(!s.vertical_slider(400.0).visible());
        assert!(!s.vertical_scrollbar_visible());
    }
}
