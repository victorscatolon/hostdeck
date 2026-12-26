//! Keyboard and mouse of the browser as RDP input events.
use ironrdp::pdu::input::fast_path::{FastPathInputEvent, KeyboardFlags, SynchronizeFlags};
use ironrdp::pdu::input::mouse::PointerFlags;
use ironrdp::pdu::input::mouse_x::PointerXFlags;
use ironrdp::pdu::input::{MousePdu, MouseXPdu};
use portopus_core::desktop::DesktopInput;

/// Position of a key, as a PC keyboard reports it (set 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Scan {
    code: u8,
    extended: bool,
}

const fn plain(code: u8) -> Option<Scan> {
    Some(Scan {
        code,
        extended: false,
    })
}
const fn extended(code: u8) -> Option<Scan> {
    Some(Scan {
        code,
        extended: true,
    })
}

const CONTROL_LEFT: Scan = Scan {
    code: 0x1D,
    extended: false,
};
const CONTROL_RIGHT: Scan = Scan {
    code: 0x1D,
    extended: true,
};
const SHIFTS: [Scan; 2] = [
    Scan {
        code: 0x2A,
        extended: false,
    },
    Scan {
        code: 0x36,
        extended: false,
    },
];
/// Ctrl, Alt and Windows, on both sides.
const COMBINING: [Scan; 6] = [
    CONTROL_LEFT,
    CONTROL_RIGHT,
    Scan {
        code: 0x38,
        extended: false,
    },
    Scan {
        code: 0x38,
        extended: true,
    },
    Scan {
        code: 0x5B,
        extended: true,
    },
    Scan {
        code: 0x5C,
        extended: true,
    },
];

