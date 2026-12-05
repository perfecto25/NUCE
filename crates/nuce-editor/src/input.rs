//! Input handling: [`Editor::handle_event`] (pointer, wheel, focus, Go to Line keys), hit
//! testing on the shaped lines, scrollbar hover and drag.
//!
//! Mouse behavior follows VS Code with `editor.multiCursorModifier` = `alt`: a press places a
//! cursor, dragging extends it, Shift+press extends the primary selection, Alt+press adds a
//! cursor, and a press on a line number selects the line.

use crate::editor::Editor;
use crate::layout::{HORIZONTAL_SCROLLBAR_HEIGHT, VERTICAL_SCROLLBAR_WIDTH};
use crate::options::LineNumbers;
use crate::paint::{self, SliderState, scrollbar_tracks, shaped_view_line};
use crate::scroll::{Slider, WheelUnit};
use crate::view_model::{Affinity, ViewModel};
use nuce_platform::CursorIcon;
use nuce_platform::input::{InputEvent, Modifiers, MouseButton, WheelDelta};
use nuce_render::Fonts;
use nuce_text::{Position, Selection};
use std::time::Instant;

/// A request for the system clipboard. The application performs it; the editor never blocks on
/// the clipboard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClipboardRequest {
    /// Put `text` on the system clipboard.
    Write { text: String },
    /// Read the system clipboard text and deliver it with `Editor::paste_text`.
    Read,
}

/// What the application must do after an event or command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Response {
    /// The editor looks different: request a frame.
    pub redraw: bool,
    /// The event or command was meaningful to the editor (false for unknown command IDs and
    /// for keys while no input box is open).
    pub handled: bool,
    /// The pointer icon to show.
    pub cursor_icon: CursorIcon,
    pub clipboard: Option<ClipboardRequest>,
}

/// Which scrollbar axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Axis {
    Vertical,
    Horizontal,
}

#[derive(Clone, Debug)]
enum Drag {
    /// Extending the selection from `anchor`; `base` are the selections kept besides it (the
    /// existing cursors after Alt+press).
    Text {
        anchor: Position,
        base: Vec<Selection>,
    },
    Slider {
        axis: Axis,
        start_pointer: f64,
        start_scroll: f64,
    },
}

/// Pointer state between events.
#[derive(Clone, Debug, Default)]
pub(crate) struct InputState {
    /// The last pointer position, logical pixels (`None` when the pointer left the window).
    pointer: Option<(f64, f64)>,
    drag: Option<Drag>,
}

/// Where a pointer position is.
enum Target {
    Scrollbar(Axis),
    LineNumbers,
    Text,
    Other,
}

impl Editor {
    /// Whether the Go to Line box is open: the application then sends keys to
    /// [`Self::handle_event`] instead of its key table.
    #[must_use]
    pub fn is_goto_open(&self) -> bool {
        self.goto.open
    }

    pub(crate) fn base_response(&self) -> Response {
        Response {
            redraw: false,
            handled: false,
            cursor_icon: self.icon(),
            clipboard: None,
        }
    }

    /// The I-beam over the text area, the arrow elsewhere.
    fn icon(&self) -> CursorIcon {
        match self.input.pointer {
            Some((x, y)) if matches!(self.target(x, y), Target::Text) => CursorIcon::Text,
            _ => CursorIcon::Default,
        }
    }

    fn scrollbar_rects(&self) -> (Slider, Slider) {
        let (v_track, h_track) = scrollbar_tracks(&self.scroll, &self.layout);
        (
            self.scroll.vertical_slider(v_track),
            self.scroll.horizontal_slider(h_track),
        )
    }

