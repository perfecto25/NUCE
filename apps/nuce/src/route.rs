//! Input routing between the interim key table and the editor.
//!
//! * While Go to Line is open, every event goes to the editor (it owns the input box).
//! * Otherwise a key press looks up the key table and runs the command; an unbound printable
//!   key types its text; an unbound Ctrl/Cmd/Alt chord does nothing.
//! * Everything else (pointer, wheel, focus) goes to the editor.
//!
//! Key bindings apply only while the editor has focus.

use std::time::Instant;

use crate::keys::{self, Action, Platform};
use nuce_editor::{Editor, Response};
use nuce_platform::InputEvent;
use nuce_render::Fonts;

/// Route one input event. See the module docs. `None` means the event was ignored (a key press
/// while the editor is unfocused).
pub fn route(
    editor: &mut Editor,
    fonts: &mut Fonts,
    ev: &InputEvent,
    platform: Platform,
    now: Instant,
) -> Option<Response> {
    let InputEvent::Key(k) = ev else {
        return Some(editor.handle_event(ev, fonts, now));
    };
    if editor.is_goto_open() {
        return Some(editor.handle_event(ev, fonts, now));
    }
    if !editor.is_focused() {
        return None;
    }
    Some(
        match keys::lookup(&k.key, &k.physical, k.modifiers, platform) {
            Some(Action::Command(id)) => editor.execute(id, fonts, now),
            Some(Action::Escape) => {
                let id = keys::escape_command(editor.document().selections().len());
                editor.execute(id, fonts, now)
            }
            None => {
                if let Some(text) = keys::typed_text(k.text.as_deref(), k.modifiers, platform) {
                    editor.execute_type(text, fonts, now)
                } else if keys::is_enter(&k.key, k.modifiers) {
                    editor.execute_type("\n", fonts, now)
                } else {
                    editor.handle_event(ev, fonts, now)
                }
            }
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::Platform;
    use nuce_editor::EditorOptions;
    use nuce_platform::input::{KeyEvent, Modifiers};
    use nuce_platform::{Key, NamedKey};
    use nuce_render::{
        BUNDLED_DEFAULT_FAMILY, BUNDLED_DEFAULT_FONT, FontConfig, FontLoader, FontSource,
        SystemFallback,
    };
    use nuce_text::{Document, Eol, Position, Selection};

    fn fonts() -> Fonts {
        FontLoader::spawn(FontConfig {
            sources: vec![FontSource::Data(Arc::new(BUNDLED_DEFAULT_FONT.to_vec()))],
            defaults: None,
            sans_family: BUNDLED_DEFAULT_FAMILY.to_owned(),
            monospace_family: BUNDLED_DEFAULT_FAMILY.to_owned(),
            system_fallback: SystemFallback::Disabled,
        })
        .join(None)
    }

    use std::sync::Arc;

    fn editor(text: &str, f: &mut Fonts) -> Editor {
        let o = EditorOptions {
            font_family: vec![BUNDLED_DEFAULT_FAMILY.to_owned()],
            ..EditorOptions::default()
        };
        let mut e = Editor::new(Document::from_text(text, Eol::Lf), o);
        e.set_size(800.0, 400.0, 1.0);
        e.set_focus(true);
        let _ = e.paint(f, Instant::now());
        e
    }

    fn key(key: Key, text: Option<&str>, modifiers: Modifiers) -> InputEvent {
        InputEvent::Key(KeyEvent {
            key,
            physical: String::new(),
            repeat: false,
            text: text.map(str::to_owned),
            modifiers,
        })
    }

    fn press(e: &mut Editor, f: &mut Fonts, p: Platform, ev: &InputEvent) -> Option<Response> {
        route(e, f, ev, p, Instant::now())
    }

    fn text(e: &Editor) -> String {
        e.document().buffer().text()
    }

    fn sel(a: (u32, u32), b: (u32, u32)) -> Selection {
        Selection::new(Position::new(a.0, a.1), Position::new(b.0, b.1))
    }

    // spec: editor-view/interim-default-key-bindings
    #[test]
    fn redo_runs_for_ctrl_shift_z_on_linux_and_cmd_shift_z_on_macos() {
        let mut f = fonts();
        for (p, mods) in [
            (Platform::Linux, Modifiers::CTRL | Modifiers::SHIFT),
            (Platform::Mac, Modifiers::SUPER | Modifiers::SHIFT),
        ] {
            let mut e = editor("", &mut f);
            e.execute_type("x", &mut f, Instant::now());
            e.execute("undo", &mut f, Instant::now());
            assert_eq!(text(&e), "");
            let r = press(
                &mut e,
                &mut f,
                p,
                &key(Key::Character("Z".into()), None, mods),
            );
            assert!(r.is_some_and(|r| r.handled), "{p:?}");
            assert_eq!(text(&e), "x", "{p:?}");
        }
    }

    // spec: editor-view/interim-default-key-bindings
    #[test]
    fn ctrl_q_types_nothing_and_leaves_the_document_unchanged() {
        let mut f = fonts();
        let mut e = editor("abc", &mut f);
        let ev = key(Key::Character("q".into()), Some("q"), Modifiers::CTRL);
        let r = press(&mut e, &mut f, Platform::Linux, &ev).unwrap();
        assert!(!r.handled);
        assert_eq!(text(&e), "abc");
        // Without Ctrl the same key types.
        let ev = key(Key::Character("q".into()), Some("q"), Modifiers::NONE);
        press(&mut e, &mut f, Platform::Linux, &ev);
        assert_eq!(text(&e), "qabc");
    }

    // spec: editor-view/interim-default-key-bindings
    #[test]
    fn windows_altgr_at_sign_types_into_the_document() {
        let mut f = fonts();
        let mut e = editor("", &mut f);
        let ev = key(
            Key::Character("@".into()),
            Some("@"),
            Modifiers::CTRL | Modifiers::ALT,
        );
        press(&mut e, &mut f, Platform::Windows, &ev);
        assert!(text(&e).contains('@'));
    }

    // spec: editor-view/interim-default-key-bindings
    #[test]
    fn escape_steps_down_from_several_cursors_to_one_to_an_empty_cursor() {
        let mut f = fonts();
        let mut e = editor("abcdef\nghijkl", &mut f);
        // The primary (last) selection has text, the other is a plain cursor.
        e.document_mut()
            .set_selections(&[sel((0, 1), (0, 1)), sel((1, 1), (1, 4))], 1);
        let esc = key(Key::Named(NamedKey::Escape), None, Modifiers::NONE);
        press(&mut e, &mut f, Platform::Linux, &esc);
        assert_eq!(e.document().selections().as_slice(), [sel((1, 1), (1, 4))]);
        press(&mut e, &mut f, Platform::Linux, &esc);
        assert_eq!(e.document().selections().as_slice(), [sel((1, 4), (1, 4))]);
    }

    // spec: editor-view/interim-default-key-bindings
    #[test]
    fn bound_keys_run_their_commands_and_the_goto_box_takes_keys_first() {
        let mut f = fonts();
        let mut e = editor("abc\ndef", &mut f);
        let lin = Platform::Linux;
        press(
            &mut e,
            &mut f,
            lin,
            &key(Key::Named(NamedKey::ArrowDown), None, Modifiers::NONE),
        );
        assert_eq!(
            e.document().selections().primary().active,
            Position::new(1, 0)
        );
        // Ctrl+G opens the box; then Backspace/Escape go to it, not to the key table.
        press(
            &mut e,
            &mut f,
            lin,
            &key(Key::Character("g".into()), None, Modifiers::CTRL),
        );
        assert!(e.is_goto_open());
        press(
            &mut e,
            &mut f,
            lin,
            &key(Key::Character("1".into()), Some("1"), Modifiers::NONE),
        );
        press(
            &mut e,
            &mut f,
            lin,
            &key(Key::Named(NamedKey::Escape), None, Modifiers::NONE),
        );
        assert!(!e.is_goto_open());
        assert_eq!(text(&e), "abc\ndef");
    }

    // spec: editor-view/interim-default-key-bindings
    #[test]
    fn key_bindings_apply_only_while_the_editor_has_focus() {
        let mut f = fonts();
        let mut e = editor("abc", &mut f);
        e.set_focus(false);
        let ev = key(Key::Character("x".into()), Some("x"), Modifiers::NONE);
        assert!(press(&mut e, &mut f, Platform::Linux, &ev).is_none());
        assert_eq!(text(&e), "abc");
    }
}
