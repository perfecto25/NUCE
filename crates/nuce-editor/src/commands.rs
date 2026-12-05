//! Commands: [`Editor::execute`] and friends: cursor commands, scrolling commands, editing
//! commands, clipboard requests and the Go to Line interaction.
//!
//! After each command that moves cursors or edits text the primary cursor is revealed (the
//! cursor added by `insertCursorAbove`/`Below` instead, through
//! [`crate::Cursors::take_reveal_hint`]), the blink restarts, and the wrap view model is kept
//! in sync with every text change.

use crate::cursor::{self, CursorContext};
use crate::editor::Editor;
use crate::goto_line::{GotoState, parse_position};
use crate::input::{ClipboardRequest, Response};
use crate::options::WordWrap;
use crate::paint::{self, Syntax, shaped_view_line};
use crate::view_model::ViewModel;
use crate::wrap::LineChange;
use nuce_platform::input::{Key, KeyEvent, Modifiers, NamedKey};
use nuce_render::Fonts;
use nuce_text::{ClipboardData, Document, Position, Selection};
use std::time::Instant;

/// What Go to Line restores on Escape.
#[derive(Clone, Debug)]
pub(crate) struct GotoSaved {
    top: f64,
    left: f64,
    selections: Vec<Selection>,
    primary: usize,
}

impl Editor {
    /// Executes a command by its VS Code ID. `Response::handled` is false for unknown IDs.
    /// The `type` command takes text: use [`Self::execute_type`].
    pub fn execute(&mut self, id: &str, fonts: &mut Fonts, now: Instant) -> Response {
        self.ensure_metrics(fonts);
        let mut r = self.base_response();
        r.handled = true;
        r.redraw = true;
        match id {
            "editor.action.toggleWordWrap" => self.toggle_word_wrap(),
            "scrollLineUp" => r.redraw = self.scroll.scroll_lines(false),
            "scrollLineDown" => r.redraw = self.scroll.scroll_lines(true),
            "deleteLeft" => self.edit(fonts, now, Document::delete_left),
            "deleteRight" => self.edit(fonts, now, Document::delete_right),
            "undo" => self.edit(fonts, now, |d| {
                d.undo();
            }),
            "redo" => self.edit(fonts, now, |d| {
                d.redo();
            }),
            "editor.action.clipboardCopyAction" => {
                let data = self.doc.copy();
                r.clipboard = Some(ClipboardRequest::Write {
                    text: data.text.clone(),
                });
                self.clipboard_meta = Some(data);
                self.after_command(fonts, now);
            }
            "editor.action.clipboardCutAction" => {
                let mut data = None;
                self.edit(fonts, now, |d| data = Some(d.cut()));
                if let Some(data) = data {
                    r.clipboard = Some(ClipboardRequest::Write {
                        text: data.text.clone(),
                    });
                    self.clipboard_meta = Some(data);
                }
            }
            "editor.action.clipboardPasteAction" => {
                r.clipboard = Some(ClipboardRequest::Read);
                r.redraw = false;
            }
            "workbench.action.gotoLine" => self.open_goto(),
            _ => {
                if self.cursor_command(id) {
                    self.after_command(fonts, now);
                } else {
                    r.handled = false;
                    r.redraw = false;
                }
            }
        }
        r.cursor_icon = self.icon_for_response();
        r
    }

    /// The `type` command: types `text` at every selection. Enter types `"\n"`.
    pub fn execute_type(&mut self, text: &str, fonts: &mut Fonts, now: Instant) -> Response {
        self.ensure_metrics(fonts);
        self.edit(fonts, now, |d| d.type_text(text));
        let mut r = self.base_response();
        r.handled = true;
        r.redraw = true;
        r
    }

    /// Delivers the system clipboard text that a `ClipboardRequest::Read` asked for (`None`:
    /// no text available). The kept copy metadata is used only when `text` equals the text the
    /// editor last wrote (VS Code `InMemoryClipboardMetadataManager`).
    pub fn paste_text(
        &mut self,
        text: Option<String>,
        fonts: &mut Fonts,
        now: Instant,
    ) -> Response {
        let mut r = self.base_response();
        let Some(text) = text else { return r };
        self.ensure_metrics(fonts);
        let data = match &self.clipboard_meta {
            Some(kept) if kept.text == text => kept.clone(),
            _ => ClipboardData::plain(text),
        };
        self.edit(fonts, now, |d| d.paste(&data));
        r.handled = true;
        r.redraw = true;
        r
    }

    fn icon_for_response(&self) -> nuce_platform::CursorIcon {
        self.base_response().cursor_icon
    }

    // --- the shared command tail ---

    /// Runs a text-changing operation, keeps the wrap view model in sync, and finishes the
    /// command.
    fn edit(&mut self, fonts: &mut Fonts, now: Instant, f: impl FnOnce(&mut Document)) {
        // Changes made through `document_mut` since the last command: start over.
        if !self.doc.take_line_edits().is_empty() {
            self.view.reset(self.doc.buffer());
        }
        f(&mut self.doc);
        self.forward_content_changes();
        let edits = self.doc.take_line_edits();
        let buf = self.doc.buffer();
        for e in edits {
            self.view.on_edit(
                buf,
                LineChange {
                    start_line: e.start_line,
                    old_line_count: e.old_line_count,
                    new_line_count: e.new_line_count,
                },
            );
        }
        self.after_command(fonts, now);
    }

