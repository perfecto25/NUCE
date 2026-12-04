//! Cursor blink state (VS Code `editor.cursorBlinking` = `blink`, `ViewCursors.BLINK_INTERVAL`).
//!
//! Time is injected: callers pass `Instant`s, so tests control the clock. The blink restarts (the
//! cursor is visible and the 500 ms phase begins) whenever [`Blink::restart`] has been called
//! and the next time is observed, or [`Blink::restart_at`] is called.

use std::time::{Duration, Instant};

/// How long the cursor stays visible or hidden.
pub const BLINK_INTERVAL: Duration = Duration::from_millis(500);

/// The phase clock of the blinking cursor.
#[derive(Clone, Copy, Debug, Default)]
pub struct Blink {
    epoch: Option<Instant>,
    restart_pending: bool,
    now: Option<Instant>,
}

impl Blink {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Restarts the phase at `now`: the cursor is visible for the next 500 ms.
    pub fn restart_at(&mut self, now: Instant) {
        self.epoch = Some(now);
        self.restart_pending = false;
        self.now = Some(now);
    }

    /// Restarts the phase at the next observed time (when the caller has no clock at hand, for
    /// instance when the focus changes).
    pub fn restart(&mut self) {
        self.restart_pending = true;
    }

    /// Records the current time. A pending restart takes effect now.
    pub fn observe(&mut self, now: Instant) {
        if self.restart_pending || self.epoch.is_none() {
            self.restart_at(now);
        } else {
            self.now = Some(now);
        }
    }

    /// Whether cursors are drawn at `now`. Never when the editor is unfocused.
    #[must_use]
    pub fn visible(&self, now: Instant, focused: bool) -> bool {
        if !focused {
            return false;
        }
        let Some(epoch) = self.epoch else { return true };
        let phase = now.saturating_duration_since(epoch).as_millis() / BLINK_INTERVAL.as_millis();
        phase.is_multiple_of(2)
    }

    /// The next time the cursor toggles, counted from the last observed time; `None` when
    /// unfocused (no blink frames are requested).
    #[must_use]
    pub fn next_toggle(&self, focused: bool) -> Option<Instant> {
        if !focused {
            return None;
        }
        let epoch = self.epoch?;
        let now = self.now.unwrap_or(epoch);
        let elapsed = now.saturating_duration_since(epoch);
        let phase = elapsed.as_millis() / BLINK_INTERVAL.as_millis();
        let n = u32::try_from(phase + 1).unwrap_or(u32::MAX);
        Some(epoch + BLINK_INTERVAL * n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(t0: Instant, ms: u64) -> Instant {
        t0 + Duration::from_millis(ms)
    }

    // spec: editor-view/cursor-rendering-and-blinking
    #[test]
    fn phases_alternate_every_500_ms() {
        let t0 = Instant::now();
        let mut b = Blink::new();
        b.restart_at(t0);
        for (at, want) in [
            (0, true),
            (499, true),
            (500, false),
            (999, false),
            (1000, true),
            (1499, true),
            (1500, false),
            (1999, false),
            (2000, true),
        ] {
            assert_eq!(b.visible(ms(t0, at), true), want, "at {at} ms");
        }
    }

    // spec: editor-view/cursor-rendering-and-blinking
    #[test]
    fn next_toggle_follows_the_phase_and_unfocused_has_none() {
        let t0 = Instant::now();
        let mut b = Blink::new();
        b.restart_at(t0);
        assert_eq!(b.next_toggle(true), Some(ms(t0, 500)));
        b.observe(ms(t0, 500));
        assert_eq!(b.next_toggle(true), Some(ms(t0, 1000)));
        b.observe(ms(t0, 1200));
        assert_eq!(b.next_toggle(true), Some(ms(t0, 1500)));
        assert_eq!(b.next_toggle(false), None);
        assert!(!b.visible(t0, false));
    }

    // spec: editor-view/cursor-rendering-and-blinking
    #[test]
    fn a_restart_makes_the_cursor_visible_for_a_full_phase() {
        let t0 = Instant::now();
        let mut b = Blink::new();
        b.restart_at(t0);
        assert!(!b.visible(ms(t0, 700), true));
        b.restart();
        b.observe(ms(t0, 700));
        assert!(b.visible(ms(t0, 700), true));
        assert!(b.visible(ms(t0, 1199), true));
        assert!(!b.visible(ms(t0, 1200), true));
        assert_eq!(b.next_toggle(true), Some(ms(t0, 1200)));
    }
}