/// From `KeyboardEvent.code`. Pause is not here because it is a sequence.
fn scancode(code: &str) -> Option<Scan> {
    match code {
        "Escape" => plain(0x01),
        "Digit1" => plain(0x02),
        "Digit2" => plain(0x03),
        "Digit3" => plain(0x04),
        "Digit4" => plain(0x05),
        "Digit5" => plain(0x06),
        "Digit6" => plain(0x07),
        "Digit7" => plain(0x08),
        "Digit8" => plain(0x09),
        "Digit9" => plain(0x0A),
        "Digit0" => plain(0x0B),
        "Minus" => plain(0x0C),
        "Equal" => plain(0x0D),
        "Backspace" => plain(0x0E),
        "Tab" => plain(0x0F),
        "KeyQ" => plain(0x10),
        "KeyW" => plain(0x11),
        "KeyE" => plain(0x12),
        "KeyR" => plain(0x13),
        "KeyT" => plain(0x14),
        "KeyY" => plain(0x15),
        "KeyU" => plain(0x16),
        "KeyI" => plain(0x17),
        "KeyO" => plain(0x18),
        "KeyP" => plain(0x19),
        "BracketLeft" => plain(0x1A),
        "BracketRight" => plain(0x1B),
        "Enter" => plain(0x1C),
        "ControlLeft" => Some(CONTROL_LEFT),
        "KeyA" => plain(0x1E),
        "KeyS" => plain(0x1F),
        "KeyD" => plain(0x20),
        "KeyF" => plain(0x21),
        "KeyG" => plain(0x22),
        "KeyH" => plain(0x23),
        "KeyJ" => plain(0x24),
        "KeyK" => plain(0x25),
        "KeyL" => plain(0x26),
        "Semicolon" => plain(0x27),
        "Quote" => plain(0x28),
        "Backquote" => plain(0x29),
        "ShiftLeft" => plain(0x2A),
        // The same key: next to Enter on some keyboards, above it on others.
        "Backslash" | "IntlHash" => plain(0x2B),
        "KeyZ" => plain(0x2C),
        "KeyX" => plain(0x2D),
        "KeyC" => plain(0x2E),
        "KeyV" => plain(0x2F),
        "KeyB" => plain(0x30),
        "KeyN" => plain(0x31),
        "KeyM" => plain(0x32),
        "Comma" => plain(0x33),
        "Period" => plain(0x34),
        "Slash" => plain(0x35),
        "ShiftRight" => plain(0x36),
        "NumpadMultiply" => plain(0x37),
        "AltLeft" => plain(0x38),
        "Space" => plain(0x39),
        "CapsLock" => plain(0x3A),
        "F1" => plain(0x3B),
        "F2" => plain(0x3C),
        "F3" => plain(0x3D),
        "F4" => plain(0x3E),
        "F5" => plain(0x3F),
        "F6" => plain(0x40),
        "F7" => plain(0x41),
        "F8" => plain(0x42),
        "F9" => plain(0x43),
        "F10" => plain(0x44),
        "NumLock" => plain(0x45),
        "ScrollLock" => plain(0x46),
        "Numpad7" => plain(0x47),
        "Numpad8" => plain(0x48),
        "Numpad9" => plain(0x49),
        "NumpadSubtract" => plain(0x4A),
        "Numpad4" => plain(0x4B),
        "Numpad5" => plain(0x4C),
        "Numpad6" => plain(0x4D),
        "NumpadAdd" => plain(0x4E),
        "Numpad1" => plain(0x4F),
        "Numpad2" => plain(0x50),
        "Numpad3" => plain(0x51),
        "Numpad0" => plain(0x52),
        "NumpadDecimal" => plain(0x53),
        "IntlBackslash" => plain(0x56),
        "F11" => plain(0x57),
        "F12" => plain(0x58),
        "NumpadEqual" => plain(0x59),
        "F13" => plain(0x64),
        "F14" => plain(0x65),
        "F15" => plain(0x66),
        "F16" => plain(0x67),
        "F17" => plain(0x68),
        "F18" => plain(0x69),
        "F19" => plain(0x6A),
        "F20" => plain(0x6B),
        "F21" => plain(0x6C),
        "F22" => plain(0x6D),
        "F23" => plain(0x6E),
        "KanaMode" => plain(0x70),
        "Lang2" => plain(0x71),
        "Lang1" => plain(0x72),
        // The key of "/" and "?" on ABNT2 keyboards.
        "IntlRo" => plain(0x73),
        "F24" => plain(0x76),
        "Convert" => plain(0x79),
        "NonConvert" => plain(0x7B),
        "IntlYen" => plain(0x7D),
        // The "." of the numeric keypad on ABNT2 keyboards.
        "NumpadComma" => plain(0x7E),
        "MediaTrackPrevious" => extended(0x10),
        "MediaTrackNext" => extended(0x19),
        "NumpadEnter" => extended(0x1C),
        "ControlRight" => Some(CONTROL_RIGHT),
        "AudioVolumeMute" => extended(0x20),
        "MediaPlayPause" => extended(0x22),
        "MediaStop" => extended(0x24),
        "AudioVolumeDown" => extended(0x2E),
        "AudioVolumeUp" => extended(0x30),
        "NumpadDivide" => extended(0x35),
        "PrintScreen" => extended(0x37),
        "AltRight" => extended(0x38),
        "Home" => extended(0x47),
        "ArrowUp" => extended(0x48),
        "PageUp" => extended(0x49),
        "ArrowLeft" => extended(0x4B),
        "ArrowRight" => extended(0x4D),
        "End" => extended(0x4F),
        "ArrowDown" => extended(0x50),
        "PageDown" => extended(0x51),
        "Insert" => extended(0x52),
        "Delete" => extended(0x53),
        "MetaLeft" => extended(0x5B),
        "MetaRight" => extended(0x5C),
        "ContextMenu" => extended(0x5D),
        _ => None,
    }
}

fn key_event(scan: Scan, down: bool) -> FastPathInputEvent {
    let mut flags = KeyboardFlags::empty();
    flags.set(KeyboardFlags::EXTENDED, scan.extended);
    flags.set(KeyboardFlags::RELEASE, !down);
    FastPathInputEvent::KeyboardEvent(flags, scan.code)
}

/// Units of one step of the wheel.
const STEP: i16 = 120;
/// A single movement of a wheel never needs more.
const MAX_STEPS: u8 = 20;

