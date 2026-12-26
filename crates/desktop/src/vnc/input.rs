//! Keyboard and pointer. VNC identifies a key by the symbol it produces (a keysym of X11), not by its
//! position.
use portopus_core::desktop::DesktopInput;

const CONTROL_LEFT: u32 = 0xffe3;
const ALT_GR: u32 = 0xfe03;
/// More than any keyboard; the oldest is released first.
const MAX_HELD: usize = 64;

#[derive(Default)]
pub(super) struct Input {
    /// Position of each key held and the keysym sent for it: with Shift changing in between, the
    /// symbol at the release is another one.
    held: Vec<(String, u32)>,
    pointer: (u16, u16),
    buttons: u8,
}

impl Input {
    pub(super) fn encode(
        &mut self,
        event: DesktopInput,
        (width, height): (u16, u16),
        out: &mut Vec<u8>,
    ) {
        let inside = |x: u16, y: u16| {
            (
                x.min(width.saturating_sub(1)),
                y.min(height.saturating_sub(1)),
            )
        };
        match event {
            DesktopInput::Key { code, key, down } => {
                let id = if code.is_empty() { key.clone() } else { code };
                if down {
                    self.press(id, &key, out);
                } else {
                    self.release(&id, out);
                }
            }
            DesktopInput::Pointer { x, y, buttons } => {
                self.pointer = inside(x, y);
                self.buttons = rfb_buttons(buttons);
                self.point(self.buttons, out);
            }
            DesktopInput::Wheel { x, y, dx, dy } => {
                self.pointer = inside(x, y);
                for (steps, back, forward) in [(dy, 1 << 3, 1 << 4), (dx, 1 << 5, 1 << 6)] {
                    let button = if steps < 0 { back } else { forward };
                    for _ in 0..steps.unsigned_abs() {
                        self.point(self.buttons | button, out);
                        self.point(self.buttons, out);
                    }
                }
            }
            DesktopInput::ReleaseAll => {
                while let Some((_, keysym)) = self.held.pop() {
                    send_key(out, keysym, false);
                }
                if self.buttons != 0 {
                    self.buttons = 0;
                    self.point(0, out);
                }
            }
        }
    }

    fn press(&mut self, id: String, key: &str, out: &mut Vec<u8>) {
        let Some(keysym) = keysym(&id, key) else {
            return;
        };
        // Windows sends AltGr as the left Control followed by the right Alt. Without letting go of
        // Control, "AltGr+Q" would be a shortcut and not a character.
        if keysym == ALT_GR {
            self.release("ControlLeft", out);
        } else if keysym == CONTROL_LEFT && self.held.iter().any(|(_, k)| *k == ALT_GR) {
            return;
        }
        if self.held.iter().any(|(i, k)| *i == id && *k != keysym) {
            self.release(&id, out);
        }
        // The same key again is the automatic repeat, which the server also wants.
        send_key(out, keysym, true);
        if !self.held.iter().any(|(i, _)| *i == id) {
            if self.held.len() == MAX_HELD {
                send_key(out, self.held.remove(0).1, false);
            }
            self.held.push((id, keysym));
        }
    }

    fn release(&mut self, id: &str, out: &mut Vec<u8>) {
        if let Some(i) = self.held.iter().position(|(held, _)| held == id) {
            send_key(out, self.held.remove(i).1, false);
        }
    }

    fn point(&self, buttons: u8, out: &mut Vec<u8>) {
        out.extend([5, buttons]);
        out.extend(self.pointer.0.to_be_bytes());
        out.extend(self.pointer.1.to_be_bytes());
    }
}

fn send_key(out: &mut Vec<u8>, keysym: u32, down: bool) {
    out.extend([4, u8::from(down), 0, 0]);
    out.extend(keysym.to_be_bytes());
}

/// The browser puts the right button before the middle one. RFB has no room for "forward".
fn rfb_buttons(browser: u8) -> u8 {
    [(1, 1), (2, 4), (4, 2), (8, 128)]
        .into_iter()
        .filter(|(from, _)| browser & from != 0)
        .fold(0, |all, (_, to)| all | to)
}

fn single(key: &str) -> Option<char> {
    let mut chars = key.chars();
    chars.next().filter(|_| chars.next().is_none())
}

fn keysym(code: &str, key: &str) -> Option<u32> {
    if let Some(pad) = code.strip_prefix("Numpad")
        && let Some(k) = keypad(pad, key)
    {
        return Some(k);
    }
    match single(key) {
        Some(c) => symbol(c),
        // A shortcut, such as Ctrl+Alt+Del, may only have the position.
        None => named(key, code).or_else(|| named(code, code)),
    }
}

