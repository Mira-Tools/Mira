//! Speakers with a voice language of their own: `efmr-voices.ini` (`native/efmr/docs/voices.md`). The game knows speakers
//! by names of its own, which the log tells once somebody has spoken. EFMR drops the whole file for one entry it cannot
//! read.

use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
};

use super::{
    runtime_version::{PLAY, Version, at_least},
    settings_file::{FileFault, Section, new_ini, on_off, read_ini, save, word},
};
use crate::{games::ini_file::Ini, prelude::*};

const FILE: &str = "efmr-voices.ini";
const SECTION: &str = "voices";
const SWITCH: &str = "enabled";
/// Shouts in a fight follow as well.
const SHORT: &str = "short_lines";
/// The first runtime that reads the file.
pub const SINCE: Version = [1, 1, 0, 413];
const MAX_BYTES: usize = 16384;
/// What EFMR takes.
const SPEAKERS: usize = 256;
const NAME: usize = 64;
const LOG: &str = "efmr.log";
/// The end of a long log that is looked through.
const LOG_BYTES: u64 = 8 << 20;
const HEARD: &str = "Voice speaker ";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VoiceLanguage {
    Chinese,
    Japanese,
    English,
    Korean,
}

impl VoiceLanguage {
    pub const ALL: [Self; 4] = [Self::Chinese, Self::Japanese, Self::English, Self::Korean];

    /// The word in the file, and of its text below `desktop.efmr.voices.languages`.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Chinese => "chinese",
            Self::Japanese => "japanese",
            Self::English => "english",
            Self::Korean => "korean",
        }
    }

    fn parse(word: &str) -> Option<Self> {
        Some(match word.to_ascii_lowercase().as_str() {
            "chinese" | "cn" | "zh" => Self::Chinese,
            "japanese" | "jp" | "ja" => Self::Japanese,
            "english" | "en" => Self::English,
            "korean" | "kr" | "ko" => Self::Korean,
            _ => return None,
        })
    }
}

