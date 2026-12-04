//! The interim default key bindings (`editor-view/interim-default-key-bindings`).
//!
//! A pure lookup from a key press to a command ID, using VS Code's default bindings per
//! platform. It is deleted by `add-commands-keybindings`, which loads the real data.

use nuce_platform::{Key, Modifiers, NamedKey};

/// The platform whose defaults apply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Linux,
    Windows,
    Mac,
}

impl Platform {
    pub const CURRENT: Platform = if cfg!(target_os = "macos") {
        Platform::Mac
    } else if cfg!(target_os = "windows") {
        Platform::Windows
    } else {
        Platform::Linux
    };
}

/// What a bound key does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Run this command ID.
    Command(&'static str),
    /// Escape: `removeSecondaryCursors` when there are several cursors, otherwise
    /// `cancelSelection` (see [`escape_command`]).
    Escape,
}

/// The command Escape runs for an editor with `cursor_count` cursors.
#[must_use]
pub fn escape_command(cursor_count: usize) -> &'static str {
    if cursor_count > 1 {
        "removeSecondaryCursors"
    } else {
        "cancelSelection"
    }
}

const NONE: Modifiers = Modifiers::NONE;
const SHIFT: Modifiers = Modifiers::SHIFT;
const CTRL: Modifiers = Modifiers::CTRL;
const ALT: Modifiers = Modifiers::ALT;
const CMD: Modifiers = Modifiers::SUPER;

fn named(k: &NamedKey, m: Modifiers, p: Platform) -> Option<&'static str> {
    use NamedKey::{
        ArrowDown, ArrowLeft, ArrowRight, ArrowUp, Backspace, Delete, End, Home, Insert, PageDown,
        PageUp,
    };
    let mac = p == Platform::Mac;
    let shift = m.contains(SHIFT);
    let base = if shift {
        m.bits() & !SHIFT.bits()
    } else {
        m.bits()
    };
    let plain = base == NONE.bits();
    // `base` without Shift, as a modifier set.
    let is = |x: Modifiers| base == x.bits();
    let select = |a: &'static str, b: &'static str| Some(if shift { b } else { a });
    match k {
        ArrowLeft if plain => select("cursorLeft", "cursorLeftSelect"),
        ArrowRight if plain => select("cursorRight", "cursorRightSelect"),
        ArrowUp if plain => select("cursorUp", "cursorUpSelect"),
        ArrowDown if plain => select("cursorDown", "cursorDownSelect"),
        Home if plain => select("cursorHome", "cursorHomeSelect"),
        End if plain => select("cursorEnd", "cursorEndSelect"),
        PageUp if plain => select("cursorPageUp", "cursorPageUpSelect"),
        PageDown if plain => select("cursorPageDown", "cursorPageDownSelect"),
        // Cmd+Left/Right on macOS.
        ArrowLeft if mac && is(CMD) => select("cursorHome", "cursorHomeSelect"),
        ArrowRight if mac && is(CMD) => select("cursorEnd", "cursorEndSelect"),
        // Top / bottom.
        Home if !mac && is(CTRL) => select("cursorTop", "cursorTopSelect"),
        End if !mac && is(CTRL) => select("cursorBottom", "cursorBottomSelect"),
        ArrowUp if mac && is(CMD) => select("cursorTop", "cursorTopSelect"),
        ArrowDown if mac && is(CMD) => select("cursorBottom", "cursorBottomSelect"),
        // Scrolling (no Shift variant).
        ArrowUp if !mac && !shift && is(CTRL) => Some("scrollLineUp"),
        ArrowDown if !mac && !shift && is(CTRL) => Some("scrollLineDown"),
        PageUp if mac && !shift && is(CTRL) => Some("scrollLineUp"),
        PageDown if mac && !shift && is(CTRL) => Some("scrollLineDown"),
        // Multi-cursor.
        ArrowUp if insert_cursor_mods(p) == m => Some("editor.action.insertCursorAbove"),
        ArrowDown if insert_cursor_mods(p) == m => Some("editor.action.insertCursorBelow"),
        // Deleting.
        Backspace if plain => Some("deleteLeft"),
        Delete if m == NONE => Some("deleteRight"),
        // Clipboard alternates.
        Insert if !mac && m == CTRL => Some("editor.action.clipboardCopyAction"),
        Insert if !mac && m == SHIFT => Some("editor.action.clipboardPasteAction"),
        Delete if !mac && m == SHIFT => Some("editor.action.clipboardCutAction"),
        _ => None,
    }
}

