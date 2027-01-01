//! Keys as SPF writes and reads them: `Ctrl+Alt+F7`, `Num 1`, `VK_6B`, `PAD_LB+PAD_UP`. The names and the rules are
//! those of `native/spf/src/core/spf_keys.cpp`.

use std::fmt;

use crate::{games::loader_hotkeys::Chord, prelude::*};

/// A key and the modifiers held with it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SpfKey {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// Another key that has to be down.
    hold: Option<String>,
    /// The name SPF reads. One the manager does not know stands as the file has it.
    name: String,
}

struct Name {
    /// `KeyboardEvent.code`, empty for what is no key of a keyboard.
    code: &'static str,
    /// What is written. SPF of every version reads it.
    text: &'static str,
    label: &'static str,
    /// Other names, in lower case and without spaces.
    also: &'static [&'static str],
}

macro_rules! names {
    ($($code:literal $text:literal $label:literal [$($also:literal)*],)*) => {
        &[$(Name { code: $code, text: $text, label: $label, also: &[$($also),*] }),*]
    };
}

#[rustfmt::skip]
const NAMES: &[Name] = names![
    "Digit0" "0" "0" ["zero" "vk_30"], "Digit1" "1" "1" ["one" "vk_31"], "Digit2" "2" "2" ["two" "vk_32"],
    "Digit3" "3" "3" ["three" "vk_33"], "Digit4" "4" "4" ["four" "vk_34"], "Digit5" "5" "5" ["five" "vk_35"],
    "Digit6" "6" "6" ["six" "vk_36"], "Digit7" "7" "7" ["seven" "vk_37"], "Digit8" "8" "8" ["eight" "vk_38"],
    "Digit9" "9" "9" ["nine" "vk_39"],
    "Numpad0" "Num0" "Num 0" ["numpad0" "numpadzero" "vk_60"],
    "Numpad1" "Num1" "Num 1" ["numpad1" "numpadone" "vk_61"],
    "Numpad2" "Num2" "Num 2" ["numpad2" "numpadtwo" "vk_62"],
    "Numpad3" "Num3" "Num 3" ["numpad3" "numpadthree" "vk_63"],
    "Numpad4" "Num4" "Num 4" ["numpad4" "numpadfour" "vk_64"],
    "Numpad5" "Num5" "Num 5" ["numpad5" "numpadfive" "vk_65"],
    "Numpad6" "Num6" "Num 6" ["numpad6" "numpadsix" "vk_66"],
    "Numpad7" "Num7" "Num 7" ["numpad7" "numpadseven" "vk_67"],
    "Numpad8" "Num8" "Num 8" ["numpad8" "numpadeight" "vk_68"],
    "Numpad9" "Num9" "Num 9" ["numpad9" "numpadnine" "vk_69"],
    "NumpadAdd" "VK_6B" "Num +" ["add" "num+" "numplus" "numpadplus" "numpadadd" "numadd"], "NumpadSubtract" "VK_6D" "Num -" ["subtract" "num-" "numminus" "numpadminus" "numpadsubtract" "numsubtract"],
    "NumpadMultiply" "VK_6A" "Num *" ["multiply" "num*" "numpadmultiply" "nummultiply"], "NumpadDivide" "VK_6F" "Num /" ["divide" "num/" "numpaddivide" "numdivide"],
    "NumpadDecimal" "VK_6E" "Num ." ["decimal" "num." "numpaddecimal" "numpadperiod" "numdecimal"],
    "F13" "VK_7C" "F13" ["f13"], "F14" "VK_7D" "F14" ["f14"], "F15" "VK_7E" "F15" ["f15"], "F16" "VK_7F" "F16" ["f16"],
    "F17" "VK_80" "F17" ["f17"], "F18" "VK_81" "F18" ["f18"], "F19" "VK_82" "F19" ["f19"], "F20" "VK_83" "F20" ["f20"],
    "F21" "VK_84" "F21" ["f21"], "F22" "VK_85" "F22" ["f22"], "F23" "VK_86" "F23" ["f23"], "F24" "VK_87" "F24" ["f24"],
    "Insert" "Insert" "Insert" ["ins" "vk_2d"], "Delete" "Delete" "Delete" ["del" "vk_2e"],
    "Home" "Home" "Home" ["vk_24"], "End" "End" "End" ["vk_23"],
    "PageUp" "PageUp" "Page Up" ["pgup" "vk_21"], "PageDown" "PageDown" "Page Down" ["pgdn" "vk_22"],
    "ArrowUp" "VK_26" "↑" ["up" "uparrow" "arrowup"], "ArrowDown" "VK_28" "↓" ["down" "downarrow" "arrowdown"],
    "ArrowLeft" "VK_25" "←" ["left" "leftarrow" "arrowleft"], "ArrowRight" "VK_27" "→" ["right" "rightarrow" "arrowright"],
    "BracketLeft" "LeftBracket" "[" ["[" "vk_db"], "BracketRight" "RightBracket" "]" ["]" "vk_dd"],
    "Semicolon" "Semicolon" ";" [";" "vk_ba"], "Comma" "Comma" "," ["," "vk_bc"], "Period" "Period" "." ["." "vk_be" "dot"],
    "Slash" "Slash" "/" ["/" "vk_bf"], "Backquote" "Tilde" "`" ["`" "vk_c0" "backquote" "grave"], "Minus" "VK_BD" "-" ["hyphen" "minus" "dash" "-"],
    "Equal" "VK_BB" "=" ["equals" "equal" "="], "Backslash" "VK_DC" "\\" ["backslash" "\\"], "Quote" "VK_DE" "'" ["quote" "apostrophe" "'"],
    "Space" "Space" "Space" ["spacebar" "vk_20"], "Tab" "Tab" "Tab" ["vk_09" "vk_9"],
    "Escape" "Escape" "Esc" ["esc" "vk_1b"], "Enter" "VK_0D" "Enter" ["enter" "return" "vk_d"],
    "Backspace" "VK_08" "Backspace" ["backspace" "back" "vk_8"], "CapsLock" "VK_14" "Caps Lock" ["capslock"],
    "NumLock" "VK_90" "Num Lock" ["numlock"], "ScrollLock" "VK_91" "Scroll Lock" ["scrolllock"], "Pause" "VK_13" "Pause" ["pause" "break"],
    "PrintScreen" "VK_2C" "Print Screen" ["printscreen" "prtsc"], "ContextMenu" "VK_5D" "Menu" ["menu" "apps" "contextmenu"],
    "IntlBackslash" "VK_E2" "<>" ["oem102" "<>"],
    "ControlLeft" "Ctrl" "Ctrl" ["control" "vk_11"], "ShiftLeft" "Shift" "Shift" ["vk_10"], "AltLeft" "Alt" "Alt" ["vk_12"],
    "" "Mouse1" "@lbutton" ["leftmousebutton" "mouseleft" "vk_01"],
    "" "Mouse2" "@rbutton" ["rightmousebutton" "mouseright" "vk_02"],
    "" "Mouse3" "@mbutton" ["middlemousebutton" "mousemiddle" "vk_04"],
    "" "Mouse4" "@xbutton1" ["thumbmousebutton" "xbutton1" "vk_05" "vk_5"],
    "" "Mouse5" "@xbutton2" ["thumbmousebutton2" "xbutton2" "vk_06" "vk_6"],
    "" "WheelUp" "@wheel_up" ["mousescrollup" "mousewheelup"], "" "WheelDown" "@wheel_down" ["mousescrolldown" "mousewheeldown"],
    "" "PAD_A" "A" ["pad_cross" "gamepad_facebutton_bottom"], "" "PAD_B" "B" ["pad_circle" "gamepad_facebutton_right"],
    "" "PAD_X" "X" ["pad_square" "gamepad_facebutton_left"], "" "PAD_Y" "Y" ["pad_triangle" "gamepad_facebutton_top"],
    "" "PAD_LB" "LB" ["pad_l1" "gamepad_leftshoulder"], "" "PAD_RB" "RB" ["pad_r1" "gamepad_rightshoulder"],
    "" "PAD_LT" "LT" ["pad_l2" "gamepad_lefttrigger"], "" "PAD_RT" "RT" ["pad_r2" "gamepad_righttrigger"],
    "" "PAD_LS" "LS" ["pad_l3" "gamepad_leftthumbstick"], "" "PAD_RS" "RS" ["pad_r3" "gamepad_rightthumbstick"],
    "" "PAD_UP" "D-Pad ↑" ["gamepad_dpad_up"], "" "PAD_DOWN" "D-Pad ↓" ["gamepad_dpad_down"],
    "" "PAD_LEFT" "D-Pad ←" ["gamepad_dpad_left"], "" "PAD_RIGHT" "D-Pad →" ["gamepad_dpad_right"],
    "" "PAD_VIEW" "View" ["pad_back" "pad_select" "pad_create" "gamepad_special_left"],
    "" "PAD_MENU" "Menu" ["pad_start" "pad_options" "gamepad_special_right"],
    "" "PAD_LS_UP" "LS ↑" ["gamepad_leftstick_up"], "" "PAD_LS_DOWN" "LS ↓" ["gamepad_leftstick_down"],
    "" "PAD_LS_LEFT" "LS ←" ["gamepad_leftstick_left"], "" "PAD_LS_RIGHT" "LS →" ["gamepad_leftstick_right"],
    "" "PAD_RS_UP" "RS ↑" ["gamepad_rightstick_up"], "" "PAD_RS_DOWN" "RS ↓" ["gamepad_rightstick_down"],
    "" "PAD_RS_LEFT" "RS ←" ["gamepad_rightstick_left"], "" "PAD_RS_RIGHT" "RS →" ["gamepad_rightstick_right"],
];