/// With Num Lock off, the digits come as navigation keys.
fn keypad(pad: &str, key: &str) -> Option<u32> {
    if let Some(c) = single(key) {
        return Some(match c {
            '0'..='9' => 0xffb0 + (u32::from(c) - u32::from('0')),
            '*' => 0xffaa,
            '+' => 0xffab,
            // The Brazilian keyboard has both; the character says which one was meant.
            ',' => 0xffac,
            '-' => 0xffad,
            '.' => 0xffae,
            '/' => 0xffaf,
            '=' => 0xffbd,
            _ => return None,
        });
    }
    Some(match key {
        "Enter" => 0xff8d,
        "Home" => 0xff95,
        "ArrowLeft" => 0xff96,
        "ArrowUp" => 0xff97,
        "ArrowRight" => 0xff98,
        "ArrowDown" => 0xff99,
        "PageUp" => 0xff9a,
        "PageDown" => 0xff9b,
        "End" => 0xff9c,
        "Clear" => 0xff9d,
        "Insert" => 0xff9e,
        "Delete" => 0xff9f,
        _ if pad == "Enter" => 0xff8d,
        _ => return None,
    })
}

fn symbol(c: char) -> Option<u32> {
    let point = u32::from(c);
    Some(match point {
        // A combining accent is a dead key.
        0x300 => 0xfe50,
        0x301 => 0xfe51,
        0x302 => 0xfe52,
        0x303 => 0xfe53,
        0x304 => 0xfe54,
        0x306 => 0xfe55,
        0x307 => 0xfe56,
        0x308 => 0xfe57,
        0x30a => 0xfe58,
        0x30b => 0xfe59,
        0x30c => 0xfe5a,
        0x327 => 0xfe5b,
        0x328 => 0xfe5c,
        0x20..=0x7e | 0xa0..=0xff => point,
        _ if c.is_control() => return None,
        _ => 0x0100_0000 + point,
    })
}