const LEFT: u8 = 1;
const RIGHT: u8 = 2;
const MIDDLE: u8 = 4;
const BACK: u8 = 8;
const FORWARD: u8 = 16;

/// What is held on the remote computer.
#[derive(Debug, Default)]
pub struct Input {
    keys: Vec<Scan>,
    buttons: u8,
    at: (u16, u16),
    /// Caps Lock and Num Lock as the server was told, `None` until a key shows how they are here.
    caps: Option<bool>,
    num: Option<bool>,
}

impl Input {
    pub fn apply(
        &mut self,
        event: DesktopInput,
        size: (u16, u16),
        out: &mut Vec<FastPathInputEvent>,
    ) {
        match event {
            DesktopInput::Key { code, key, down } => self.key(&code, &key, down, out),
            DesktopInput::Pointer { x, y, buttons } => {
                let to = inside(x, y, size);
                if to != self.at {
                    self.at = to;
                    // Only the last of consecutive movements matters.
                    if let Some(FastPathInputEvent::MouseEvent(last)) = out.last_mut()
                        && last.flags == PointerFlags::MOVE
                    {
                        (last.x_position, last.y_position) = to;
                    } else {
                        out.push(self.mouse(PointerFlags::MOVE, 0));
                    }
                }
                self.press(buttons, out);
            }
            DesktopInput::Wheel { x, y, dx, dy } => {
                self.at = inside(x, y, size);
                // RDP counts up as positive.
                self.wheel(PointerFlags::VERTICAL_WHEEL, dy.unsigned_abs(), dy < 0, out);
                self.wheel(
                    PointerFlags::HORIZONTAL_WHEEL,
                    dx.unsigned_abs(),
                    dx > 0,
                    out,
                );
            }
            DesktopInput::ReleaseAll => {
                for scan in std::mem::take(&mut self.keys) {
                    out.push(key_event(scan, false));
                }
                self.press(0, out);
                // They may change while the keyboard belongs to another window.
                (self.caps, self.num) = (None, None);
            }
        }
    }

    fn key(&mut self, code: &str, key: &str, down: bool, out: &mut Vec<FastPathInputEvent>) {
        if code == "Pause" {
            if down {
                self.pause(out);
            }
            return;
        }
        let Some(scan) = scancode(code) else {
            // The keyboard of a phone tells the character, and no position for it.
            if code.is_empty() {
                Self::character(key, down, out);
            }
            return;
        };
        if down {
            self.locks(code, key, out);
            match code {
                "CapsLock" => self.caps = self.caps.map(|on| !on),
                "NumLock" => self.num = self.num.map(|on| !on),
                _ => {}
            }
            if !self.keys.contains(&scan) {
                self.keys.push(scan);
            }
        } else {
            self.keys.retain(|k| *k != scan);
        }
        out.push(key_event(scan, down));
    }

    fn character(key: &str, down: bool, out: &mut Vec<FastPathInputEvent>) {
        let named = match key {
            "Enter" => scancode("Enter"),
            "Backspace" => scancode("Backspace"),
            "Tab" => scancode("Tab"),
            _ => None,
        };
        if let Some(scan) = named {
            return out.push(key_event(scan, down));
        }
        if key.chars().count() != 1 {
            return;
        }
        let mut flags = KeyboardFlags::empty();
        flags.set(KeyboardFlags::RELEASE, !down);
        out.extend(
            key.encode_utf16()
                .map(|unit| FastPathInputEvent::UnicodeKeyboardEvent(flags, unit)),
        );
    }

    /// Pause has no release and is a sequence of its own, which with Ctrl becomes Break.
    fn pause(&self, out: &mut Vec<FastPathInputEvent>) {
        if self.keys.contains(&CONTROL_LEFT) || self.keys.contains(&CONTROL_RIGHT) {
            let cancel = Scan {
                code: 0x46,
                extended: true,
            };
            out.extend([key_event(cancel, true), key_event(cancel, false)]);
            return;
        }
        for flags in [KeyboardFlags::empty(), KeyboardFlags::RELEASE] {
            out.push(FastPathInputEvent::KeyboardEvent(
                flags | KeyboardFlags::EXTENDED1,
                0x1D,
            ));
            out.push(FastPathInputEvent::KeyboardEvent(flags, 0x45));
        }
    }