    #[allow(clippy::many_single_char_names)]
    fn target(&self, x: f64, y: f64) -> Target {
        let l = &self.layout;
        if x < 0.0 || y < 0.0 || x >= l.width || y >= l.height {
            return Target::Other;
        }
        let (v, h) = self.scrollbar_rects();
        let (v_track, h_track) = scrollbar_tracks(&self.scroll, l);
        if v.visible() && x >= l.width - VERTICAL_SCROLLBAR_WIDTH && y < v_track {
            return Target::Scrollbar(Axis::Vertical);
        }
        if h.visible()
            && y >= l.height - HORIZONTAL_SCROLLBAR_HEIGHT
            && x >= l.content_left
            && x < l.content_left + h_track
        {
            return Target::Scrollbar(Axis::Horizontal);
        }
        if x >= l.content_left {
            Target::Text
        } else if self.options.line_numbers != LineNumbers::Off
            && x >= l.line_numbers_left
            && x < l.line_numbers_left + l.line_numbers_width
        {
            Target::LineNumbers
        } else {
            Target::Other
        }
    }

    /// The view line under `y`, or `None` below the last line.
    fn view_line_at(&self, y: f64) -> Option<u32> {
        let lh = self.metrics.line_height;
        let row = ((y + self.scroll.top()) / lh).floor().max(0.0);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let row = row.min(f64::from(u32::MAX)) as u32;
        (row < self.view.view_line_count(self.doc.buffer())).then_some(row)
    }

    /// The model position nearest to the point, and the affinity that shows it where it was
    /// pointed at (at a wrap point).
    fn hit_test(&mut self, fonts: &mut Fonts, x: f64, y: f64) -> (Position, Affinity) {
        let buf = self.doc.buffer();
        let Some(v) = self.view_line_at(y) else {
            let last = buf.line_count() - 1;
            return (Position::new(last, buf.line_len(last)), Affinity::Right);
        };
        let family = paint::font_family(&self.options).to_owned();
        let px = paint::shaping_px(&self.options, self.scale);
        let (model_line, span, indent, shaped) = shaped_view_line(
            fonts,
            &mut self.cache,
            &self.view as &dyn ViewModel,
            buf,
            &self.options,
            self.scale,
            (&family, px),
            v,
            self.tokens.as_ref().map(|tokens| paint::Syntax {
                tokens,
                theme: &self.theme,
            }),
        );
        let x0 = self.layout.content_left - self.scroll.left()
            + f64::from(indent) * self.metrics.space_width;
        let rel = x - x0;
        #[allow(clippy::cast_possible_truncation)]
        let column = if rel >= f64::from(shaped.width) {
            span.end
        } else {
            span.start + shaped.col_at(rel as f32)
        };
        let affinity = if column == span.end && span.end < buf.line_len(model_line) {
            Affinity::Left
        } else {
            Affinity::Right
        };
        (Position::new(model_line, column), affinity)
    }

    /// Handles one input event. `fonts` is needed to hit-test on the shaped lines.
    pub fn handle_event(&mut self, ev: &InputEvent, fonts: &mut Fonts, now: Instant) -> Response {
        self.ensure_metrics(fonts);
        let mut r = self.base_response();
        match ev {
            InputEvent::Focus(f) => {
                self.set_focus(*f);
                r.handled = true;
                r.redraw = true;
            }
            InputEvent::PointerMoved { x, y } => {
                r.handled = true;
                r.redraw = self.pointer_moved(fonts, f64::from(*x), f64::from(*y));
            }
            InputEvent::PointerLeft => {
                r.handled = true;
                self.input.pointer = None;
                let before = self.pointer;
                self.pointer.over_editor = false;
                if self.input.drag.is_none() {
                    self.pointer.vertical_slider = SliderState::Normal;
                    self.pointer.horizontal_slider = SliderState::Normal;
                }
                r.redraw = before != self.pointer;
            }
            InputEvent::Button {
                button: MouseButton::Left,
                pressed,
                modifiers,
            } => {
                r.handled = true;
                r.redraw = if *pressed {
                    self.press(fonts, *modifiers)
                } else {
                    self.release()
                };
            }
            InputEvent::Button { .. } => {}
            InputEvent::Wheel { delta, modifiers } => {
                r.handled = true;
                let (dx, dy, unit) = match *delta {
                    WheelDelta::Lines { x, y } => (x, y, WheelUnit::Lines),
                    WheelDelta::Pixels { x, y } => (x, y, WheelUnit::Pixels),
                };
                r.redraw = self.scroll.wheel(
                    f64::from(dx),
                    f64::from(dy),
                    unit,
                    modifiers.contains(Modifiers::ALT),
                    modifiers.contains(Modifiers::SHIFT),
                );
            }
            InputEvent::Key(k) => {
                if self.goto.open {
                    r.handled = true;
                    r.redraw = self.goto_key(k);
                }
            }
        }
        self.tick(now);
        r.cursor_icon = self.icon();
        r
    }

