//! What players chose in the game, `state.ini`: the values and keys of each Mod under its id. SPF writes it from
//! memory while the game runs, so the manager changes it only without the game and asks SPF otherwise.

use std::{
    collections::BTreeMap,
    fs,
    sync::{Arc, Mutex, PoisonError},
    time::SystemTime,
};

use super::{
    dialect,
    key::{SpfKey, key_text},
    settings::writing,
};
use crate::{
    games::ini_file::{self as ini, Dialect, Ini, Wins},
    prelude::*,
    support::js,
};

const FILE: &str = "state.ini";
/// The states of many Mods are in one file.
const DIALECT: Dialect = Dialect { max_bytes: 4 << 20, ..dialect(Wins::First) };
/// Before the id of a Mod.
const SECTION: &str = "State.";
const KEY: &str = "key.";
const STAMPS: &str = "stamps.";
const INTERACT: &str = "interact_enabled";
/// Whether the keys of a Mod answer.
const KEYS_ENABLED: &str = "keys_enabled";

/// What was saved of one Mod.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SavedMod {
    /// In lower case, as SPF compares it.
    pub id: String,
    /// Variables and their values, in the order of the file.
    pub values: Vec<(String, f64)>,
    /// Keys the player changed, by their binding. Nothing for one that was taken away.
    pub keys: BTreeMap<String, Option<SpfKey>>,
    /// The Mod reacts to the mouse.
    pub interact: Option<bool>,
    /// Its keys answer. Nothing where that was never changed.
    pub answers_keys: Option<bool>,
    /// Traces the player left on it.
    pub stamps: bool,
}

impl SavedMod {
    /// The key in effect for a binding.
    pub fn key(&self, binding: &str, author: Option<&SpfKey>) -> Option<SpfKey> {
        // SPF keeps the case of a binding but takes it from the manifest.
        match self.keys.iter().find(|(own, _)| own.eq_ignore_ascii_case(binding)) {
            Some((_, key)) => key.clone(),
            None => author.cloned(),
        }
    }
}

/// Everything that is saved, by the ids of the Mods.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SavedState {
    pub mods: BTreeMap<String, SavedMod>,
    /// Why the file cannot be read.
    pub error: Option<String>,
}

impl SavedState {
    pub fn get(&self, id: &str) -> Option<&SavedMod> {
        self.mods.get(&id.to_ascii_lowercase())
    }

    /// The player chose something in the Mod, changed keys apart.
    pub fn has_choices(&self, id: &str) -> bool {
        self.get(id).is_some_and(|saved| !saved.values.is_empty() || saved.interact.is_some() || saved.stamps)
    }
}

fn parse(ini: &Ini) -> SavedState {
    let mut state = SavedState::default();
    for (name, entries) in ini.sections() {
        let Some(id) = name.get(..SECTION.len()).filter(|start| start.eq_ignore_ascii_case(SECTION)) else { continue };
        let id = name[id.len()..].trim().to_ascii_lowercase();
        if id.is_empty() {
            continue;
        }
        let mut saved = SavedMod { id: id.clone(), ..Default::default() };
        for entry in entries {
            let lower = entry.key.to_ascii_lowercase();
            if lower == INTERACT {
                saved.interact = Some(ini::switch(entry.value).unwrap_or(true));
            } else if lower == KEYS_ENABLED {
                saved.answers_keys = Some(ini::switch(entry.value).unwrap_or(true));
            } else if lower.starts_with(KEY) {
                saved.keys.insert(entry.key[KEY.len()..].trim().to_owned(), SpfKey::parse(entry.value));
            } else if lower.starts_with(STAMPS) {
                saved.stamps |= !entry.value.is_empty();
            } else if let Ok(value) = entry.value.parse() {
                saved.values.push((lower, value));
            }
        }
        state.mods.insert(id, saved);
    }
    state
}

type Known = (PathBuf, Option<SystemTime>, u64, Arc<SavedState>);

/// The file again only after it changed: every Mod of a list asks for it.
pub fn read(root: &Path) -> Arc<SavedState> {
    static KNOWN: Mutex<Option<Known>> = Mutex::new(None);
    let file = root.join(FILE);
    let (time, size) = fs::metadata(&file).map(|data| (data.modified().ok(), data.len())).unwrap_or_default();
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((path, own_time, own_size, state)) = &*known
        && (path, own_time, own_size) == (&file, &time, &size)
    {
        return state.clone();
    }
    let state = Arc::new(match Ini::read(&file, DIALECT) {
        Ok(ini) => ini.as_ref().map(parse).unwrap_or_default(),
        Err(error) => SavedState { error: Some(error.to_string()), ..Default::default() },
    });
    *known = Some((file, time, size, state.clone()));
    state
}