/// `a` to `z` and the function keys SPF has names for.
fn plain(name: &str) -> Option<String> {
    let letter = name.len() == 1 && name.as_bytes()[0].is_ascii_lowercase();
    let function = name.strip_prefix('f').and_then(|digits| digits.parse::<u8>().ok()).is_some_and(|n| (1..=12).contains(&n));
    if letter || function {
        return Some(name.to_ascii_uppercase());
    }
    let code = name.strip_prefix("vk_").and_then(|hex| u8::from_str_radix(hex, 16).ok())?;
    match code {
        b'A'..=b'Z' => Some(char::from(code).to_string()),
        0x70..=0x7b => Some(format!("F{}", code - 0x6f)),
        _ => None,
    }
}

fn known(name: &str) -> Option<&'static Name> {
    NAMES.iter().find(|known| known.text.eq_ignore_ascii_case(name) || known.also.contains(&name))
}

/// The one spelling of a key. One that is not known stays as it is.
fn one_name(name: &str) -> String {
    let lower = name.replace(' ', "").to_ascii_lowercase();
    plain(&lower).or_else(|| Some(known(&lower)?.text.to_owned())).unwrap_or_else(|| name.to_owned())
}

/// A label that begins with `@` names a text.
fn shown(name: &str) -> String {
    let label = NAMES.iter().find(|known| known.text == name).map_or(name, |known| known.label);
    label.strip_prefix('@').map_or_else(|| label.to_owned(), |key| t!(format!("settings.efmrKeys.mouse.{key}")))
}