    fn pointer_moved(&mut self, fonts: &mut Fonts, x: f64, y: f64) -> bool {
        self.input.pointer = Some((x, y));
        let before = self.pointer;
        self.pointer.over_editor = true;
        let mut redraw = false;
        match self.input.drag.clone() {
            Some(Drag::Text { anchor, base }) => {
                let (pos, affinity) = self.hit_test(fonts, x, y);
                redraw = self.set_drag_selection(anchor, pos, affinity, &base);
            }
            Some(Drag::Slider {
                axis,
                start_pointer,
                start_scroll,
            }) => {
                let (v, h) = self.scrollbar_rects();
                let (slider, now_pos) = match axis {
                    Axis::Vertical => (v, y),
                    Axis::Horizontal => (h, x),
                };
                let target = slider.drag(start_scroll, now_pos - start_pointer);
                let (t0, l0) = (self.scroll.top(), self.scroll.left());
                match axis {
                    Axis::Vertical => self.scroll.set_top(target),
                    Axis::Horizontal => self.scroll.set_left(target),
                }
                redraw = (t0, l0) != (self.scroll.top(), self.scroll.left());
            }
            None => self.update_hover(x, y),
        }
        redraw || before != self.pointer
    }

    #[allow(clippy::many_single_char_names)]
    fn update_hover(&mut self, x: f64, y: f64) {
        let (v, h) = self.scrollbar_rects();
        let l = &self.layout;
        let v_state = if v.visible()
            && x >= l.width - VERTICAL_SCROLLBAR_WIDTH
            && x < l.width
            && (v.position(self.scroll.top())..v.position(self.scroll.top()) + v.length())
                .contains(&y)
        {
            SliderState::Hover
        } else {
            SliderState::Normal
        };
        let h_pos = l.content_left + h.position(self.scroll.left());
        let h_state = if h.visible()
            && y >= l.height - HORIZONTAL_SCROLLBAR_HEIGHT
            && y < l.height
            && (h_pos..h_pos + h.length()).contains(&x)
        {
            SliderState::Hover
        } else {
            SliderState::Normal
        };
        self.pointer.vertical_slider = v_state;
        self.pointer.horizontal_slider = h_state;
    }

    fn set_drag_selection(
        &mut self,
        anchor: Position,
        pos: Position,
        affinity: Affinity,
        base: &[Selection],
    ) -> bool {
        let new = Selection::new(anchor, pos);
        let current = self.doc.selections();
        if base.is_empty() {
            if current.len() == 1 && current.primary() == new {
                // Same position: only the side of a wrap point may differ.
                let before = self.cursors.view_position(&self.doc, &self.view, 0);
                self.cursors.adopt(&self.doc, affinity);
                return before != self.cursors.view_position(&self.doc, &self.view, 0);
            }
            self.doc.set_selections(&[new], 0);
        } else {
            let mut all = base.to_vec();
            all.push(new);
            self.doc.set_selections(&all, base.len());
        }
        self.cursors.adopt(&self.doc, affinity);
        true
    }

