//! Global keys for presets, the next version of a part and the next one of a rotation.
//!
//! Each game has its own, in the field `hotkeys` of its entry in the configuration, by what they
//! do. They are taken from Windows only while that game is the current one. Presets and the pause
//! work for every game, the rest for Arknights alone.

use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard, PoisonError},
};

use super::{
    GAME,
    history::{self, Reason},
    layout, preset_exchange, rotation,
    service::{self, NextVersion, ReloadResult},
};
use crate::{
    games::settings,
    mods::metadata,
    overlay::{
        global_hotkeys::{self, Accelerator, Registration},
        quick_actions::{self, QuickOutcome},
        window,
    },
    prelude::*,
    presets::service::{self as presets, Preset, PresetRequest},
    task::Solo,
    view,
};

const FIELD: &str = "hotkeys";
/// The key of the preference with the part that was last opened.
const LAST_PART: &str = "qaqr.arknights.lastPart";

/// What a key does.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    /// The next version of the part that was last opened or used.
    NextVersion,
    /// The next entry of every rotation that is on.
    NextTurn,
    /// Pauses every Mod, or brings them back.
    Pause,
    /// By the preset's id.
    Preset(String),
}

impl Action {
    /// The name it is saved under.
    pub fn id(&self) -> String {
        match self {
            Self::NextVersion => "nextVersion".into(),
            Self::NextTurn => "nextTurn".into(),
            Self::Pause => "pause".into(),
            Self::Preset(id) => format!("preset:{id}"),
        }
    }

    fn parse(id: &str) -> Option<Self> {
        Some(match id {
            "nextVersion" => Self::NextVersion,
            "nextTurn" => Self::NextTurn,
            "pause" => Self::Pause,
            id => Self::Preset(id.strip_prefix("preset:")?.to_owned()),
        })
    }

    fn title(&self, presets: &[Preset]) -> Option<String> {
        Some(match self {
            Self::NextVersion => t!("desktop.ark.hotkeys.nextVersion"),
            Self::NextTurn => t!("desktop.ark.hotkeys.nextTurn"),
            Self::Pause => t!("desktop.ark.hotkeys.pause"),
            Self::Preset(id) => view::presets::name(presets.iter().find(|preset| preset.id == *id)?),
        })
    }
}

/// Something a key can be given to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HotkeyRow {
    pub action: Action,
    pub title: String,
    /// The operator a set is of.
    pub operator: Option<String>,
    /// Empty without one.
    pub keys: String,
    /// Why the key does nothing now.
    pub problem: Option<String>,
}

/// Everything of the current game that can have a key.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HotkeyRows {
    pub general: Vec<HotkeyRow>,
    pub presets: Vec<HotkeyRow>,
    /// Presets of a single operator.
    pub sets: Vec<HotkeyRow>,
}

/// What a key did, for whatever window is there to say it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Said {
    pub text: String,
    pub ok: bool,
}

/// A key was given to something, or taken away.
pub static HOTKEYS_CHANGED: Topic<()> = Topic::new();
pub static HOTKEY_SAID: Topic<Said> = Topic::new();

type Held = HashMap<Action, std::result::Result<Registration, String>>;

/// The keys taken from Windows, or why one could not be. Nothing until [`start`].
static HELD: Mutex<Option<Held>> = Mutex::new(None);

fn held() -> MutexGuard<'static, Option<Held>> {
    HELD.lock().unwrap_or_else(PoisonError::into_inner)
}

fn saved(game_id: &str) -> Vec<(Action, String)> {
    let fields = settings::game(game_id).map(|game| game.value(FIELD).clone()).unwrap_or_default();
    let keys = fields.as_object().into_iter().flatten();
    keys.filter_map(|(id, keys)| Some((Action::parse(id)?, keys.as_str()?.to_owned()))).collect()
}

fn register(action: &Action, keys: &str) -> Result<Registration> {
    let action = action.clone();
    global_hotkeys::register(keys.parse()?, move || pressed(action.clone()))
}

/// Takes the keys of the current game. Not called while a script drives the program.
pub fn start() {
    held().get_or_insert_default();
    refresh();
}

/// Follows a change of the game.
pub fn refresh() {
    let wanted = saved(&settings::active_game_id());
    let mut held = held();
    let Some(held) = held.as_mut() else { return };
    // Given back first: another action may take the same key.
    held.retain(|action, known| {
        let keys = wanted.iter().find(|(own, _)| own == action).and_then(|(_, keys)| keys.parse::<Accelerator>().ok());
        known.as_ref().is_ok_and(|known| keys == Some(known.accelerator))
    });
    for (action, keys) in wanted {
        if !held.contains_key(&action) {
            let taken = register(&action, &keys).map_err(|error| error.to_string());
            if let Err(error) = &taken {
                warn!("hotkey {}: {error}", action.id());
            }
            held.insert(action, taken);
        }
    }
}

