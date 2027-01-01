//! Keys of the player's own for the animation and the keys of scripts, `mira-binds.ini`. A section stays as it was
//! written but for its key, and one the engine leaves out is only told.

use std::ops::RangeInclusive;

use super::settings::{TEXTS, writing};
use crate::{
    games::ini_file::{Dialect, Ini, Wins},
    prelude::*,
    support::js,
};

pub(crate) const FILE: &str = "mira-binds.ini";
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

/// Whether the script of a bind is there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BindScript {
    #[default]
    Ready,
    /// Its Mod is switched off. The bind keeps the path it has otherwise.
    Disabled,
    Missing,
}

/// What a folder is called while it is on. The engine passes over all that begin with the word.
fn enabled_name(folder: &str) -> &str {
    const OFF: &str = "DISABLED";
    let rest = folder.get(..OFF.len()).filter(|start| start.eq_ignore_ascii_case(OFF)).map(|_| &folder[OFF.len()..]);
    rest.map(|rest| rest.trim_start_matches(['_', '-', ' '])).filter(|rest| !rest.is_empty()).unwrap_or(folder)
}

pub(crate) fn script_of(root: &Path, file: &str) -> BindScript {
    let name_of = |path: &Path| path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let (mut path, mut is_off) = (root.to_path_buf(), false);
    for level in file.split(['\\', '/']).filter(|level| !level.is_empty()) {
        let direct = path.join(level);
        let found = if direct.exists() {
            Some(direct)
        } else {
            let beside = std::fs::read_dir(&path).into_iter().flatten().flatten().map(|entry| entry.path());
            let is_it = |other: &PathBuf| enabled_name(&name_of(other)).to_lowercase() == level.to_lowercase();
            beside.into_iter().find(is_it)
        };
        let Some(found) = found else { return BindScript::Missing };
        let name = name_of(&found);
        is_off |= enabled_name(&name) != name;
        path = found;
    }
    match path.is_file() {
        true if is_off => BindScript::Disabled,
        true => BindScript::Ready,
        false => BindScript::Missing,
    }
}

/// `mira-binds.ini` after folders of the library moved. `moved` gives the new place of a path below it, and a folder
/// that is switched off goes by the name it has otherwise. What is no text of ours stays as it is.
pub(crate) fn follow(content: &[u8], moved: impl Fn(&[String]) -> Option<Vec<String>>) -> Vec<u8> {
    let Ok(text) = std::str::from_utf8(content) else { return content.to_vec() };
    let mut ini = Ini::from_text(text, DIALECT);
    let files: Vec<(String, String)> = ini
        .sections()
        .into_iter()
        .filter(|(name, _)| is_bind(name))
        .filter_map(|(name, _)| Some((name.to_owned(), ini.get(name, "file")?.to_owned())))
        .collect();
    for (section, file) in files {
        let mut levels = file.split(['\\', '/']).filter(|level| !level.is_empty());
        let Some(library) = levels.next().filter(|level| level.eq_ignore_ascii_case("mods")) else { continue };
        let below: Vec<String> = levels.map(|level| enabled_name(level).to_owned()).collect();
        if let Some(new) = moved(&below) {
            let new: Vec<&str> = std::iter::once(library).chain(new.iter().map(|level| enabled_name(level))).collect();
            ini.set(&section, "file", &new.join("\\"));
        }
    }
    ini.text().into_bytes()
}

/// One folder of a library moved, a Mod or more.
pub(crate) fn follow_folder(mods_path: &Path, from: &[String], to: &[String]) -> Result<()> {
    let _writing = writing();
    let Some(root) = mods_path.parent() else { return Ok(()) };
    let file = root.join(FILE);
    let Ok(content) = std::fs::read(&file) else { return Ok(()) };
    let bare = |levels: &[String]| levels.iter().map(|level| enabled_name(level).to_lowercase()).collect::<Vec<_>>();
    let old = bare(from);
    let next = follow(&content, |levels| {
        let rest = levels.get(old.len()..).filter(|_| bare(&levels[..old.len()]) == old)?;
        Some(to.iter().chain(rest).cloned().collect())
    });
    if next == content { Ok(()) } else { crate::install::mi_forks::write_atomic(&file, Some(&next)) }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::games::test_files::write;

    #[test]
    fn a_bind_follows_its_mod_and_keeps_its_path_while_that_is_off() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let text = "; mine\r\n[BindA]\r\nkey = f5 \r\nfile = mods/甲/Coat/parts\\body.ini\r\n\r\n[BindB]\r\nkey = f6\r\n\
                    file = Mods\\甲\\Hat\\mod.ini\r\n[Other]\r\nfile = Mods\\甲\\Coat\\x.ini\r\n";
        write(root, FILE, text);
        let levels = |path: &str| path.split('/').map(str::to_owned).collect::<Vec<_>>();
        let now = || fs::read_to_string(root.join(FILE)).unwrap();
        // The Mod was moved while it was off, and comes back under its own name.
        follow_folder(&root.join("Mods"), &levels("甲/DISABLED_Coat"), &levels("乙/DISABLED_Coat")).unwrap();
        assert_eq!(now(), text.replacen("mods/甲/Coat/parts\\body.ini", "mods\\乙\\Coat\\parts\\body.ini", 1));
        follow_folder(&root.join("Mods"), &levels("丙"), &levels("丁")).unwrap();
        let item = follow(now().as_bytes(), |levels| (levels[0] == "乙").then(|| [vec!["角色".into()], levels.to_vec()].concat()));
        assert!(String::from_utf8(item).unwrap().contains("file = mods\\角色\\乙\\Coat\\parts\\body.ini\r\n"));

        write(root, "Mods/甲/DISABLED_Hat/mod.ini", "");
        write(root, "Mods/DISABLED 丙/Ring/mod.ini", "");
        write(root, "Mods/乙/Coat/parts/body.ini", "");
        let script = |file: &str| script_of(root, file);
        assert_eq!(script(r"mods\乙\coat\parts\body.ini"), BindScript::Ready);
        assert_eq!(script(r"Mods\甲\Hat\mod.ini"), BindScript::Disabled);
        assert_eq!(script(r"Mods\丙\Ring\mod.ini"), BindScript::Disabled);
        assert_eq!(script(r"Mods\甲\DISABLED_Hat\mod.ini"), BindScript::Disabled);
        for gone in [r"Mods\甲\Coat\mod.ini", r"Mods\甲\Hat\other.ini", ""] {
            assert_eq!(script(gone), BindScript::Missing, "{gone}");
        }
    }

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
