//! Platform-neutral input events and the pure translation from winit window events.
//!
//! No winit types appear in the public API. Pointer positions are logical pixels relative to the
//! window's inner area; wheel deltas are normalized so that a positive `y` means scrolling toward
//! the end of the document (and positive `x` toward the right).

use winit::event::{ElementState, MouseScrollDelta, WindowEvent};
use winit::keyboard::{Key as WKey, ModifiersState, NamedKey as WNamed, PhysicalKey};

/// Modifier key state: a small bit set (no `bitflags` dependency).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct Modifiers(u8);

impl Modifiers {
    pub const NONE: Modifiers = Modifiers(0);
    pub const SHIFT: Modifiers = Modifiers(1);
    pub const CTRL: Modifiers = Modifiers(2);
    pub const ALT: Modifiers = Modifiers(4);
    /// Super / Cmd / Windows key.
    pub const SUPER: Modifiers = Modifiers(8);

    /// Whether every modifier in `other` is set.
    pub const fn contains(self, other: Modifiers) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub const fn bits(self) -> u8 {
        self.0
    }
}

impl std::ops::BitOr for Modifiers {
    type Output = Modifiers;
    fn bitor(self, rhs: Modifiers) -> Modifiers {
        Modifiers(self.0 | rhs.0)
    }
}

impl std::ops::BitOrAssign for Modifiers {
    fn bitor_assign(&mut self, rhs: Modifiers) {
        self.0 |= rhs.0;
    }
}

impl From<ModifiersState> for Modifiers {
    fn from(s: ModifiersState) -> Self {
        let mut m = Modifiers::NONE;
        if s.shift_key() {
            m |= Modifiers::SHIFT;
        }
        if s.control_key() {
            m |= Modifiers::CTRL;
        }
        if s.alt_key() {
            m |= Modifiers::ALT;
        }
        if s.super_key() {
            m |= Modifiers::SUPER;
        }
        m
    }
}

/// Non-character keys.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum NamedKey {
    ArrowUp,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    Home,
    End,
    PageUp,
    PageDown,
    Backspace,
    Delete,
    Insert,
    Enter,
    Escape,
    Tab,
    Space,
    /// Function key `F1`..`F35`.
    F(u8),
    /// Any other named key, by its winit debug name (for example `"MediaPlayPause"`).
    Other(String),
}

/// The logical key of a key press.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Key {
    Named(NamedKey),
    Character(String),
}

/// Mouse button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
    Other(u16),
}

/// Wheel delta in the normalized direction (positive `y` = toward the end of the document).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WheelDelta {
    Lines {
        x: f32,
        y: f32,
    },
    /// Logical pixels.
    Pixels {
        x: f32,
        y: f32,
    },
}

/// A key press (releases are not delivered).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyEvent {
    pub key: Key,
    /// Platform-neutral physical key code: the name of the W3C `KeyboardEvent.code` style
    /// variant (for example `"KeyA"`, `"ArrowDown"`), or `"Unidentified"`.
    pub physical: String,
    pub repeat: bool,
    /// Text the key produces, if any.
    pub text: Option<String>,
    pub modifiers: Modifiers,
}

/// Input delivered to [`crate::App::on_input`].
#[derive(Debug, Clone, PartialEq)]
pub enum InputEvent {
    Key(KeyEvent),
    /// Logical pixels relative to the window's inner area.
    PointerMoved {
        x: f32,
        y: f32,
    },
    PointerLeft,
    Button {
        button: MouseButton,
        pressed: bool,
        modifiers: Modifiers,
    },
    Wheel {
        delta: WheelDelta,
        modifiers: Modifiers,
    },
    Focus(bool),
}

#[allow(clippy::cast_possible_truncation)]
fn f32_of(v: f64) -> f32 {
    v as f32
}

fn map_named(k: WNamed) -> NamedKey {
    match k {
        WNamed::ArrowUp => NamedKey::ArrowUp,
        WNamed::ArrowDown => NamedKey::ArrowDown,
        WNamed::ArrowLeft => NamedKey::ArrowLeft,
        WNamed::ArrowRight => NamedKey::ArrowRight,
        WNamed::Home => NamedKey::Home,
        WNamed::End => NamedKey::End,
        WNamed::PageUp => NamedKey::PageUp,
        WNamed::PageDown => NamedKey::PageDown,
        WNamed::Backspace => NamedKey::Backspace,
        WNamed::Delete => NamedKey::Delete,
        WNamed::Insert => NamedKey::Insert,
        WNamed::Enter => NamedKey::Enter,
        WNamed::Escape => NamedKey::Escape,
        WNamed::Tab => NamedKey::Tab,
        WNamed::Space => NamedKey::Space,
        other => {
            let name = format!("{other:?}");
            match name.strip_prefix('F').and_then(|n| n.parse::<u8>().ok()) {
                Some(n) => NamedKey::F(n),
                None => NamedKey::Other(name),
            }
        }
    }
}