fn insert_cursor_mods(p: Platform) -> Modifiers {
    match p {
        Platform::Linux => SHIFT | ALT,
        Platform::Windows => CTRL | ALT,
        Platform::Mac => ALT | CMD,
    }
}

/// The bound character of a key: the produced character when it is an ASCII letter or digit
/// (case-insensitive), otherwise the character at the key's US-layout position (`KeyZ`,
/// `Digit1`), like VS Code's `keyboard.dispatch` = `code`.
fn bound_char(produced: &str, physical: &str) -> Option<char> {
    let mut chars = produced.chars();
    if let (Some(ch), None) = (chars.next(), chars.next())
        && ch.is_ascii_alphanumeric()
    {
        return Some(ch.to_ascii_lowercase());
    }
    let mut code = physical
        .strip_prefix("Key")
        .or_else(|| physical.strip_prefix("Digit"))
        .into_iter()
        .flat_map(str::chars);
    match (code.next(), code.next()) {
        (Some(c), None) if c.is_ascii_alphanumeric() => Some(c.to_ascii_lowercase()),
        _ => None,
    }
}

fn character(c: &str, physical: &str, m: Modifiers, p: Platform) -> Option<&'static str> {
    let ch = bound_char(c, physical)?;
    let mac = p == Platform::Mac;
    // "Ctrl" of the table: Cmd on macOS.
    let primary = if mac { CMD } else { CTRL };
    match ch {
        'a' if m == primary => Some("editor.action.selectAll"),
        'z' if m == primary => Some("undo"),
        'y' if !mac && m == CTRL => Some("redo"),
        'z' if (p == Platform::Linux && m == CTRL | SHIFT) || (mac && m == CMD | SHIFT) => {
            Some("redo")
        }
        'c' if m == primary => Some("editor.action.clipboardCopyAction"),
        'x' if m == primary => Some("editor.action.clipboardCutAction"),
        'v' if m == primary => Some("editor.action.clipboardPasteAction"),
        'z' if m == ALT => Some("editor.action.toggleWordWrap"),
        'g' if m == CTRL => Some("workbench.action.gotoLine"),
        _ => None,
    }
}

/// The action bound to `key` with `mods` on `platform`, or `None`.
#[must_use]
pub fn lookup(key: &Key, physical: &str, mods: Modifiers, platform: Platform) -> Option<Action> {
    match key {
        Key::Named(NamedKey::Escape) if mods == NONE => Some(Action::Escape),
        Key::Named(k) => named(k, mods, platform).map(Action::Command),
        Key::Character(c) => character(c, physical, mods, platform).map(Action::Command),
    }
}

/// Whether a key press without a binding types its text: printable, non-control text, unless
/// Cmd is held (with or without Alt), Ctrl is held without Alt, or (Linux and Windows) Alt is held
/// without Ctrl. So `AltGr`
/// (Ctrl+Alt on Windows) and macOS Option type their characters.
#[must_use]
pub fn typed_text(text: Option<&str>, mods: Modifiers, platform: Platform) -> Option<&str> {
    let text = text?;
    let alt = mods.contains(ALT);
    let ctrl = mods.contains(CTRL);
    let blocked =
        mods.contains(CMD) || (ctrl && !alt) || (platform != Platform::Mac && alt && !ctrl);
    (!blocked && !text.is_empty() && !text.chars().any(char::is_control)).then_some(text)
}