/// `key` is the name; `code` only tells the side of a modifier. "Dead" has no keysym because the
/// browser does not say which accent it is.
fn named(key: &str, code: &str) -> Option<u32> {
    let side = |left, right| {
        if code.ends_with("Right") { right } else { left }
    };
    if let Some(n) = key.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()) {
        return (1..=35).contains(&n).then_some(0xffbd + n);
    }
    Some(match key {
        "Shift" | "ShiftLeft" | "ShiftRight" => side(0xffe1, 0xffe2),
        "Control" | "ControlLeft" | "ControlRight" => side(CONTROL_LEFT, 0xffe4),
        "Alt" | "AltLeft" | "AltRight" => side(0xffe9, 0xffea),
        "AltGraph" => ALT_GR,
        "Meta" | "MetaLeft" | "MetaRight" => side(0xffeb, 0xffec),
        "Backspace" => 0xff08,
        "Tab" => 0xff09,
        "Clear" => 0xff0b,
        "Enter" => 0xff0d,
        "Pause" => 0xff13,
        "ScrollLock" => 0xff14,
        "Escape" => 0xff1b,
        "NonConvert" => 0xff22,
        "Convert" => 0xff23,
        "Hiragana" | "Katakana" | "HiraganaKatakana" => 0xff27,
        "Hankaku" | "Zenkaku" | "ZenkakuHankaku" => 0xff2a,
        "HangulMode" => 0xff31,
        "HanjaMode" => 0xff34,
        "Home" => 0xff50,
        "ArrowLeft" => 0xff51,
        "ArrowUp" => 0xff52,
        "ArrowRight" => 0xff53,
        "ArrowDown" => 0xff54,
        "PageUp" => 0xff55,
        "PageDown" => 0xff56,
        "End" => 0xff57,
        "PrintScreen" => 0xff61,
        "Insert" => 0xff63,
        "ContextMenu" => 0xff67,
        "Help" => 0xff6a,
        "NumLock" => 0xff7f,
        "CapsLock" => 0xffe5,
        "Delete" => 0xffff,
        "Space" => 0x20,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs the events and reads back the messages: `(kind, value)`, with the keysym or the buttons.
    fn sent(events: Vec<DesktopInput>) -> Vec<(char, u32)> {
        let (mut input, mut out) = (Input::default(), Vec::new());
        for e in events {
            input.encode(e, (100, 100), &mut out);
        }
        let (mut rest, mut all) = (&out[..], Vec::new());
        while let Some(kind) = rest.first() {
            if *kind == 4 {
                let kind = if rest[1] == 1 { '+' } else { '-' };
                let keysym = u32::from_be_bytes(rest[4..8].try_into().unwrap());
                all.push((kind, keysym));
                rest = &rest[8..];
            } else {
                all.push(('p', u32::from(rest[1])));
                rest = &rest[6..];
            }
        }
        all
    }
    fn key(code: &str, key: &str, down: bool) -> DesktopInput {
        DesktopInput::Key {
            code: code.into(),
            key: key.into(),
            down,
        }
    }

    #[test]
    fn symbols_become_keysyms() {
        for (code, key, expected) in [
            ("KeyA", "a", 0x61),
            ("KeyA", "A", 0x41),
            ("Semicolon", "ç", 0xe7),
            ("KeyE", "€", 0x0100_20ac),
            ("KeyQ", "й", 0x0100_0439),
            ("", "😀", 0x0101_f600),
            ("Space", " ", 0x20),
            ("F1", "F1", 0xffbe),
            ("F12", "F12", 0xffc9),
            ("KeyF", "F", 0x46),
            ("ShiftRight", "Shift", 0xffe2),
            ("CapsLock", "Control", 0xffe3),
            ("AltRight", "Alt", 0xffea),
            ("AltRight", "AltGraph", 0xfe03),
            ("MetaLeft", "Meta", 0xffeb),
            ("Delete", "Delete", 0xffff),
            ("Delete", "Unidentified", 0xffff),
            ("NumpadDecimal", "Delete", 0xff9f),
            ("NumpadDecimal", ",", 0xffac),
            ("NumpadComma", ".", 0xffae),
            ("Numpad7", "7", 0xffb7),
            ("Numpad7", "Home", 0xff95),
            ("NumpadEnter", "Enter", 0xff8d),
            ("Enter", "Enter", 0xff0d),
            ("Digit7", "7", 0x37),
            ("", "\u{301}", 0xfe51),
            ("", "\u{303}", 0xfe53),
        ] {
            assert_eq!(keysym(code, key), Some(expected), "{code} {key}");
        }
        for (code, key) in [("Quote", "Dead"), ("KeyA", "Process"), ("", "\u{7}")] {
            assert_eq!(keysym(code, key), None, "{code} {key}");
        }
    }

    #[test]
    fn a_key_is_released_with_the_symbol_it_was_pressed_with() {
        let events = vec![
            key("ShiftLeft", "Shift", true),
            key("Digit1", "!", true),
            key("ShiftLeft", "Shift", false),
            key("Digit1", "1", false),
            key("Digit1", "1", false),
        ];
        let expected = [('+', 0xffe1), ('+', 0x21), ('-', 0xffe1), ('-', 0x21)];
        assert_eq!(sent(events), expected);
        // The symbol changes during the automatic repeat.
        let events = vec![
            key("KeyA", "a", true),
            key("KeyA", "a", true),
            key("KeyA", "A", true),
        ];
        let expected = [('+', 0x61), ('+', 0x61), ('-', 0x61), ('+', 0x41)];
        assert_eq!(sent(events), expected);
    }

    #[test]
    fn alt_gr_on_windows_does_not_hold_control() {
        let events = vec![
            key("ControlLeft", "Control", true),
            key("AltRight", "AltGraph", true),
            key("KeyQ", "/", true),
            key("ControlLeft", "Control", true),
            key("AltRight", "AltGraph", true),
            key("KeyQ", "/", false),
            key("ControlLeft", "Control", false),
            key("AltRight", "AltGraph", false),
        ];
        let expected = [
            ('+', 0xffe3),
            ('-', 0xffe3),
            ('+', 0xfe03),
            ('+', 0x2f),
            ('+', 0xfe03),
            ('-', 0x2f),
            ('-', 0xfe03),
        ];
        assert_eq!(sent(events), expected);
        // With an ordinary Alt, both are meant.
        let events = vec![
            key("ControlLeft", "Control", true),
            key("AltRight", "Alt", true),
        ];
        assert_eq!(sent(events), [('+', 0xffe3), ('+', 0xffea)]);
    }

    #[test]
    fn buttons_wheel_and_releasing_everything() {
        let at = |buttons| DesktopInput::Pointer {
            x: 500,
            y: 5,
            buttons,
        };
        assert_eq!(
            sent(vec![at(1), at(2), at(4), at(8), at(16)]),
            [('p', 1), ('p', 4), ('p', 2), ('p', 128), ('p', 0)]
        );
        let wheel = DesktopInput::Wheel {
            x: 1,
            y: 1,
            dx: 1,
            dy: -2,
        };
        assert_eq!(
            sent(vec![at(1), wheel]),
            [1, 9, 1, 9, 1, 65, 1].map(|b| ('p', b))
        );
        let events = vec![
            key("KeyA", "a", true),
            at(1),
            DesktopInput::ReleaseAll,
            DesktopInput::ReleaseAll,
        ];
        assert_eq!(sent(events), [('+', 0x61), ('p', 1), ('-', 0x61), ('p', 0)]);
        let mut out = Vec::new();
        Input::default().encode(at(0), (100, 100), &mut out);
        assert_eq!(out, [5, 0, 0, 99, 0, 5], "stays inside the screen");
    }

    #[test]
    fn keys_that_are_never_released_do_not_pile_up() {
        let mut input = Input::default();
        for i in 0..1000 {
            let e = key(&format!("x{i}"), "a", true);
            input.encode(e, (1, 1), &mut Vec::new());
        }
        assert_eq!(input.held.len(), MAX_HELD);
    }
}