impl SpfKey {
    /// Nothing for no key at all.
    pub fn parse(text: &str) -> Option<Self> {
        Self::with_modifier(text, "")
    }

    /// `modifier` stands in a line of its own in manifests.
    pub fn with_modifier(text: &str, modifier: &str) -> Option<Self> {
        let text = text.trim();
        let (held, name) = text.rsplit_once('+').filter(|(_, name)| !name.trim().is_empty()).unwrap_or(("", text));
        let name = name.trim();
        if name.is_empty() || name.eq_ignore_ascii_case("none") {
            return None;
        }
        let mut key = Self { ctrl: false, alt: false, shift: false, hold: None, name: one_name(name) };
        for word in held.split('+').chain(modifier.split(['+', ' ', ','])).map(str::trim) {
            match word.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => key.ctrl = true,
                "alt" => key.alt = true,
                "shift" => key.shift = true,
                "" | "none" => {}
                _ => key.hold = Some(one_name(word)),
            }
        }
        key.release_itself();
        Some(key)
    }

    /// A modifier as the key does not hold itself.
    fn release_itself(&mut self) {
        match self.name.as_str() {
            "Ctrl" => self.ctrl = false,
            "Alt" => self.alt = false,
            "Shift" => self.shift = false,
            _ => {}
        }
    }

    /// A pressed key. Nothing for one SPF has no name for.
    pub fn from_chord(chord: &Chord) -> Option<Self> {
        let Chord { ctrl, alt, shift, key: code } = chord;
        let twin = match code.as_str() {
            "ControlRight" => "ControlLeft",
            "ShiftRight" => "ShiftLeft",
            "AltRight" => "AltLeft",
            code => code,
        };
        let letter = twin.strip_prefix("Key").and_then(|letter| plain(&letter.to_ascii_lowercase()));
        let named = || NAMES.iter().find(|name| !name.code.is_empty() && name.code == twin).map(|name| name.text.to_owned());
        let name = letter.or_else(named).or_else(|| plain(&twin.to_ascii_lowercase()))?;
        let mut key = Self { ctrl: *ctrl, alt: *alt, shift: *shift, hold: None, name };
        key.release_itself();
        Some(key)
    }

    /// For a recorder. Nothing for a key it cannot name.
    pub fn chord(&self) -> Option<Chord> {
        let code = match NAMES.iter().find(|name| name.text == self.name) {
            Some(name) if name.code.is_empty() || self.hold.is_some() => return None,
            Some(name) => name.code.to_owned(),
            None if self.name.len() == 1 => format!("Key{}", self.name),
            None => plain(&self.name.to_ascii_lowercase())?,
        };
        Some(Chord { ctrl: self.ctrl, alt: self.alt, shift: self.shift, key: code })
    }

    /// It is not pressed alone.
    pub fn has_modifier(&self) -> bool {
        self.ctrl || self.alt || self.shift || self.hold.is_some()
    }

    /// Ctrl, Shift or Alt alone, which only the camera takes.
    pub fn is_modifier(&self) -> bool {
        matches!(self.name.as_str(), "Ctrl" | "Shift" | "Alt")
    }

    pub(super) fn name(&self) -> &str {
        &self.name
    }

    pub fn same_key(&self, other: &Self) -> bool {
        self.name.eq_ignore_ascii_case(&other.name)
    }

    /// Of a controller, which Mods read and the settings of SPF have fields of their own for.
    pub fn is_pad(&self) -> bool {
        self.name.starts_with("PAD_") || self.hold.as_ref().is_some_and(|hold| hold.starts_with("PAD_"))
    }

    fn words(&self) -> impl Iterator<Item = &'static str> {
        [(self.ctrl, "Ctrl"), (self.alt, "Alt"), (self.shift, "Shift")].into_iter().filter(|held| held.0).map(|held| held.1)
    }

    /// `Ctrl + Num 1`.
    pub fn label(&self) -> String {
        let keys = self.hold.iter().chain([&self.name]).map(|name| shown(name));
        let words = self.words().map(str::to_owned).chain(keys).collect::<Vec<_>>().join(" + ");
        if self.is_pad() { t!("desktop.spf.keys.pad", button = words) } else { words }
    }
}