/// Enter without Ctrl, Cmd or Alt types a line break (the `type` command's Enter rule).
#[must_use]
pub fn is_enter(key: &Key, mods: Modifiers) -> bool {
    matches!(key, Key::Named(NamedKey::Enter))
        && !(mods.contains(CTRL) || mods.contains(CMD) || mods.contains(ALT))
}

#[cfg(test)]
mod tests {
    use super::*;
    use Platform::{Linux, Mac, Windows};

    fn ch(c: &str) -> Key {
        Key::Character(c.to_owned())
    }

    fn nk(k: NamedKey) -> Key {
        Key::Named(k)
    }

    fn cmd(id: &'static str) -> Action {
        Action::Command(id)
    }

    /// One row of the spec's table: the same binding on the listed platforms.
    struct Row {
        platforms: &'static [Platform],
        key: Key,
        mods: Modifiers,
        want: Option<Action>,
    }

    fn row(platforms: &'static [Platform], key: Key, mods: Modifiers, id: &'static str) -> Row {
        Row {
            platforms,
            key,
            mods,
            want: Some(cmd(id)),
        }
    }

    const ALL: &[Platform] = &[Linux, Windows, Mac];
    const LW: &[Platform] = &[Linux, Windows];
    const LINUX: &[Platform] = &[Linux];
    const WIN: &[Platform] = &[Windows];
    const MAC: &[Platform] = &[Mac];