    fn press(&mut self, fonts: &mut Fonts, mods: Modifiers) -> bool {
        let Some((x, y)) = self.input.pointer else {
            return false;
        };
        match self.target(x, y) {
            Target::Scrollbar(axis) => self.press_scrollbar(axis, x, y),
            Target::LineNumbers => self.press_line_number(y),
            Target::Text => self.press_text(fonts, x, y, mods),
            Target::Other => false,
        }
    }

    fn press_text(&mut self, fonts: &mut Fonts, x: f64, y: f64, mods: Modifiers) -> bool {
        let (pos, affinity) = self.hit_test(fonts, x, y);
        let primary = self.doc.selections().primary();
        if mods.contains(Modifiers::ALT) {
            let base: Vec<Selection> = self.doc.selections().as_slice().to_vec();
            let mut all = base.clone();
            all.push(Selection::cursor(pos));
            self.doc.set_selections(&all, base.len());
            self.input.drag = Some(Drag::Text { anchor: pos, base });
        } else if mods.contains(Modifiers::SHIFT) {
            let anchor = primary.anchor;
            self.doc.set_selections(&[Selection::new(anchor, pos)], 0);
            self.input.drag = Some(Drag::Text {
                anchor,
                base: Vec::new(),
            });
        } else {
            self.doc.set_selections(&[Selection::cursor(pos)], 0);
            self.input.drag = Some(Drag::Text {
                anchor: pos,
                base: Vec::new(),
            });
        }
        self.cursors.adopt(&self.doc, affinity);
        // Show the clicked line if it is partly outside; nothing more.
        if let Some(v) = self.view_line_at(y) {
            self.scroll.reveal_line(v);
        }
        true
    }

    fn press_line_number(&mut self, y: f64) -> bool {
        let Some(v) = self.view_line_at(y) else {
            return false;
        };
        let buf = self.doc.buffer();
        let (line, _) = self.view.view_line_span(buf, v);
        let sel = if line + 1 < buf.line_count() {
            Selection::new(Position::new(line, 0), Position::new(line + 1, 0))
        } else {
            Selection::new(
                Position::new(line, 0),
                Position::new(line, buf.line_len(line)),
            )
        };
        self.doc.set_selections(&[sel], 0);
        self.cursors.adopt(&self.doc, Affinity::Right);
        self.scroll.reveal_line(v);
        true
    }

    fn press_scrollbar(&mut self, axis: Axis, x: f64, y: f64) -> bool {
        let (v, h) = self.scrollbar_rects();
        let (slider, point, scroll_pos) = match axis {
            Axis::Vertical => (v, y, self.scroll.top()),
            Axis::Horizontal => (h, x - self.layout.content_left, self.scroll.left()),
        };
        let start = slider.position(scroll_pos);
        let on_slider = (start..start + slider.length()).contains(&point);
        let mut start_scroll = scroll_pos;
        if !on_slider {
            // Center the slider on the pressed point.
            let target = slider.track_press(point);
            match axis {
                Axis::Vertical => self.scroll.set_top(target),
                Axis::Horizontal => self.scroll.set_left(target),
            }
            start_scroll = match axis {
                Axis::Vertical => self.scroll.top(),
                Axis::Horizontal => self.scroll.left(),
            };
        }
        self.input.drag = Some(Drag::Slider {
            axis,
            start_pointer: match axis {
                Axis::Vertical => y,
                Axis::Horizontal => x,
            },
            start_scroll,
        });
        match axis {
            Axis::Vertical => self.pointer.vertical_slider = SliderState::Active,
            Axis::Horizontal => self.pointer.horizontal_slider = SliderState::Active,
        }
        true
    }

    fn release(&mut self) -> bool {
        let Some(drag) = self.input.drag.take() else {
            return false;
        };
        let before = self.pointer;
        if matches!(drag, Drag::Slider { .. })
            && let Some((x, y)) = self.input.pointer
        {
            self.update_hover(x, y);
        } else {
            self.pointer.vertical_slider = SliderState::Normal;
            self.pointer.horizontal_slider = SliderState::Normal;
        }
        before != self.pointer
    }
}