/// A key that types something needs another one held with it.
fn is_bare(keys: &Accelerator) -> bool {
    // F1 to F24, and the keys that only move or switch something.
    let types_nothing = matches!(keys.key, 0x70..=0x87 | 0x13 | 0x21..=0x24 | 0x2D | 0x91 | 0xAD..=0xB3);
    !(keys.ctrl || keys.alt || keys.win || types_nothing)
}

/// Gives something a key, or takes it away. A key that is taken is refused and the one before stays.
pub fn set(action: &Action, keys: Option<&str>) -> Result<()> {
    let game_id = settings::active_game_id();
    let keys: Option<Accelerator> = keys.map(str::parse).transpose()?;
    if let Some(keys) = &keys {
        ensure!(!is_bare(keys), t!("desktop.ark.hotkeys.bare"));
        let other = saved(&game_id).into_iter().find(|(other, own)| other != action && own.parse().is_ok_and(|own: Accelerator| own == *keys));
        let named = other.and_then(|(other, _)| other.title(&presets::load_presets(&game_id).presets));
        let overlay = window::hotkey();
        let opens = [overlay.hotkey, overlay.configured].iter().any(|own| own.parse().is_ok_and(|own: Accelerator| own == *keys));
        if let Some(name) = named.or_else(|| opens.then(|| t!("desktop.ark.hotkeys.overlay"))) {
            bail!(t!("backend.hotkeys.conflict", name = name));
        }
        let mut held = held();
        if let Some(held) = held.as_mut()
            && !held.get(action).is_some_and(|known| known.as_ref().is_ok_and(|known| known.accelerator == *keys))
        {
            held.insert(action.clone(), Ok(register(action, &keys.to_string())?));
        }
    }
    config::update(|config| {
        config.update_game(&game_id, |game| {
            let mut all = game.value(FIELD).as_object().cloned().unwrap_or_default();
            all.shift_remove(&action.id());
            if let Some(keys) = keys {
                all.insert(action.id(), keys.to_string().into());
            }
            game.set(FIELD, all);
        });
        Ok(())
    })?;
    refresh();
    HOTKEYS_CHANGED.emit(());
    Ok(())
}

/// A preset is gone, and its key is free.
pub fn forget(preset_id: &str) {
    let action = Action::Preset(preset_id.to_owned());
    if saved(&settings::active_game_id()).iter().any(|(own, _)| *own == action)
        && let Err(error) = set(&action, None)
    {
        warn!("hotkey {}: {error:#}", action.id());
    }
}

/// What can have a key in the current game, and the one it has.
pub fn rows() -> HotkeyRows {
    let game_id = settings::active_game_id();
    let presets = presets::load_presets(&game_id).presets;
    let keys: HashMap<Action, String> = saved(&game_id).into_iter().collect();
    let held = held();
    let row = |action: Action| {
        let operator = match &action {
            Action::Preset(id) => presets.iter().find(|preset| preset.id == *id)?.operator.clone(),
            _ => None,
        };
        let problem = held.as_ref().and_then(|held| held.get(&action)?.as_ref().err().cloned());
        Some(HotkeyRow { title: action.title(&presets)?, operator, keys: keys.get(&action).cloned().unwrap_or_default(), problem, action })
    };
    let arknights = [Action::NextVersion, Action::NextTurn].into_iter().filter(|_| game_id == GAME);
    let own = presets.iter().filter_map(|preset| row(Action::Preset(preset.id.clone())));
    let (sets, own) = own.partition(|row: &HotkeyRow| row.operator.is_some());
    HotkeyRows { general: arknights.chain([Action::Pause]).filter_map(&row).collect(), presets: own, sets }
}

/// The page of a part was opened, so that is the one the key changes.
pub fn remember_part(key: &str) {
    prefs::set(LAST_PART, key);
}

fn pressed(action: Action) {
    /// One key at a time. A second one while the first is carried out is dropped.
    static RUNNING: Solo = Solo::new();
    task::detach("hotkey", move || {
        let Some(_turn) = RUNNING.begin() else { return };
        let done = operation_log::run("hotkey:pressed", action.id(), || carry_out(&action));
        HOTKEY_SAID.emit(done.unwrap_or_else(|error| Said { text: error.to_string(), ok: false }));
    });
}

