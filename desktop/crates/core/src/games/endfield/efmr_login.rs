//! Who stands in the picture of the login: `efmr-login.ini` (`native/efmr/docs/login.md`). The movements a character has
//! are known only to the running game.

use super::{
    runtime_version::{PLAY, at_least},
    settings_file::{FileFault, MAX_BYTES, new_ini, on_off, only, read_ini, save, word},
};
use crate::{games::ini_file::Ini, prelude::*};

const FILE: &str = "efmr-login.ini";
const SECTION: &str = "login";
const SWITCH: &str = "enabled";
const CHARACTER: &str = "character";
const MOTION: &str = "motion";
/// What EFMR takes.
const NAME: usize = 128;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginSettings {
    /// EFMR ignores the file, and nothing can be changed.
    pub fault: Option<FileFault>,
    pub enabled: bool,
    /// The name in the game's files. Empty while nobody was chosen.
    pub character: String,
    /// Empty for one that suits.
    pub motion: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LoginChange {
    Enabled(bool),
    /// The first one that is chosen also turns it on.
    Character(String),
    /// Nothing for one that suits.
    Motion(Option<String>),
}

/// Whether EFMR reads a name, which can also be empty.
fn is_name(name: &str) -> bool {
    name.len() <= NAME && name.bytes().all(|byte| byte.is_ascii_graphic() && !matches!(byte, b'/' | b'\\' | b';' | b'"'))
}

fn read_file(root: &Path) -> std::result::Result<Option<(Ini, LoginSettings)>, FileFault> {
    read_ini(root, FILE, MAX_BYTES, true, |sections| {
        let mut settings = LoginSettings { enabled: true, ..Default::default() };
        let mut seen = Vec::new();
        for entry in only(sections, SECTION)? {
            let (wrong, name) = (entry.line + 1, entry.name.to_lowercase());
            match name.as_str() {
                SWITCH => settings.enabled = on_off(entry.value).ok_or(wrong)?,
                CHARACTER if is_name(entry.value) => settings.character = entry.value.to_owned(),
                MOTION if is_name(entry.value) => settings.motion = entry.value.to_owned(),
                _ => return Err(wrong),
            }
            if seen.contains(&name) {
                return Err(wrong);
            }
            seen.push(name);
        }
        Ok(settings)
    })
}

/// Nothing when the EFMR of `version` does not read the file.
pub fn read(root: &Path, version: Option<&str>) -> Option<LoginSettings> {
    at_least(version, PLAY).then(|| match read_file(root) {
        Ok(found) => found.map(|(_, settings)| settings).unwrap_or_default(),
        Err(fault) => LoginSettings { fault: Some(fault), ..Default::default() },
    })
}

pub fn write(root: &Path, change: &LoginChange) -> Result<()> {
    let (mut ini, before) = read_file(root)?.unwrap_or_else(|| {
        let mut ini = new_ini();
        for (name, value) in [(SWITCH, word(false)), (CHARACTER, ""), (MOTION, "")] {
            ini.set(SECTION, name, value);
        }
        (ini, LoginSettings::default())
    });
    match change {
        LoginChange::Enabled(on) => {
            ensure!(!*on || !before.character.is_empty(), t!("desktop.efmr.login.noCharacter"));
            ini.set(SECTION, SWITCH, word(*on));
        }
        LoginChange::Character(name) => {
            ensure!(!name.is_empty() && is_name(name), t!("backend.efmr.invalidValue"));
            ini.set(SECTION, CHARACTER, name);
            if before.character.is_empty() {
                ini.set(SECTION, SWITCH, word(true));
            }
        }
        LoginChange::Motion(name) => {
            let name = name.as_deref().unwrap_or_default();
            ensure!(is_name(name), t!("backend.efmr.invalidValue"));
            ini.set(SECTION, MOTION, name);
        }
    }
    save(root, FILE, &ini.text(), MAX_BYTES)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    const NEW: Option<&str> = Some("1.1.0.442");

    #[test]
    fn the_first_character_turns_it_on_and_the_rest_of_the_file_stays() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let text = || fs::read_to_string(root.join(FILE)).unwrap();
        assert_eq!(read(root, NEW), Some(LoginSettings::default()));
        assert!(read(root, Some("1.1.0.441")).is_none());
        assert!(write(root, &LoginChange::Enabled(true)).is_err() && !root.join(FILE).exists());
        write(root, &LoginChange::Character("chr_0000_example".into())).unwrap();
        assert_eq!(text(), "[login]\r\nenabled=on\r\ncharacter=chr_0000_example\r\nmotion=\r\n");
        fs::write(root.join(FILE), "; mine\n[Login]\nEnabled = off\n# who\ncharacter = chr_0000_example ; her\nmotion =  ; any\n").unwrap();
        write(root, &LoginChange::Motion(Some("A_idle_01".into()))).unwrap();
        write(root, &LoginChange::Character("chr_0001_example".into())).unwrap();
        assert_eq!(text(), "; mine\n[Login]\nEnabled = off\n# who\ncharacter = chr_0001_example ; her\nmotion =A_idle_01  ; any\n");
        assert!(write(root, &LoginChange::Motion(Some("two words".into()))).is_err());
        write(root, &LoginChange::Motion(None)).unwrap();
        write(root, &LoginChange::Enabled(true)).unwrap();
        let expected = LoginSettings { fault: None, enabled: true, character: "chr_0001_example".into(), motion: String::new() };
        assert_eq!(read(root, NEW), Some(expected));
    }

    #[test]
    fn a_broken_file_is_named_with_its_line_and_stays() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        for (text, line) in [
            ("[login]\nenabled=yes\n", 2),
            ("[login]\ncharacter=two words\n", 2),
            ("[login]\nenabled=on\nenabled=off\n", 3),
            ("[login]\nwho=a\n", 2),
            ("[other]\n", 1),
        ] {
            fs::write(root.join(FILE), text).unwrap();
            assert_eq!(read(root, NEW).unwrap().fault.and_then(|fault| fault.line), Some(line), "{text}");
            assert!(write(root, &LoginChange::Motion(None)).is_err());
            assert_eq!(fs::read_to_string(root.join(FILE)).unwrap(), text);
        }
    }
}