fn change(root: &Path, change: impl FnOnce(&mut Ini)) -> Result<()> {
    let _writing = writing();
    let file = root.join(FILE);
    let mut ini = Ini::read(&file, DIALECT)?.unwrap_or_else(|| Ini::from_text("[Meta]\r\nformat=2\r\n", DIALECT));
    change(&mut ini);
    ini.write(&file)
}

/// Changes a key of a Mod. `None` goes back to the author's own. Only without the game.
pub(super) fn set_key(root: &Path, id: &str, binding: &str, key: Option<Option<&SpfKey>>) -> Result<()> {
    ensure!(!id.is_empty() && !id.contains([']', '\n', '\r']) && !binding.contains(['=', '\n', '\r']), t!("desktop.spf.file.invalidValue"));
    let (section, name) = (section_of(id), format!("{KEY}{binding}"));
    change(root, |ini| match key {
        Some(key) => ini.set(&section, &name, &key_text(key)),
        None => ini.remove(&section, &name),
    })
}

/// Whether the keys of a Mod answer. Only without the game.
pub(super) fn set_answers(root: &Path, id: &str, on: bool) -> Result<()> {
    ensure!(!id.is_empty() && !id.contains([']', '\n', '\r']), t!("desktop.spf.file.invalidValue"));
    let section = section_of(id);
    // What it is without an entry.
    change(root, |ini| if on { ini.remove(&section, KEYS_ENABLED) } else { ini.set(&section, KEYS_ENABLED, "false") })
}

/// SPF writes ids in lower case and reads them in any.
fn section_of(id: &str) -> String {
    format!("{SECTION}{}", id.to_ascii_lowercase())
}

/// Forgets the values of these Mods, as `reset` does, but not their keys. `None` stands for all of them. The answer is how
/// many had some. Only without the game.
pub(super) fn forget(root: &Path, ids: Option<&[String]>) -> Result<usize> {
    let state = read(root);
    if let Some(error) = &state.error {
        bail!(error.clone());
    }
    let ids: Vec<String> = match ids {
        Some(ids) => ids.iter().map(|id| id.to_ascii_lowercase()).filter(|id| state.has_choices(id)).collect(),
        None => state.mods.keys().filter(|id| state.has_choices(id)).cloned().collect(),
    };
    if ids.is_empty() {
        return Ok(0);
    }
    change(root, |ini| {
        for id in &ids {
            let section = section_of(id);
            let keys: Vec<String> = ini.section(&section).iter().map(|entry| entry.key.to_owned()).collect();
            let is_kept = |key: &str| {
                let key = key.to_ascii_lowercase();
                key.starts_with(KEY) || key == KEYS_ENABLED
            };
            if keys.iter().any(|key| is_kept(key)) {
                keys.iter().filter(|key| !is_kept(key)).for_each(|key| ini.remove(&section, key));
            } else {
                while ini.remove_section(&section) {}
            }
        }
    })?;
    Ok(ids.len())
}

/// Gives Mods these values in place of those they have, and leaves everything else of them alone. Only without the game.
pub(super) fn set_values(root: &Path, mods: &BTreeMap<String, BTreeMap<String, f64>>) -> Result<()> {
    let state = read(root);
    // They may come from a preset somebody else made.
    let is_plain = |text: &str| !text.is_empty() && !text.contains(['=', ']', '\n', '\r']);
    let is_value = |name: &String| is_plain(name) && (name.starts_with('$') || name.starts_with("speed."));
    change(root, |ini| {
        for (id, values) in mods.iter().filter(|(id, _)| is_plain(id)) {
            let section = section_of(id);
            let values: BTreeMap<_, _> = values.iter().filter(|(name, _)| is_value(name)).collect();
            let before = state.get(id).map(|saved| saved.values.as_slice()).unwrap_or_default();
            for (name, _) in before.iter().filter(|(name, _)| !values.contains_key(name)) {
                ini.remove(&section, name);
            }
            for (name, value) in values {
                ini.set(&section, name, &js::number(*value));
            }
        }
    })
}

