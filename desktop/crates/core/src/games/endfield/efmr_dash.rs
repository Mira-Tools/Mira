//! Who keeps dashing while the key is held: `efmr-dash.ini` (`native/efmr/docs/dash.md`). The game's stamina is used up
//! as ever. Those EFMR was tried with are in, unless the file says otherwise, and others when it says so. Who else can do
//! it is known only while the game runs.

use super::{
    efmr_live::DashSupport,
    efmr_voices::is_speaker,
    runtime_version::{PLAY, at_least},
    settings_file::{FileFault, new_ini, on_off, only, read_ini, save, word},
};
use crate::{games::ini_file::Ini, prelude::*};

const FILE: &str = "efmr-dash.ini";
const SECTION: &str = "dash";
const SWITCH: &str = "enabled";
const MAX_BYTES: usize = 16384;
/// What EFMR takes.
const MOST: usize = 256;
/// What EFMR says about those it was made with, to show them before a game has told.
pub const KNOWN: [(&str, DashSupport); 3] =
    [("chr_0013_aglina", DashSupport::Verified), ("chr_0035_liino", DashSupport::Untested), ("chr_0036_jsspsi", DashSupport::No)];

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DashSettings {
    /// EFMR ignores the file, and nothing can be changed.
    pub fault: Option<FileFault>,
    pub enabled: bool,
    /// What the file says about somebody.
    pub characters: Vec<(String, bool)>,
}

impl DashSettings {
    /// What the file says about somebody.
    pub fn says(&self, character: &str) -> Option<bool> {
        self.characters.iter().find(|(name, _)| name.eq_ignore_ascii_case(character)).map(|(_, on)| *on)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DashChange {
    Enabled(bool),
    Character(String, bool),
}

fn read_file(root: &Path) -> std::result::Result<Option<(Ini, DashSettings)>, FileFault> {
    read_ini(root, FILE, MAX_BYTES, false, |sections| {
        let mut settings = DashSettings::default();
        let mut has_switch = false;
        for entry in only(sections, SECTION)? {
            let wrong = entry.line + 1;
            let on = on_off(entry.value).ok_or(wrong)?;
            if entry.name.eq_ignore_ascii_case(SWITCH) {
                if std::mem::replace(&mut has_switch, true) {
                    return Err(wrong);
                }
                settings.enabled = on;
                continue;
            }
            let is_known = settings.characters.iter().any(|(name, _)| name.eq_ignore_ascii_case(entry.name));
            if is_known || !is_speaker(entry.name) || settings.characters.len() == MOST {
                return Err(wrong);
            }
            settings.characters.push((entry.name.to_owned(), on));
        }
        Ok(settings)
    })
}

/// Nothing when the EFMR of `version` does not read the file.
pub fn read(root: &Path, version: Option<&str>) -> Option<DashSettings> {
    at_least(version, PLAY).then(|| match read_file(root) {
        Ok(found) => found.map(|(_, settings)| settings).unwrap_or_default(),
        Err(fault) => DashSettings { fault: Some(fault), ..Default::default() },
    })
}

pub fn write(root: &Path, change: &DashChange) -> Result<()> {
    let (mut ini, before) = read_file(root)?.unwrap_or_else(|| {
        let mut ini = new_ini();
        ini.set(SECTION, SWITCH, word(false));
        (ini, DashSettings::default())
    });
    match change {
        DashChange::Enabled(on) => ini.set(SECTION, SWITCH, word(*on)),
        DashChange::Character(name, on) => {
            let fits = is_speaker(name) && (before.says(name).is_some() || before.characters.len() < MOST);
            ensure!(fits, t!("backend.efmr.invalidValue"));
            ini.set(SECTION, name, word(*on));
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
    fn somebody_is_taken_in_and_left_out() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let text = || fs::read_to_string(root.join(FILE)).unwrap();
        let change = |name: &str, on| write(root, &DashChange::Character(name.into(), on)).unwrap();
        assert_eq!(read(root, NEW), Some(DashSettings::default()));
        assert!(read(root, Some("1.1.0.441")).is_none());
        write(root, &DashChange::Enabled(true)).unwrap();
        change("chr_a", false);
        change("chr_b", false);
        fs::write(root.join(FILE), text() + "; mine\r\n").unwrap();
        change("chr_a", true);
        change("chr_c", true);
        assert_eq!(text(), "[dash]\r\nenabled=on\r\nchr_a=on\r\nchr_b=off\r\nchr_c=on\r\n; mine\r\n");
        let settings = read(root, NEW).unwrap();
        assert!(settings.enabled);
        assert_eq!(["chr_a", "CHR_B", "chr_z"].map(|name| settings.says(name)), [Some(true), Some(false), None]);
        assert!(write(root, &DashChange::Character("two words".into(), false)).is_err());
        fs::write(root.join(FILE), "[dash]\nchr_a=on\n").unwrap();
        assert!(!read(root, NEW).unwrap().enabled);
        for (text, line) in [("[dash]\nchr_a=on ; her\n", 2), ("[dash]\nchr_a=on\nchr_a=off\n", 3), ("enabled=on\n", 1)] {
            fs::write(root.join(FILE), text).unwrap();
            assert_eq!(read(root, NEW).unwrap().fault.and_then(|fault| fault.line), Some(line), "{text}");
        }
    }
}