/// As it stands in the file and goes through the pipe.
impl fmt::Display for SpfKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for word in self.words() {
            write!(formatter, "{word}+")?;
        }
        if let Some(hold) = &self.hold {
            write!(formatter, "{hold}+")?;
        }
        formatter.write_str(&self.name)
    }
}

/// `none` without a key.
pub fn key_text(key: Option<&SpfKey>) -> String {
    key.map_or_else(|| "none".to_owned(), SpfKey::to_string)
}

/// How a key is shown, empty without one.
pub fn key_label(text: &str) -> String {
    SpfKey::parse(text).map(|key| key.label()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_spelling_of_a_key_is_the_same_key() {
        for (text, written, label) in [
            ("Insert", "Insert", "Insert"),
            ("Ctrl+Ins", "Ctrl+Insert", "Ctrl + Insert"),
            ("shift+alt+NumPadOne", "Alt+Shift+Num1", "Alt + Shift + Num 1"),
            ("Num 1", "Num1", "Num 1"),
            ("vk_6b", "VK_6B", "Num +"),
            ("VK_41", "A", "A"),
            ("VK_70", "F1", "F1"),
            ("F10", "F10", "F10"),
            (";", "Semicolon", ";"),
            ("ctrl", "Ctrl", "Ctrl"),
            ("PgUp", "PageUp", "Page Up"),
            ("Num Plus", "VK_6B", "Num +"),
            ("some new key", "some new key", "some new key"),
        ] {
            let key = SpfKey::parse(text).unwrap();
            assert_eq!((key.to_string().as_str(), key.label().as_str()), (written, label), "{text}");
            assert_eq!(SpfKey::parse(&key.to_string()), Some(key));
        }
        for (text, written) in [("pad_l1+Gamepad_DPad_Up", "PAD_LB+PAD_UP"), ("Ctrl+wheel up", "Ctrl+WheelUp"), ("XButton1", "Mouse4")] {
            let key = SpfKey::parse(text).unwrap();
            assert_eq!((key.to_string().as_str(), key.chord()), (written, None));
            assert!(!key.label().contains(['@', '_', '.']), "{}", key.label());
        }
        assert_eq!(SpfKey::parse("None"), None);
        assert_eq!(SpfKey::parse(" "), None);
        assert_eq!(SpfKey::with_modifier("LeftBracket", "Ctrl+Shift").unwrap().to_string(), "Ctrl+Shift+LeftBracket");
    }

    #[test]
    fn a_pressed_key_goes_into_the_file_and_back() {
        for name in NAMES.iter().filter(|name| !name.code.is_empty()) {
            let chord = Chord { key: name.code.into(), ..Default::default() };
            let key = SpfKey::from_chord(&chord).unwrap();
            assert_eq!((key.to_string().as_str(), key.chord()), (name.text, Some(chord)));
        }
        let chord = |code: &str| Chord { ctrl: true, key: code.into(), ..Default::default() };
        let written = |code: &str| SpfKey::from_chord(&chord(code)).map(|key| key.to_string());
        assert_eq!(written("KeyR").as_deref(), Some("Ctrl+R"));
        assert_eq!(written("F7").as_deref(), Some("Ctrl+F7"));
        assert_eq!(written("ControlRight").as_deref(), Some("Ctrl"));
        assert_eq!(written("MetaLeft"), None);
        assert_eq!(SpfKey::parse("Ctrl+R").unwrap().chord(), Some(chord("KeyR")));
    }
}