/// Whether the panel is light. SPF keeps that with the panel's place.
pub fn light_panel(root: &Path) -> bool {
    let ini = Ini::read(&root.join(FILE), DIALECT).ok().flatten();
    ini.as_ref().and_then(|ini| ini::switch(ini.get("Panel", "light_theme")?)).unwrap_or_default()
}

/// Only without the game.
pub(super) fn set_light_panel(root: &Path, light: bool) -> Result<()> {
    change(root, |ini| ini.set("Panel", "light_theme", if light { "true" } else { "false" }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATE: &str = "; SPF\n[Meta]\nformat=2\n\n[Panel]\npos=1,2\nlight_theme=true\n\n[State.alf_toggle]\n\
        interact_enabled=false\n$group_sleeves=1\n$glow=0.5\nkey.group:Sleeves=Ctrl+Num 1\nkey.KeyGlow=\nstamps.wet=1,2,3,4\n\
        \n[State.hat]\n$x=2\n";

    fn folder(text: &str) -> tempfile::TempDir {
        let folder = tempfile::tempdir().unwrap();
        fs::write(folder.path().join(FILE), text).unwrap();
        folder
    }

    #[test]
    fn values_and_changed_keys_are_read_by_the_id_of_a_mod() {
        let folder = folder(STATE);
        let state = read(folder.path());
        let saved = state.get("Alf_Toggle").unwrap();
        assert_eq!(saved.values, [("$group_sleeves".to_owned(), 1.), ("$glow".to_owned(), 0.5)]);
        assert_eq!((saved.interact, saved.answers_keys, saved.stamps), (Some(false), None, true));
        let author = SpfKey::parse("F7");
        assert_eq!(saved.key("group:sleeves", author.as_ref()).unwrap().to_string(), "Ctrl+Num1");
        assert_eq!(saved.key("KeyGlow", author.as_ref()), None);
        assert_eq!(saved.key("KeyOther", author.as_ref()), author);
        assert!(light_panel(folder.path()));
        // Other tests read files of their own in between.
        assert!((0..100).any(|_| Arc::ptr_eq(&read(folder.path()), &read(folder.path()))));
        assert_eq!(*read(&folder.path().join("none")), SavedState::default());
    }

    #[test]
    fn a_change_leaves_the_rest_of_the_file_alone() {
        let folder = folder(STATE);
        let root = folder.path();
        set_key(root, "Alf_Toggle", "KeyGlow", Some(SpfKey::parse("F8").as_ref())).unwrap();
        set_key(root, "Alf_Toggle", "group:sleeves", None).unwrap();
        set_key(root, "New", "KeyX", Some(None)).unwrap();
        set_answers(root, "hat", false).unwrap();
        set_light_panel(root, false).unwrap();
        let expected = STATE
            .replace("key.group:Sleeves=Ctrl+Num 1\n", "")
            .replace("key.KeyGlow=\n", "key.KeyGlow=F8\n")
            .replace("$x=2\n", "$x=2\nkeys_enabled=false\n\n[State.new]\nkey.KeyX=none\n")
            .replace("light_theme=true", "light_theme=false");
        assert_eq!(fs::read_to_string(root.join(FILE)).unwrap(), expected);
        assert_eq!(read(root).get("hat").unwrap().answers_keys, Some(false));
        set_answers(root, "hat", true).unwrap();
        assert_eq!(read(root).get("HAT").unwrap().answers_keys, None);
        assert!(set_key(root, "a]b", "KeyX", None).is_err());
    }

    #[test]
    fn forgetting_a_mod_keeps_its_keys() {
        let folder = folder(STATE);
        assert_eq!(forget(folder.path(), Some(&["ALF_toggle".into(), "none".into()])).unwrap(), 1);
        let text = fs::read_to_string(folder.path().join(FILE)).unwrap();
        let start = "; SPF\n[Meta]\nformat=2\n\n[Panel]\npos=1,2\nlight_theme=true\n\n[State.alf_toggle]\nkey.group:Sleeves=Ctrl+Num 1\nkey.KeyGlow=\n\n";
        assert_eq!(text, format!("{start}[State.hat]\n$x=2\n"));
        assert_eq!(forget(folder.path(), None).unwrap(), 1);
        assert_eq!(fs::read_to_string(folder.path().join(FILE)).unwrap(), format!("{}\n", start.trim_end()));
        assert_eq!(forget(folder.path(), None).unwrap(), 0);
    }
}