    /// The remote computer has its own Caps Lock and Num Lock. The symbol the key produced here tells
    /// how they should be.
    fn locks(&mut self, code: &str, key: &str, out: &mut Vec<FastPathInputEvent>) {
        if self.keys.iter().any(|k| COMBINING.contains(k)) {
            return;
        }
        let shift = self.keys.iter().any(|k| SHIFTS.contains(k));
        let (mut caps, mut num) = (self.caps, self.num);
        let symbol = match key.as_bytes() {
            [one] => Some(*one),
            _ => None,
        };
        if let Some(letter) = symbol.filter(u8::is_ascii_alphabetic) {
            caps = Some(letter.is_ascii_uppercase() != shift);
        } else if !shift && matches!(code.strip_prefix("Numpad"), Some(n) if n.len() == 1) {
            num = Some(symbol.is_some_and(|s| s.is_ascii_digit()));
        }
        if (caps, num) == (self.caps, self.num) {
            return;
        }
        (self.caps, self.num) = (caps, num);
        let mut flags = SynchronizeFlags::empty();
        flags.set(SynchronizeFlags::CAPS_LOCK, caps.unwrap_or(false));
        flags.set(SynchronizeFlags::NUM_LOCK, num.unwrap_or(true));
        out.push(FastPathInputEvent::SyncEvent(flags));
        // The server also releases every key with it.
        for scan in self.keys.iter().filter(|k| SHIFTS.contains(k)) {
            out.push(key_event(*scan, true));
        }
    }

    fn mouse(&self, flags: PointerFlags, wheel: i16) -> FastPathInputEvent {
        FastPathInputEvent::MouseEvent(MousePdu {
            flags,
            number_of_wheel_rotation_units: wheel,
            x_position: self.at.0,
            y_position: self.at.1,
        })
    }

    fn press(&mut self, buttons: u8, out: &mut Vec<FastPathInputEvent>) {
        let changed = self.buttons ^ buttons;
        self.buttons = buttons;
        for (bit, flag) in [
            (LEFT, PointerFlags::LEFT_BUTTON),
            (RIGHT, PointerFlags::RIGHT_BUTTON),
            (MIDDLE, PointerFlags::MIDDLE_BUTTON_OR_WHEEL),
        ] {
            if changed & bit != 0 {
                let down = if buttons & bit != 0 {
                    PointerFlags::DOWN
                } else {
                    PointerFlags::empty()
                };
                out.push(self.mouse(flag | down, 0));
            }
        }
        for (bit, flag) in [
            (BACK, PointerXFlags::BUTTON1),
            (FORWARD, PointerXFlags::BUTTON2),
        ] {
            if changed & bit != 0 {
                let down = if buttons & bit != 0 {
                    PointerXFlags::DOWN
                } else {
                    PointerXFlags::empty()
                };
                out.push(FastPathInputEvent::MouseEventEx(MouseXPdu {
                    flags: flag | down,
                    x_position: self.at.0,
                    y_position: self.at.1,
                }));
            }
        }
    }

    fn wheel(
        &self,
        axis: PointerFlags,
        steps: u8,
        positive: bool,
        out: &mut Vec<FastPathInputEvent>,
    ) {
        let units = if positive { STEP } else { -STEP };
        for _ in 0..steps.min(MAX_STEPS) {
            out.push(self.mouse(axis, units));
        }
    }
}