    #[allow(clippy::too_many_lines)]
    fn table() -> Vec<Row> {
        use NamedKey::{
            ArrowDown, ArrowLeft, ArrowRight, ArrowUp, Backspace, Delete, End, Home, Insert,
            PageDown, PageUp,
        };
        let s = SHIFT;
        let mut t = vec![];
        for (k, base) in [
            (ArrowLeft, "cursorLeft"),
            (ArrowRight, "cursorRight"),
            (ArrowUp, "cursorUp"),
            (ArrowDown, "cursorDown"),
            (Home, "cursorHome"),
            (End, "cursorEnd"),
            (PageUp, "cursorPageUp"),
            (PageDown, "cursorPageDown"),
        ] {
            let select: &'static str = Box::leak(format!("{base}Select").into_boxed_str());
            t.push(row(ALL, nk(k.clone()), NONE, base));
            t.push(row(ALL, nk(k), s, select));
        }
        // Top / bottom.
        t.push(row(LW, nk(Home), CTRL, "cursorTop"));
        t.push(row(LW, nk(Home), CTRL | s, "cursorTopSelect"));
        t.push(row(LW, nk(End), CTRL, "cursorBottom"));
        t.push(row(LW, nk(End), CTRL | s, "cursorBottomSelect"));
        t.push(row(MAC, nk(ArrowUp), CMD, "cursorTop"));
        t.push(row(MAC, nk(ArrowUp), CMD | s, "cursorTopSelect"));
        t.push(row(MAC, nk(ArrowDown), CMD, "cursorBottom"));
        t.push(row(MAC, nk(ArrowDown), CMD | s, "cursorBottomSelect"));
        // macOS Home/End alternates.
        t.push(row(MAC, nk(ArrowLeft), CMD, "cursorHome"));
        t.push(row(MAC, nk(ArrowRight), CMD, "cursorEnd"));
        t.push(row(MAC, nk(ArrowLeft), CMD | s, "cursorHomeSelect"));
        t.push(row(MAC, nk(ArrowRight), CMD | s, "cursorEndSelect"));
        // Scrolling.
        t.push(row(LW, nk(ArrowUp), CTRL, "scrollLineUp"));
        t.push(row(LW, nk(ArrowDown), CTRL, "scrollLineDown"));
        t.push(row(MAC, nk(PageUp), CTRL, "scrollLineUp"));
        t.push(row(MAC, nk(PageDown), CTRL, "scrollLineDown"));
        // Select all, multi-cursor.
        t.push(row(LW, ch("a"), CTRL, "editor.action.selectAll"));
        t.push(row(MAC, ch("a"), CMD, "editor.action.selectAll"));
        t.push(row(
            LINUX,
            nk(ArrowUp),
            s | ALT,
            "editor.action.insertCursorAbove",
        ));
        t.push(row(
            LINUX,
            nk(ArrowDown),
            s | ALT,
            "editor.action.insertCursorBelow",
        ));
        t.push(row(
            WIN,
            nk(ArrowUp),
            CTRL | ALT,
            "editor.action.insertCursorAbove",
        ));
        t.push(row(
            WIN,
            nk(ArrowDown),
            CTRL | ALT,
            "editor.action.insertCursorBelow",
        ));
        t.push(row(
            MAC,
            nk(ArrowUp),
            ALT | CMD,
            "editor.action.insertCursorAbove",
        ));
        t.push(row(
            MAC,
            nk(ArrowDown),
            ALT | CMD,
            "editor.action.insertCursorBelow",
        ));
        // Escape.
        t.push(Row {
            platforms: ALL,
            key: nk(NamedKey::Escape),
            mods: NONE,
            want: Some(Action::Escape),
        });
        // Deleting.
        t.push(row(ALL, nk(Backspace), NONE, "deleteLeft"));
        t.push(row(ALL, nk(Backspace), s, "deleteLeft"));
        t.push(row(ALL, nk(Delete), NONE, "deleteRight"));
        // Undo / redo.
        t.push(row(LW, ch("z"), CTRL, "undo"));
        t.push(row(MAC, ch("z"), CMD, "undo"));
        t.push(row(LW, ch("y"), CTRL, "redo"));
        t.push(row(LINUX, ch("Z"), CTRL | s, "redo"));
        t.push(row(MAC, ch("Z"), CMD | s, "redo"));
        // Clipboard.
        for (c, id) in [
            ("c", "editor.action.clipboardCopyAction"),
            ("x", "editor.action.clipboardCutAction"),
            ("v", "editor.action.clipboardPasteAction"),
        ] {
            t.push(row(LW, ch(c), CTRL, id));
            t.push(row(MAC, ch(c), CMD, id));
        }
        t.push(row(
            LW,
            nk(Insert),
            CTRL,
            "editor.action.clipboardCopyAction",
        ));
        t.push(row(LW, nk(Delete), s, "editor.action.clipboardCutAction"));
        t.push(row(LW, nk(Insert), s, "editor.action.clipboardPasteAction"));
        // Word wrap and Go to Line.
        t.push(row(ALL, ch("z"), ALT, "editor.action.toggleWordWrap"));
        t.push(row(ALL, ch("g"), CTRL, "workbench.action.gotoLine"));
        t
    }

    // spec: editor-view/interim-default-key-bindings
    #[test]
    fn every_binding_of_the_spec_table_resolves_on_its_platforms() {
        for r in table() {
            for &p in r.platforms {
                assert_eq!(
                    lookup(&r.key, "", r.mods, p),
                    r.want,
                    "{:?} {:?} on {p:?}",
                    r.key,
                    r.mods
                );
            }
        }
    }

    // spec: editor-view/interim-default-key-bindings
    #[test]
    fn bindings_do_not_leak_to_other_platforms() {
        // Cmd+Z only on macOS; Ctrl+Z not on macOS; Ctrl+Shift+Z is not redo on Windows or
        // macOS; Ctrl+Y is not redo on macOS.
        assert_eq!(lookup(&ch("z"), "", CMD, Linux), None);
        assert_eq!(lookup(&ch("z"), "", CTRL, Mac), None);
        assert_eq!(lookup(&ch("Z"), "", CTRL | SHIFT, Windows), None);
        assert_eq!(lookup(&ch("Z"), "", CTRL | SHIFT, Mac), None);
        assert_eq!(lookup(&ch("y"), "", CTRL, Mac), None);
        assert_eq!(lookup(&ch("c"), "", CTRL, Mac), None);
        assert_eq!(lookup(&nk(NamedKey::Home), "", CTRL, Mac), None);
        assert_eq!(lookup(&nk(NamedKey::Insert), "", CTRL, Mac), None);
        assert_eq!(lookup(&nk(NamedKey::Insert), "", SHIFT, Mac), None);
        assert_eq!(lookup(&nk(NamedKey::Delete), "", SHIFT, Mac), None);
    }