fn carry_out(action: &Action) -> Result<Said> {
    let well = |text: String| Ok(Said { text, ok: true });
    match action {
        Action::NextVersion => {
            let part = prefs::get(LAST_PART).filter(|part| !part.is_empty()).with_context(|| t!("desktop.ark.hotkeys.noPart"))?;
            next_version(&part)
        }
        Action::NextTurn => {
            let done = rotation::next(None)?;
            let names: Vec<_> = done.turns.into_iter().map(|turn| turn.pool).collect();
            let text = t!("desktop.ark.hotkeys.turned", name = names.join(&t!("common.listSeparator")));
            Ok(after_reload(text, &done.reload, done.reload_error))
        }
        Action::Pause => well(match quick_actions::toggle_all()? {
            // What the running game cannot let go of stays until it is closed.
            QuickOutcome::Channel { paused: true, packages } | QuickOutcome::Character { paused: true, packages, .. }
                if packages > 0 =>
            {
                let rest = t!("desktop.overlay.pause.packages", count = packages);
                format!("{} · {rest}", t!("overlay.quick.channelHidden"))
            }
            QuickOutcome::Channel { paused: true, .. } | QuickOutcome::Character { paused: true, .. } => {
                t!("overlay.quick.channelHidden")
            }
            QuickOutcome::Channel { paused: false, .. } | QuickOutcome::Character { paused: false, .. } => {
                t!("overlay.quick.channelShown")
            }
            QuickOutcome::Key { key } => t!("overlay.quick.keySent", key = key),
            QuickOutcome::Paused { count, failed: 0 } => t!("overlay.quick.allPaused", count = count),
            QuickOutcome::Paused { count, failed } => t!("overlay.quick.pausedPartial", count = count, failed = failed),
            QuickOutcome::Restored { count, .. } => t!("overlay.quick.allRestored", count = count),
        }),
        Action::Preset(id) => {
            let saved = presets::load_presets(&settings::active_game_id()).presets;
            let preset = saved.into_iter().find(|preset| preset.id == *id);
            let preset = preset.with_context(|| t!("backend.overlay.window.presetMissing"))?;
            let done = presets::preset_activate(&PresetRequest { preset_id: id.clone(), bind: None })?;
            let ok = done.errors.is_empty() && done.missing == 0 && done.reload_error.is_none();
            Ok(Said { text: view::presets::result_sentence(&preset, &done), ok })
        }
    }
}

/// Puts the next version of a part into use, in the order of names with the game's own at the end.
fn next_version(part: &str) -> Result<Said> {
    let wanted = NextVersion { part: part.to_owned(), original: true, random: false };
    let next = history::because(Reason::Hotkey, || service::next_version(&wanted))?;
    let title = match &next.version {
        Some(version) => {
            let folder = service::resolve_mod(&version.character_name, &version.mod_name)?;
            let named = metadata::read_mod_metadata(&folder).display_name().to_owned();
            if named.is_empty() { layout::version_label(&version.mod_name).to_owned() } else { named }
        }
        None => t!("arknights.parts.gameVersion"),
    };
    let part = preset_exchange::part_names(&[part.to_owned()]).join("");
    Ok(after_reload(t!("desktop.ark.hotkeys.switched", part = part, name = title), &next.reload, next.reload_error))
}

/// What was done, and what the running game has to do with it.
fn after_reload(text: String, reload: &ReloadResult, error: Option<String>) -> Said {
    match (error, reload.note()) {
        (Some(error), _) => Said { text: t!("arknights.reloadToggleFailed", error = error), ok: false },
        (None, Some(note)) => Said { text: format!("{text} · {note}"), ok: true },
        (None, None) => Said { text, ok: true },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_that_types_something_needs_another_one() {
        let bare = |text: &str| is_bare(&text.parse().unwrap());
        assert!(["A", "5", "Shift+A", "num5", "Enter", "Space", "-"].into_iter().all(bare));
        assert!(!["F8", "Shift+F8", "Ctrl+A", "Alt+num1", "PageUp", "MediaNextTrack"].into_iter().any(bare));
    }

    #[test]
    fn actions_are_saved_by_name() {
        for action in [Action::NextVersion, Action::NextTurn, Action::Pause, Action::Preset("a:b".into())] {
            assert_eq!(Action::parse(&action.id()), Some(action));
        }
        assert_eq!(Action::parse("later"), None);
    }
}