fn inside(x: u16, y: u16, (width, height): (u16, u16)) -> (u16, u16) {
    (
        x.min(width.saturating_sub(1)),
        y.min(height.saturating_sub(1)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (u16, u16) = (100, 50);

    fn key(code: &str, key: &str, down: bool) -> DesktopInput {
        DesktopInput::Key {
            code: code.into(),
            key: key.into(),
            down,
        }
    }
    fn run(input: &mut Input, events: impl IntoIterator<Item = DesktopInput>) -> Vec<String> {
        let mut out = Vec::new();
        for e in events {
            input.apply(e, SIZE, &mut out);
        }
        out.iter().map(show).collect()
    }
    fn show(e: &FastPathInputEvent) -> String {
        match e {
            FastPathInputEvent::KeyboardEvent(f, code) => {
                let prefix = if f.contains(KeyboardFlags::EXTENDED) {
                    "e0 "
                } else if f.contains(KeyboardFlags::EXTENDED1) {
                    "e1 "
                } else {
                    ""
                };
                let up = if f.contains(KeyboardFlags::RELEASE) {
                    " up"
                } else {
                    ""
                };
                format!("{prefix}{code:02x}{up}")
            }
            FastPathInputEvent::SyncEvent(f) => format!("sync {}", f.bits()),
            FastPathInputEvent::MouseEvent(m) => format!(
                "mouse {:04x} {} {},{}",
                m.flags.bits(),
                m.number_of_wheel_rotation_units,
                m.x_position,
                m.y_position
            ),
            FastPathInputEvent::MouseEventEx(m) => format!("mousex {:04x}", m.flags.bits()),
            other => format!("{other:?}"),
        }
    }

    #[test]
    fn keys_go_by_position_including_the_brazilian_ones() {
        for (code, expected) in [
            ("IntlRo", "73"),
            ("IntlBackslash", "56"),
            ("NumpadComma", "7e"),
            ("Semicolon", "27"),
            ("PrintScreen", "e0 37"),
            ("NumpadEnter", "e0 1c"),
            ("Enter", "1c"),
            ("Delete", "e0 53"),
            ("NumpadDecimal", "53"),
            ("AltRight", "e0 38"),
            ("MetaLeft", "e0 5b"),
        ] {
            let mut input = Input::default();
            let out = run(&mut input, [key(code, "", true), key(code, "", false)]);
            assert_eq!(
                out,
                [expected.to_owned(), format!("{expected} up")],
                "{code}"
            );
        }
        assert!(run(&mut Input::default(), [key("Nonsense", "x", true)]).is_empty());
    }

    #[test]
    fn no_two_keys_share_a_position() {
        let source = include_str!("input.rs");
        let table = source
            .split_once("fn scancode")
            .and_then(|(_, rest)| rest.split_once("_ => None"))
            .unwrap()
            .0;
        let mut seen = std::collections::HashMap::new();
        for code in table.split('"').skip(1).step_by(2) {
            let Some(scan) = scancode(code) else {
                continue;
            };
            if code != "IntlHash" {
                let before = seen.insert((scan.code, scan.extended), code);
                assert_eq!(before, None, "{code}");
            }
        }
        assert!(seen.len() > 120, "{}", seen.len());
    }

    #[test]
    fn a_repeated_key_is_pressed_again_without_a_release() {
        let out = run(
            &mut Input::default(),
            [
                key("ArrowDown", "", true),
                key("ArrowDown", "", true),
                key("ArrowDown", "", false),
            ],
        );
        assert_eq!(out, ["e0 50", "e0 50", "e0 50 up"]);
    }

    #[test]
    fn pause_is_a_sequence_and_ctrl_makes_it_break() {
        let mut input = Input::default();
        let out = run(
            &mut input,
            [key("Pause", "Pause", true), key("Pause", "Pause", false)],
        );
        assert_eq!(out, ["e1 1d", "45", "e1 1d up", "45 up"]);
        let out = run(
            &mut input,
            [
                key("ControlLeft", "Control", true),
                key("Pause", "Cancel", true),
            ],
        );
        assert_eq!(out, ["1d", "e0 46", "e0 46 up"]);
    }

    #[test]
    fn a_character_without_a_position_goes_as_unicode() {
        let mut input = Input::default();
        let mut out = Vec::new();
        for down in [true, false] {
            input.apply(key("", "ç", down), SIZE, &mut out);
        }
        assert!(matches!(
            out[..],
            [
                FastPathInputEvent::UnicodeKeyboardEvent(pressed, 0xe7),
                FastPathInputEvent::UnicodeKeyboardEvent(KeyboardFlags::RELEASE, 0xe7),
            ] if pressed.is_empty()
        ));
        assert_eq!(run(&mut input, [key("", "Enter", true)]), ["1c"]);
        assert!(run(&mut input, [key("", "Unidentified", true)]).is_empty());
    }

    #[test]
    fn altgr_of_windows_leaves_nothing_held() {
        let mut input = Input::default();
        run(
            &mut input,
            [
                key("ControlLeft", "Control", true),
                key("AltRight", "AltGraph", true),
                key("KeyQ", "/", true),
                key("KeyQ", "/", false),
                key("ControlLeft", "Control", false),
                key("AltRight", "AltGraph", false),
            ],
        );
        assert!(input.keys.is_empty());
    }

    #[test]
    fn the_locks_follow_what_the_keys_produce() {
        let mut input = Input::default();
        assert_eq!(
            run(
                &mut input,
                [key("KeyA", "A", true), key("KeyA", "A", false)]
            ),
            ["sync 6", "1e", "1e up"]
        );
        // With Shift the letter comes out small, so Caps Lock is still on.
        let shifted = [
            key("ShiftLeft", "Shift", true),
            key("KeyA", "a", true),
            key("KeyA", "a", false),
        ];
        assert_eq!(run(&mut input, shifted), ["2a", "1e", "1e up"]);
        // Turned off without the key being seen: Shift is held again after the sync.
        assert_eq!(
            run(&mut input, [key("KeyB", "B", true)]),
            ["sync 2", "2a", "30"]
        );
        run(&mut input, [DesktopInput::ReleaseAll]);
        assert_eq!(
            run(&mut input, [key("Numpad7", "Home", true)]),
            ["sync 0", "47"]
        );
        // The key itself already changes it over there.
        run(
            &mut input,
            [
                key("NumLock", "NumLock", true),
                key("NumLock", "NumLock", false),
            ],
        );
        assert_eq!(run(&mut input, [key("Numpad8", "8", true)]), ["48"]);
        // In a shortcut, the symbol says nothing.
        run(&mut input, [key("ControlLeft", "Control", true)]);
        assert_eq!(run(&mut input, [key("KeyC", "C", true)]), ["2e"]);
    }

    #[test]
    fn buttons_and_positions() {
        let mut input = Input::default();
        let at = |x, y, buttons| DesktopInput::Pointer { x, y, buttons };
        let out = run(&mut input, [at(1, 1, 0), at(2, 2, 0), at(500, 500, 0)]);
        assert_eq!(out, ["mouse 0800 0 99,49"], "only the last movement");
        assert_eq!(
            run(&mut input, [at(99, 49, 1 | 2 | 4), at(99, 49, 8 | 16)]),
            [
                "mouse 9000 0 99,49",
                "mouse a000 0 99,49",
                "mouse c000 0 99,49",
                "mouse 1000 0 99,49",
                "mouse 2000 0 99,49",
                "mouse 4000 0 99,49",
                "mousex 8001",
                "mousex 8002",
            ]
        );
        assert_eq!(
            run(&mut input, [DesktopInput::ReleaseAll]),
            ["mousex 0001", "mousex 0002"]
        );
    }

    #[test]
    fn the_wheel_goes_down_and_right() {
        let wheel = |dx, dy| DesktopInput::Wheel { x: 5, y: 6, dx, dy };
        let mut input = Input::default();
        assert_eq!(run(&mut input, [wheel(0, 1)]), ["mouse 0200 -120 5,6"]);
        assert_eq!(run(&mut input, [wheel(1, 0)]), ["mouse 0400 120 5,6"]);
        assert_eq!(run(&mut input, [wheel(0, -128)]).len(), 20);
    }

    #[test]
    fn release_all_lets_go_of_every_key() {
        let mut input = Input::default();
        run(
            &mut input,
            [key("AltLeft", "Alt", true), key("Tab", "Tab", true)],
        );
        assert_eq!(
            run(&mut input, [DesktopInput::ReleaseAll]),
            ["38 up", "0f up"]
        );
        assert!(run(&mut input, [DesktopInput::ReleaseAll]).is_empty());
    }
}
