//! Speakers with a voice language of their own: `efmr-voices.ini` (`native/efmr/docs/voices.md`). The game knows speakers
//! by names of its own, which the log tells once somebody has spoken. EFMR drops the whole file for one entry it cannot
//! read.

use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
};

use super::{
    runtime_version::{Version, at_least},
    settings_file::{Document, Extent, FileFault, lines_of, save, scan},
};
use crate::prelude::*;

const FILE: &str = "efmr-voices.ini";
const SECTION: &str = "[voices]";
const SWITCH: &str = "enabled";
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
        && !name.eq_ignore_ascii_case(SWITCH)
        && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceSettings {
    /// EFMR ignores the file, and nothing can be changed.
    pub fault: Option<FileFault>,
    /// EFMR listens who speaks.
    pub enabled: bool,
    /// In the order of the file.
    pub speakers: Vec<(String, VoiceLanguage)>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VoiceChange {
    Enabled(bool),
    /// Gives a speaker a language. Nothing makes it that of everybody again.
    Speaker(String, Option<VoiceLanguage>),
}

fn read_file(root: &Path) -> std::result::Result<(Option<Document>, VoiceSettings), FileFault> {
    let mut settings = VoiceSettings::default();
    let Some(mut lines) = lines_of(root, FILE, MAX_BYTES)? else { return Ok((None, settings)) };
    let fault = |line: usize| FileFault { file: FILE, line: Some(line) };
    // EFMR takes the section in any case.
    let is_section = |line: &String| line.trim_start_matches('\u{feff}').trim().eq_ignore_ascii_case(SECTION);
    let named = lines.iter().position(is_section).map(|index| (index, lines[index].clone()));
    if let Some((index, line)) = &named {
        lines[*index] = line.to_ascii_lowercase();
    }
    settings.enabled = true;
    let mut positions = Vec::new();
    for entry in scan(&lines, SECTION).map_err(fault)? {
        if entry.name.eq_ignore_ascii_case(SWITCH) {
            settings.enabled = match entry.value.to_ascii_lowercase().as_str() {
                "on" => true,
                "off" => false,
                _ => return Err(fault(entry.line + 1)),
            };
            positions.push((SWITCH.to_owned(), entry.line));
            continue;
        }
        let language = VoiceLanguage::parse(entry.value).filter(|_| is_speaker(entry.name));
        settings.speakers.push((entry.name.to_owned(), language.ok_or_else(|| fault(entry.line + 1))?));
        positions.push((entry.name.to_owned(), entry.line));
    }
    if let Some((index, line)) = named {
        lines[index] = line;
    }
    let document = Document::new(lines, positions).map_err(fault)?;
    Ok((Some(document), settings))
}

/// Nothing when the EFMR of `version` does not read the file.
pub fn read(root: &Path, version: Option<&str>) -> Option<VoiceSettings> {
    at_least(version, SINCE).then(|| match read_file(root) {
        Ok((_, settings)) => settings,
        Err(fault) => VoiceSettings { fault: Some(fault), ..Default::default() },
    })
}

pub fn write(root: &Path, change: &VoiceChange) -> Result<()> {
    let (document, before) = read_file(root)?;
    let mut document = match document {
        Some(document) => document,
        None => Document::new(vec![format!("{SECTION}\r"), format!("{SWITCH}=on\r"), String::new()], [(SWITCH.to_owned(), 1)])
            .unwrap_or_default(),
    };
    match change {
        VoiceChange::Enabled(on) => {
            document.set(SWITCH, if *on { "on" } else { "off" }, Extent::Line);
        }
        VoiceChange::Speaker(name, language) => {
            ensure!(is_speaker(name), t!("desktop.efmr.voices.badName"));
            match language {
                Some(language) => {
                    let others = before.speakers.iter().filter(|(known, _)| known != name).count();
                    ensure!(others < SPEAKERS, t!("desktop.efmr.voices.tooMany"));
                    document.set(name, language.name(), Extent::Line);
                }
                None => document.remove(name),
            }
        }
    }
    save(root, FILE, &document.text(), MAX_BYTES)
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
        for (text, line) in [("[voices]\na=klingon\n", 2), ("a=cn\n", 1), ("[voices]\na=cn\na=jp\n", 3), ("[voices]\nenabled=maybe", 2)] {
            fs::write(root.join(FILE), text).unwrap();
            assert_eq!(read(root, NEW).unwrap().fault.and_then(|fault| fault.line), Some(line), "{text}");
            assert!(write(root, &VoiceChange::Enabled(true)).is_err());
        }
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