fn physical_name(p: PhysicalKey) -> String {
    match p {
        PhysicalKey::Code(c) => format!("{c:?}"),
        PhysicalKey::Unidentified(_) => "Unidentified".to_owned(),
    }
}

/// Translate the parts of a winit key event. Split out of [`translate`] because winit's
/// `KeyEvent` cannot be constructed outside winit (so tests call this directly).
pub fn translate_key(
    logical: &WKey,
    physical: PhysicalKey,
    text: Option<&str>,
    repeat: bool,
    state: ElementState,
    modifiers: ModifiersState,
) -> Option<InputEvent> {
    if state != ElementState::Pressed {
        return None;
    }
    let key = match logical {
        WKey::Named(n) => Key::Named(map_named(*n)),
        WKey::Character(s) => Key::Character(s.to_string()),
        WKey::Unidentified(_) | WKey::Dead(_) => {
            Key::Named(NamedKey::Other("Unidentified".to_owned()))
        }
    };
    Some(InputEvent::Key(KeyEvent {
        key,
        physical: physical_name(physical),
        repeat,
        text: text.filter(|t| !t.is_empty()).map(str::to_owned),
        modifiers: modifiers.into(),
    }))
}

fn map_button(b: winit::event::MouseButton) -> MouseButton {
    use winit::event::MouseButton as W;
    match b {
        W::Left => MouseButton::Left,
        W::Right => MouseButton::Right,
        W::Middle => MouseButton::Middle,
        W::Back => MouseButton::Back,
        W::Forward => MouseButton::Forward,
        W::Other(n) => MouseButton::Other(n),
    }
}

/// Normalize winit's wheel delta. winit: positive means content moves right/down (scrolling
/// toward the start), so both axes are negated.
fn map_wheel(delta: MouseScrollDelta, scale_factor: f64) -> WheelDelta {
    match delta {
        MouseScrollDelta::LineDelta(x, y) => WheelDelta::Lines { x: -x, y: -y },
        MouseScrollDelta::PixelDelta(p) => WheelDelta::Pixels {
            x: f32_of(-p.x / scale_factor),
            y: f32_of(-p.y / scale_factor),
        },
    }
}