    // spec: editor-view/interim-default-key-bindings
    #[test]
    fn platform_specific_redo() {
        assert_eq!(lookup(&ch("Z"), "", CTRL | SHIFT, Linux), Some(cmd("redo")));
        assert_eq!(lookup(&ch("Z"), "", CMD | SHIFT, Mac), Some(cmd("redo")));
    }

    // spec: editor-view/interim-default-key-bindings
    #[test]
    fn escape_runs_remove_secondary_cursors_only_with_several_cursors() {
        assert_eq!(escape_command(1), "cancelSelection");
        assert_eq!(escape_command(2), "removeSecondaryCursors");
    }

    // spec: editor-view/interim-default-key-bindings
    #[test]
    fn printable_keys_type_unless_ctrl_cmd_or_alt_blocks_them() {
        assert_eq!(typed_text(Some("a"), NONE, Linux), Some("a"));
        assert_eq!(typed_text(Some("A"), SHIFT, Linux), Some("A"));
        assert_eq!(typed_text(Some("q"), CTRL, Linux), None);
        assert_eq!(typed_text(Some("q"), CMD, Mac), None);
        // macOS Cmd+Option+unbound key types nothing.
        assert_eq!(typed_text(Some("q"), CMD | ALT, Mac), None);
        assert_eq!(typed_text(Some("q"), ALT, Linux), None);
        assert_eq!(typed_text(Some("q"), ALT, Windows), None);
        assert_eq!(typed_text(Some("\u{1b}"), NONE, Linux), None);
        assert_eq!(typed_text(None, NONE, Linux), None);
    }

    // spec: editor-view/interim-default-key-bindings
    #[test]
    fn binding_by_key_position() {
        // macOS: Option+Z produces "Ω" at KeyZ.
        assert_eq!(
            lookup(&ch("Ω"), "KeyZ", ALT, Mac),
            Some(cmd("editor.action.toggleWordWrap"))
        );
        // Linux, Russian layout: Ctrl+Z produces "я" at KeyZ.
        assert_eq!(lookup(&ch("я"), "KeyZ", CTRL, Linux), Some(cmd("undo")));
        // Other positions on a non-Latin layout.
        assert_eq!(
            lookup(&ch("п"), "KeyG", CTRL, Linux),
            Some(cmd("workbench.action.gotoLine"))
        );
        assert_eq!(
            lookup(&ch("ф"), "KeyA", CTRL, Windows),
            Some(cmd("editor.action.selectAll"))
        );
        // An ASCII letter wins over the position (Dvorak: Ctrl+Z is on KeyZ's neighbour).
        assert_eq!(
            lookup(&ch("z"), "Semicolon", CTRL, Linux),
            Some(cmd("undo"))
        );
        assert_eq!(lookup(&ch("q"), "KeyZ", CTRL, Linux), None);
        // No position and no ASCII letter: unbound.
        assert_eq!(lookup(&ch("я"), "Unidentified", CTRL, Linux), None);
    }

    // spec: editor-view/interim-default-key-bindings
    #[test]
    fn altgr_and_option_characters_type() {
        // Windows AltGr arrives as Ctrl+Alt.
        assert_eq!(lookup(&ch("@"), "KeyQ", CTRL | ALT, Windows), None);
        assert_eq!(typed_text(Some("@"), CTRL | ALT, Windows), Some("@"));
        // macOS Option+A produces "å".
        assert_eq!(lookup(&ch("å"), "KeyA", ALT, Mac), None);
        assert_eq!(typed_text(Some("å"), ALT, Mac), Some("å"));
    }
}