    /// Relayout for the new line count, wrapping of the lines near the view, reveal, blink.
    fn after_command(&mut self, fonts: &mut Fonts, now: Instant) {
        self.relayout();
        let hint = self.cursors.take_reveal_hint();
        // A first reveal brings the target into view, so the wrapping done next covers it: a
        // large paste may leave placeholder lines there.
        self.reveal(fonts, hint);
        let buf = self.doc.buffer();
        let update = self.view.prepare_frame(
            buf,
            self.scroll.top(),
            self.layout.height,
            self.metrics.line_height,
        );
        self.scroll
            .set_view_line_count(self.view.view_line_count(buf));
        self.scroll.set_top(update.scroll_top);
        self.reveal(fonts, hint);
        self.restart_blink();
        self.tick(now);
    }

    /// Scrolls the minimum amount that shows the primary cursor (or the reveal hint).
    fn reveal(&mut self, fonts: &mut Fonts, hint: Option<Position>) {
        let buf = self.doc.buffer();
        let view_pos = if let Some(p) = hint {
            self.view.model_to_view(buf, p)
        } else {
            let idx = self.doc.selections().primary_index();
            let Some(p) = self.cursors.view_position(&self.doc, &self.view, idx) else {
                return;
            };
            p
        };
        let family = paint::font_family(&self.options).to_owned();
        let px = paint::shaping_px(&self.options, self.scale);
        let (_, _, indent, shaped) = shaped_view_line(
            fonts,
            &mut self.cache,
            &self.view as &dyn ViewModel,
            buf,
            &self.options,
            self.scale,
            (&family, px),
            view_pos.line,
            self.tokens.as_ref().map(|tokens| Syntax {
                tokens,
                theme: &self.theme,
            }),
        );
        let indent_x = f64::from(indent) * self.metrics.space_width;
        if self.options.word_wrap == WordWrap::Off {
            self.scroll
                .note_line_width(indent_x + f64::from(shaped.width));
        }
        // The segment's columns start at the segment's first byte; `view_pos.column` is
        // relative to the view line's text, the same base.
        let x = indent_x + f64::from(shaped.x_at(view_pos.column));
        self.scroll.reveal_position(view_pos.line, x);
    }

    fn cursor_command(&mut self, id: &str) -> bool {
        let ctx = CursorContext {
            view: &self.view,
            tab_size: self.options.tab_size,
            page_size: cursor::page_size(self.layout.height, self.metrics.line_height),
        };
        self.cursors.execute(id, &mut self.doc, &ctx)
    }

    fn toggle_word_wrap(&mut self) {
        let buf = self.doc.buffer();
        let (mode, top) =
            self.view
                .toggle_word_wrap(buf, self.scroll.top(), self.metrics.line_height);
        self.options.word_wrap = mode;
        self.scroll.params.wrapping = mode != WordWrap::Off;
        self.scroll.reset_max_line_width();
        self.relayout();
        self.scroll.set_top(top);
    }

    // --- Go to Line ---

    fn open_goto(&mut self) {
        if self.goto.open {
            return;
        }
        self.goto_saved = Some(GotoSaved {
            top: self.scroll.top(),
            left: self.scroll.left(),
            selections: self.doc.selections().as_slice().to_vec(),
            primary: self.doc.selections().primary_index(),
        });
        self.goto = GotoState {
            open: true,
            text: String::new(),
            preview: None,
        };
    }

    fn close_goto(&mut self) {
        self.goto = GotoState::default();
        self.goto_saved = None;
    }

    /// Routes a key to the open Go to Line box. Returns true when something changed.
    pub(crate) fn goto_key(&mut self, k: &KeyEvent) -> bool {
        match &k.key {
            Key::Named(NamedKey::Escape) => {
                if let Some(saved) = self.goto_saved.take() {
                    self.doc.set_selections(&saved.selections, saved.primary);
                    self.scroll.set_top(saved.top);
                    self.scroll.set_left(saved.left);
                }
                self.close_goto();
                true
            }
            Key::Named(NamedKey::Enter) => {
                // Like VS Code's onDidAccept: nothing to accept, the box stays open.
                let Some(pos) = self.goto.preview else {
                    return false;
                };
                self.doc.set_selections(&[Selection::cursor(pos)], 0);
                self.close_goto();
                true
            }
            Key::Named(NamedKey::Backspace) => {
                if self.goto.text.pop().is_some() {
                    self.goto_changed();
                    true
                } else {
                    false
                }
            }
            key => {
                if k.modifiers.contains(Modifiers::CTRL) || k.modifiers.contains(Modifiers::SUPER) {
                    return false;
                }
                let text = match (&k.text, key) {
                    (Some(t), _) => t.as_str(),
                    (None, Key::Character(c)) => c.as_str(),
                    (None, Key::Named(NamedKey::Space)) => " ",
                    _ => return false,
                };
                let typed: String = text.chars().filter(|c| !c.is_control()).collect();
                if typed.is_empty() {
                    return false;
                }
                self.goto.text.push_str(&typed);
                self.goto_changed();
                true
            }
        }
    }

    /// Re-parses the text; a valid position is previewed (highlight, centered).
    fn goto_changed(&mut self) {
        let buf = self.doc.buffer();
        self.goto.preview = parse_position(buf, &self.goto.text, self.options.tab_size);
        if let Some(pos) = self.goto.preview {
            let v = self.view.model_to_view(buf, pos).line;
            self.scroll.reveal_line_centered(v);
        }
    }
}