/// Convert a winit window event to an [`InputEvent`], or `None` for events that are not input.
/// `modifiers` is the current modifier state (tracked from `ModifiersChanged`).
pub fn translate(
    event: &WindowEvent,
    scale_factor: f64,
    modifiers: ModifiersState,
) -> Option<InputEvent> {
    match event {
        // Synthetic presses are sent by winit for keys already held when focus is gained
        // (X11, Windows); VS Code never sees those, so drop them.
        WindowEvent::KeyboardInput {
            event: e,
            is_synthetic: false,
            ..
        } => translate_key(
            &e.logical_key,
            e.physical_key,
            e.text.as_deref(),
            e.repeat,
            e.state,
            modifiers,
        ),
        WindowEvent::CursorMoved { position, .. } => Some(InputEvent::PointerMoved {
            x: f32_of(position.x / scale_factor),
            y: f32_of(position.y / scale_factor),
        }),
        WindowEvent::CursorLeft { .. } => Some(InputEvent::PointerLeft),
        WindowEvent::MouseInput { state, button, .. } => Some(InputEvent::Button {
            button: map_button(*button),
            pressed: *state == ElementState::Pressed,
            modifiers: modifiers.into(),
        }),
        WindowEvent::MouseWheel { delta, .. } => Some(InputEvent::Wheel {
            delta: map_wheel(*delta, scale_factor),
            modifiers: modifiers.into(),
        }),
        WindowEvent::Focused(f) => Some(InputEvent::Focus(*f)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::dpi::PhysicalPosition;
    use winit::event::{DeviceId, TouchPhase};
    use winit::keyboard::KeyCode;

    // spec: platform/input-event-delivery
    #[test]
    fn key_with_modifiers() {
        let ev = translate_key(
            &WKey::Named(WNamed::ArrowDown),
            PhysicalKey::Code(KeyCode::ArrowDown),
            None,
            false,
            ElementState::Pressed,
            ModifiersState::SHIFT,
        )
        .unwrap();
        let InputEvent::Key(k) = ev else {
            panic!("not a key event")
        };
        assert_eq!(k.key, Key::Named(NamedKey::ArrowDown));
        assert_eq!(k.modifiers, Modifiers::SHIFT);
        assert_eq!(k.text, None);
        assert!(!k.repeat);
        assert_eq!(k.physical, "ArrowDown");
        // Releases are not delivered.
        assert!(
            translate_key(
                &WKey::Named(WNamed::ArrowDown),
                PhysicalKey::Code(KeyCode::ArrowDown),
                None,
                false,
                ElementState::Released,
                ModifiersState::empty(),
            )
            .is_none()
        );
    }

    #[test]
    fn character_key_carries_text_repeat_and_all_modifiers() {
        let mods = ModifiersState::CONTROL | ModifiersState::ALT | ModifiersState::SUPER;
        let ev = translate_key(
            &WKey::Character("a".into()),
            PhysicalKey::Code(KeyCode::KeyA),
            Some("a"),
            true,
            ElementState::Pressed,
            mods,
        )
        .unwrap();
        let InputEvent::Key(k) = ev else { panic!() };
        assert_eq!(k.key, Key::Character("a".to_owned()));
        assert_eq!(k.text.as_deref(), Some("a"));
        assert!(k.repeat);
        assert_eq!(
            k.modifiers,
            Modifiers::CTRL | Modifiers::ALT | Modifiers::SUPER
        );
        assert!(!k.modifiers.contains(Modifiers::SHIFT));
    }

    // spec: platform/input-event-delivery
    #[test]
    fn wheel_direction_is_normalized() {
        // winit: negative y = content moves up = scrolling toward the document end.
        let ev = WindowEvent::MouseWheel {
            device_id: DeviceId::dummy(),
            delta: MouseScrollDelta::LineDelta(0.0, -1.0),
            phase: TouchPhase::Moved,
        };
        let out = translate(&ev, 1.0, ModifiersState::empty()).unwrap();
        assert_eq!(
            out,
            InputEvent::Wheel {
                delta: WheelDelta::Lines { x: 0.0, y: 1.0 },
                modifiers: Modifiers::NONE
            }
        );
    }

    #[test]
    fn pixel_wheel_is_logical_and_normalized() {
        let ev = WindowEvent::MouseWheel {
            device_id: DeviceId::dummy(),
            delta: MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, -40.0)),
            phase: TouchPhase::Moved,
        };
        let out = translate(&ev, 2.0, ModifiersState::SHIFT).unwrap();
        assert_eq!(
            out,
            InputEvent::Wheel {
                delta: WheelDelta::Pixels { x: 0.0, y: 20.0 },
                modifiers: Modifiers::SHIFT
            }
        );
    }

    // spec: platform/input-event-delivery
    #[test]
    fn pointer_position_is_logical() {
        let ev = WindowEvent::CursorMoved {
            device_id: DeviceId::dummy(),
            position: PhysicalPosition::new(200.0, 100.0),
        };
        assert_eq!(
            translate(&ev, 2.0, ModifiersState::empty()),
            Some(InputEvent::PointerMoved { x: 100.0, y: 50.0 })
        );
        let left = WindowEvent::CursorLeft {
            device_id: DeviceId::dummy(),
        };
        assert_eq!(
            translate(&left, 2.0, ModifiersState::empty()),
            Some(InputEvent::PointerLeft)
        );
    }

    #[test]
    fn mouse_buttons_carry_modifiers() {
        let ev = WindowEvent::MouseInput {
            device_id: DeviceId::dummy(),
            state: ElementState::Pressed,
            button: winit::event::MouseButton::Left,
        };
        assert_eq!(
            translate(&ev, 1.0, ModifiersState::CONTROL),
            Some(InputEvent::Button {
                button: MouseButton::Left,
                pressed: true,
                modifiers: Modifiers::CTRL
            })
        );
    }

    // spec: platform/input-event-delivery
    #[test]
    fn focus_changes() {
        let m = ModifiersState::empty();
        assert_eq!(
            translate(&WindowEvent::Focused(false), 1.0, m),
            Some(InputEvent::Focus(false))
        );
        assert_eq!(
            translate(&WindowEvent::Focused(true), 1.0, m),
            Some(InputEvent::Focus(true))
        );
        assert_eq!(translate(&WindowEvent::Destroyed, 1.0, m), None);
    }
}