/// Whether the game could have somebody of this name.
pub fn is_speaker(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= NAME
        && ![SWITCH, SHORT].iter().any(|word| name.eq_ignore_ascii_case(word))
        && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceSettings {
    /// EFMR ignores the file, and nothing can be changed.
    pub fault: Option<FileFault>,
    /// EFMR listens who speaks.
    pub enabled: bool,
    /// Shouts in a fight have the language of their speaker too. Nothing for an EFMR that leaves them alone.
    pub short_lines: Option<bool>,
    /// In the order of the file.
    pub speakers: Vec<(String, VoiceLanguage)>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VoiceChange {
    Enabled(bool),
    ShortLines(bool),
    /// Gives a speaker a language. Nothing makes it that of everybody again.
    Speaker(String, Option<VoiceLanguage>),
}

/// The file as it says.
struct Written {
    enabled: bool,
    short_lines: bool,
    speakers: Vec<(String, VoiceLanguage)>,
}

/// Reads the file as EFMR does. `extended` is one of [`PLAY`] or later. The error is the first line that is wrong.
fn parse(sections: Vec<Section<'_>>, extended: bool) -> std::result::Result<Written, usize> {
    let mut written = Written { enabled: true, short_lines: true, speakers: Vec::new() };
    for section in sections {
        if section.name != SECTION {
            return Err(section.line + 1);
        }
        let (mut has_switch, mut has_short) = (false, false);
        for entry in section.entries {
            let wrong = entry.line + 1;
            let switch = match entry.name {
                name if name.eq_ignore_ascii_case(SWITCH) => Some((&mut written.enabled, &mut has_switch)),
                name if extended && name.eq_ignore_ascii_case(SHORT) => Some((&mut written.short_lines, &mut has_short)),
                _ => None,
            };
            if let Some((value, seen)) = switch {
                *value = on_off(entry.value).filter(|_| !std::mem::replace(seen, true)).ok_or(wrong)?;
                continue;
            }
            // The game compares names of speakers as they are.
            let is_known = written.speakers.iter().any(|(known, _)| known == entry.name);
            let language = VoiceLanguage::parse(entry.value).filter(|_| is_speaker(entry.name) && !is_known);
            written.speakers.push((entry.name.to_owned(), language.ok_or(wrong)?));
        }
    }
    Ok(written)
}

fn read_file(root: &Path, extended: bool) -> std::result::Result<Option<(Ini, Written)>, FileFault> {
    let found = read_ini(root, FILE, MAX_BYTES, extended, |sections| parse(sections, extended))?;
    Ok(found.map(|(ini, written)| (ini.exact(), written)))
}

/// Nothing when the EFMR of `version` does not read the file.
pub fn read(root: &Path, version: Option<&str>) -> Option<VoiceSettings> {
    if !at_least(version, SINCE) {
        return None;
    }
    let extended = at_least(version, PLAY);
    let written = match read_file(root, extended) {
        Ok(found) => found.map(|(_, written)| written),
        Err(fault) => return Some(VoiceSettings { fault: Some(fault), ..Default::default() }),
    };
    // Without a file nobody is listened to.
    let written = written.unwrap_or(Written { enabled: false, short_lines: true, speakers: Vec::new() });
    Some(VoiceSettings {
        fault: None,
        enabled: written.enabled,
        short_lines: extended.then_some(written.short_lines),
        speakers: written.speakers,
    })
}

pub fn write(root: &Path, change: &VoiceChange, version: Option<&str>) -> Result<()> {
    let extended = at_least(version, PLAY);
    let (mut ini, before) = read_file(root, extended)?.unwrap_or_else(|| {
        let mut ini = new_ini().exact();
        ini.set(SECTION, SWITCH, word(true));
        (ini, Written { enabled: true, short_lines: true, speakers: Vec::new() })
    });
    ensure!(extended || !matches!(change, VoiceChange::ShortLines(_)), t!("backend.efmr.invalidValue"));
    // Words are read in any case and changed as they are written.
    let spelled = |ini: &Ini, word: &str| {
        let known = ini.section(SECTION).into_iter().find(|entry| entry.key.eq_ignore_ascii_case(word));
        known.map_or(word, |entry| entry.key).to_owned()
    };
    match change {
        VoiceChange::Enabled(on) => ini.set(SECTION, &spelled(&ini, SWITCH), word(*on)),
        VoiceChange::ShortLines(on) => ini.set(SECTION, &spelled(&ini, SHORT), word(*on)),
        VoiceChange::Speaker(name, language) => {
            ensure!(is_speaker(name), t!("desktop.efmr.voices.badName"));
            match language {
                Some(language) => {
                    let others = before.speakers.iter().filter(|(known, _)| known != name).count();
                    ensure!(others < SPEAKERS, t!("desktop.efmr.voices.tooMany"));
                    ini.set(SECTION, name, language.name());
                }
                None => ini.remove(SECTION, name),
            }
        }
    }
    save(root, FILE, &ini.text(), MAX_BYTES)
}

/// Who has spoken since the game was started last, the latest first.
pub fn heard(root: &Path) -> Vec<String> {
    let read = || {
        let mut file = File::open(root.join(LOG)).ok()?;
        let length = file.metadata().ok()?.len();
        file.seek(SeekFrom::Start(length.saturating_sub(LOG_BYTES))).ok()?;
        let mut bytes = Vec::new();
        file.take(LOG_BYTES).read_to_end(&mut bytes).ok()?;
        Some(bytes)
    };
    let text = String::from_utf8_lossy(&read().unwrap_or_default()).into_owned();
    let mut names: Vec<String> = Vec::new();
    for (place, _) in text.rmatch_indices(HEARD) {
        let name = text[place + HEARD.len()..].split_whitespace().next().unwrap_or_default();
        if is_speaker(name) && !names.iter().any(|known| known == name) {
            names.push(name.to_owned());
        }
    }
    names
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    const NEW: Option<&str> = Some("1.1.0.413");

    /// Writes as the manager does for an EFMR that leaves short lines alone.
    fn write(root: &Path, change: &VoiceChange) -> Result<()> {
        super::write(root, change, NEW)
    }

    fn speaker(name: &str, language: Option<VoiceLanguage>) -> VoiceChange {
        VoiceChange::Speaker(name.into(), language)
    }

    #[test]
    fn a_speaker_gets_a_language_and_the_rest_of_the_file_stays() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let text = || fs::read_to_string(root.join(FILE)).unwrap();
        assert_eq!(read(root, NEW), Some(VoiceSettings::default()));
        write(root, &speaker("chr_0003_endminf", Some(VoiceLanguage::Japanese))).unwrap();
        assert_eq!(text(), "[voices]\r\nenabled=on\r\nchr_0003_endminf=japanese\r\n");
        fs::write(root.join(FILE), "; mine\n[Voices]\nEnabled = on\nNpc_A = JP\n# b\nnpc_a = kr").unwrap();
        // Names of speakers keep their case.
        write(root, &speaker("npc_a", Some(VoiceLanguage::English))).unwrap();
        write(root, &speaker("Npc_A", None)).unwrap();
        assert_eq!(text(), "; mine\n[Voices]\nEnabled = on\n# b\nnpc_a = english");
        let settings = read(root, NEW).unwrap();
        assert_eq!((settings.enabled, settings.speakers), (true, vec![("npc_a".into(), VoiceLanguage::English)]));
        write(root, &VoiceChange::Enabled(false)).unwrap();
        assert!(text().contains("Enabled = off") && !read(root, NEW).unwrap().enabled);
        assert!(read(root, Some("1.1.0.412")).is_none());
    }

    #[test]
    fn the_switch_alone_has_efmr_listen() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let text = || fs::read_to_string(root.join(FILE)).unwrap();
        write(root, &VoiceChange::Enabled(true)).unwrap();
        assert_eq!(text(), "[voices]\r\nenabled=on\r\n");
        write(root, &speaker("a", Some(VoiceLanguage::Korean))).unwrap();
        write(root, &speaker("a", None)).unwrap();
        assert_eq!(text(), "[voices]\r\nenabled=on\r\n");
        for name in ["", "two words", "enabled", "阿", &"x".repeat(65)] {
            assert!(write(root, &speaker(name, Some(VoiceLanguage::Korean))).is_err(), "{name}");
        }
    }

    #[test]
    fn a_broken_file_is_named_with_its_line() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        for (text, line) in [
            ("[voices]\na=klingon\n", 2),
            ("a=cn\n", 1),
            ("[voices]\na=cn\na=jp\n", 3),
            ("[voices]\nenabled=maybe", 2),
            // What this EFMR does not know yet is wrong for it.
            ("[voices]\nshort_lines=on\n", 2),
        ] {
            fs::write(root.join(FILE), text).unwrap();
            assert_eq!(read(root, NEW).unwrap().fault.and_then(|fault| fault.line), Some(line), "{text}");
            assert!(write(root, &VoiceChange::Enabled(true)).is_err());
        }
    }

    const PLAYS: Option<&str> = Some("1.1.0.442");

    #[test]
    fn short_lines_follow_unless_the_file_says_otherwise() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let change = |on| super::write(root, &VoiceChange::ShortLines(on), PLAYS).unwrap();
        assert_eq!((read(root, NEW).unwrap().short_lines, read(root, PLAYS).unwrap().short_lines), (None, Some(true)));
        assert!(write(root, &VoiceChange::ShortLines(false)).is_err() && !root.join(FILE).exists());
        change(false);
        assert_eq!(fs::read_to_string(root.join(FILE)).unwrap(), "[voices]\r\nenabled=on\r\nshort_lines=off\r\n");
        fs::write(root.join(FILE), "[Voices]\nShort_Lines = off ; mine\nnpc = jp\n").unwrap();
        change(true);
        assert_eq!(fs::read_to_string(root.join(FILE)).unwrap(), "[Voices]\nShort_Lines = on ; mine\nnpc = jp\n");
        fs::write(root.join(FILE), "[voices]\nshort_lines=yes\n").unwrap();
        assert_eq!(read(root, PLAYS).unwrap().fault.and_then(|fault| fault.line), Some(2));
    }

    #[test]
    fn who_spoke_is_in_the_log() {
        let folder = tempfile::tempdir().unwrap();
        assert!(heard(folder.path()).is_empty());
        let log = "EFMR ready\n[12:00] Voice speaker chr_0003_endminf\nVoice speaker npc_a\nVoice speaker chr_0003_endminf\nVoices active language=chinese\n";
        fs::write(folder.path().join(LOG), log).unwrap();
        assert_eq!(heard(folder.path()), ["chr_0003_endminf", "npc_a"]);
    }
}
