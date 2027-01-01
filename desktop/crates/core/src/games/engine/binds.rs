//! Keys of the player's own for the animation and the keys of scripts, `mira-binds.ini`. A section stays as it was
//! written but for its key, and one the engine leaves out is only told.

use std::ops::RangeInclusive;

use super::settings::{TEXTS, writing};
use crate::{
    games::ini_file::{Dialect, Ini, Wins},
    prelude::*,
    support::js,
};

const FILE: &str = "mira-binds.ini";
const DIALECT: Dialect = Dialect { wins: Wins::Last, trailing_comments: false, max_bytes: 1 << 16, texts: TEXTS };
const PREFIX: &str = "bind";
const SPEED: RangeInclusive<f64> = 0.1..=4.;

/// What the key works on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BindTarget {
    /// A track by its name, or the first of the file.
    Track(Option<String>),
    /// A `[Key…]` section, also one without a key.
    Section(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BindAction {
    Toggle,
    Play,
    Pause,
    Stop,
    Speed(f64),
    /// As the section's own key.
    Press,
    Back,
}

impl BindAction {
    /// The word in the file, and of its text below `desktop.engine.binds.actions`.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Toggle => "toggle",
            Self::Play => "play",
            Self::Pause => "pause",
            Self::Stop => "stop",
            Self::Speed(_) => "speed",
            Self::Press => "press",
            Self::Back => "back",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Bind {
    /// The name of its section.
    pub id: String,
    /// In the words of 3DMigoto, empty without one.
    pub key: String,
    /// From the engine's folder.
    pub file: String,
    pub target: BindTarget,
    /// Nothing for one the engine leaves out.
    pub action: Option<BindAction>,
}

fn bind(id: &str, get: impl Fn(&str) -> Option<String>) -> Bind {
    let (track, section, word) = (get("track"), get("section"), get("action").map(|word| word.to_ascii_lowercase()));
    let speed = get("speed").and_then(|speed| speed.parse().ok()).filter(|speed| SPEED.contains(speed));
    let action = match (section.is_some(), word.as_deref()) {
        (true, None | Some("press")) => Some(BindAction::Press),
        (true, Some("back")) => Some(BindAction::Back),
        (true, _) => None,
        (false, Some("speed")) => speed.map(BindAction::Speed),
        (false, None) if speed.is_some() => speed.map(BindAction::Speed),
        (false, None | Some("toggle")) => Some(BindAction::Toggle),
        (false, Some("play")) => Some(BindAction::Play),
        (false, Some("pause")) => Some(BindAction::Pause),
        (false, Some("stop")) => Some(BindAction::Stop),
        (false, _) => None,
    };
    let target = match section {
        Some(section) => BindTarget::Section(section),
        None => BindTarget::Track(track),
    };
    let (key, file) = (get("key").unwrap_or_default(), get("file").unwrap_or_default());
    Bind { id: id.to_owned(), action: action.filter(|_| !file.is_empty()), key, file, target }
}

fn is_bind(section: &str) -> bool {
    section.get(..PREFIX.len()).is_some_and(|start| start.eq_ignore_ascii_case(PREFIX))
}

pub fn read(root: &Path) -> Result<Vec<Bind>> {
    let Some(ini) = Ini::read(&root.join(FILE), DIALECT)? else { return Ok(Vec::new()) };
    let sections = ini.sections().into_iter().filter(|(name, _)| is_bind(name));
    let binds = sections.map(|(name, entries)| {
        bind(name, |key| {
            let found = entries.iter().find(|entry| entry.key.eq_ignore_ascii_case(key)).map(|entry| entry.value.to_owned());
            found.filter(|value| !value.is_empty())
        })
    });
    Ok(binds.collect())
}

fn change(root: &Path, change: impl FnOnce(&mut Ini) -> Result<()>) -> Result<()> {
    let _writing = writing();
    let file = root.join(FILE);
    let mut ini = Ini::read(&file, DIALECT)?.unwrap_or_else(|| Ini::new(DIALECT));
    change(&mut ini)?;
    ini.write(&file)
}

/// Adds a key for a track or section. The engine takes several with the same key, which then all work.
pub(crate) fn add(root: &Path, key: &str, file: &str, target: &BindTarget, action: BindAction) -> Result<()> {
    let is_plain = |text: &str| !text.is_empty() && !text.contains(['\r', '\n']);
    let fits = match (target, action) {
        (BindTarget::Section(section), BindAction::Press | BindAction::Back) => is_plain(section),
        (BindTarget::Track(track), BindAction::Speed(speed)) => SPEED.contains(&speed) && track.as_deref().is_none_or(is_plain),
        (BindTarget::Track(track), BindAction::Toggle | BindAction::Play | BindAction::Pause | BindAction::Stop) => {
            track.as_deref().is_none_or(is_plain)
        }
        _ => false,
    };
    ensure!(fits && is_plain(key) && is_plain(file), t!("desktop.engine.file.invalidValue"));
    change(root, |ini| {
        let taken: Vec<String> = ini.sections().iter().map(|(name, _)| name.to_ascii_lowercase()).collect();
        let free = (1..).map(|number| format!("Bind{number}")).find(|name| !taken.contains(&name.to_ascii_lowercase()));
        let section = free.unwrap_or_default();
        ini.set(&section, "key", key);
        ini.set(&section, "file", file);
        match target {
            BindTarget::Track(Some(track)) => ini.set(&section, "track", track),
            BindTarget::Track(None) => {}
            BindTarget::Section(name) => ini.set(&section, "section", name),
        }
        ini.set(&section, "action", action.name());
        if let BindAction::Speed(speed) = action {
            ini.set(&section, "speed", &js::number(speed));
        }
        Ok(())
    })
}

pub(crate) fn set_key(root: &Path, id: &str, key: &str) -> Result<()> {
    change(root, |ini| {
        ensure!(ini.sections().iter().any(|(name, _)| name.eq_ignore_ascii_case(id)), t!("desktop.engine.binds.gone"));
        ini.set(id, "key", key);
        Ok(())
    })
}

pub(crate) fn remove(root: &Path, id: &str) -> Result<()> {
    change(root, |ini| {
        ini.remove_section(id);
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn binds_are_added_changed_and_taken_out_one_by_one() {
        let folder = tempfile::tempdir().unwrap();
        let text = || fs::read_to_string(folder.path().join(FILE)).unwrap();
        let own = "; mine\n[BindIdle]\nkey = ctrl f5\nfile = Mods\\Pack\\body.ini\ntrack = Idle\n\n[Bind1]\nkey = f6\nfile = Mods\\Pack\\coat.ini\nsection = KeyCoat\naction = back\n";
        fs::write(folder.path().join(FILE), own).unwrap();
        add(folder.path(), "ctrl VK_F7", r"Mods\Pack\body.ini", &BindTarget::Track(Some("Idle".into())), BindAction::Speed(0.5)).unwrap();
        let added = "\n[Bind2]\nkey=ctrl VK_F7\nfile=Mods\\Pack\\body.ini\ntrack=Idle\naction=speed\nspeed=0.5\n";
        assert_eq!(text(), format!("{own}{added}"));
        let binds = read(folder.path()).unwrap();
        let shown: Vec<_> = binds.iter().map(|bind| (bind.id.as_str(), bind.key.as_str(), bind.action)).collect();
        assert_eq!(shown, [
            ("BindIdle", "ctrl f5", Some(BindAction::Toggle)),
            ("Bind1", "f6", Some(BindAction::Back)),
            ("Bind2", "ctrl VK_F7", Some(BindAction::Speed(0.5))),
        ]);
        assert_eq!(binds[1].target, BindTarget::Section("KeyCoat".into()));
        set_key(folder.path(), "BindIdle", "VK_F8").unwrap();
        remove(folder.path(), "bind1").unwrap();
        assert_eq!(text(), format!("; mine\n[BindIdle]\nkey = VK_F8\nfile = Mods\\Pack\\body.ini\ntrack = Idle\n\n{}", &added[1..]));
        assert!(set_key(folder.path(), "Bind1", "VK_F8").is_err());
    }

    #[test]
    fn a_bind_the_engine_leaves_out_has_no_action() {
        let folder = tempfile::tempdir().unwrap();
        assert!(read(folder.path()).unwrap().is_empty());
        let text = "[BindA]\nkey=f5\n[BindB]\nkey=f5\nfile=x.ini\naction=speed\nspeed=9\n[BindC]\nkey=f5\nfile=x.ini\nsection=KeyA\naction=play\n";
        fs::write(folder.path().join(FILE), text).unwrap();
        assert!(read(folder.path()).unwrap().iter().all(|bind| bind.action.is_none()));
        let track = BindTarget::Track(None);
        for (target, action) in [(&track, BindAction::Press), (&track, BindAction::Speed(5.)), (&BindTarget::Section("KeyA".into()), BindAction::Stop)] {
            assert!(add(folder.path(), "VK_F5", "x.ini", target, action).is_err());
        }
    }
}
