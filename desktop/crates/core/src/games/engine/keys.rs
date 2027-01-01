//! The engine's own keys beside those of `d3dx.ini`: of its settings, the camera and movements. `loader_hotkeys` lists
//! and checks them with the others, since every one of them has to be free.

use super::{
    Applied, Engine, camera,
    control::SPEC,
    library::Library,
    pipe::{self, LiveKeys},
    settings::{self, EngineField, EngineSettings, EngineValue},
};
use crate::{
    games::endfield::{
        controls::KeyTrigger,
        efmr_control_list::ScriptKey,
        native_camera::{CameraAction, CameraField},
    },
    prelude::*,
};

/// Where a key is saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EngineKey {
    Setting(EngineField),
    Camera(CameraAction),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum KeyPart {
    Mods,
    Picture,
    Camera,
    Motion,
    /// Where the dancers stand.
    Stage,
}

/// Why a key does nothing now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Idle {
    CameraOff,
    /// Keyframes or the shot are off.
    GroupOff,
    MotionOff,
    /// The objects of the game are left alone.
    GameOff,
}

impl Idle {
    /// The name of its text below `desktop.engine.keys.idle`.
    pub const fn name(self) -> &'static str {
        match self {
            Self::CameraOff => "cameraOff",
            Self::GroupOff => "groupOff",
            Self::MotionOff => "motionOff",
            Self::GameOff => "gameOff",
        }
    }
}

/// A key as it is saved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnKey {
    pub key: EngineKey,
    pub part: KeyPart,
    pub label: String,
    /// In the words of 3DMigoto, empty without a key.
    pub text: String,
    pub default: &'static str,
    pub idle: Option<Idle>,
    /// It is pressed with Ctrl, Shift or Alt as well.
    pub takes_modifiers: bool,
}

impl EngineKey {
    /// `mira:mods_key` or `camera:toggle`.
    pub fn id(self) -> String {
        match self {
            Self::Setting(field) => format!("mira:{}", field.name()),
            Self::Camera(action) => format!("camera:{action}"),
        }
    }
}

const MOTION: [EngineField; 5] =
    [EngineField::PlayKey, EngineField::PauseKey, EngineField::PreviousKey, EngineField::NextKey, EngineField::LeadKey];
const STAGE: [EngineField; 10] = [
    EngineField::PlaceNextKey,
    EngineField::PlaceLeftKey,
    EngineField::PlaceRightKey,
    EngineField::PlaceForwardKey,
    EngineField::PlaceBackKey,
    EngineField::PlaceUpKey,
    EngineField::PlaceDownKey,
    EngineField::PlaceTurnLeftKey,
    EngineField::PlaceTurnRightKey,
    EngineField::PlaceResetKey,
];

fn of_settings(settings: &EngineSettings, field: EngineField, part: KeyPart, idle: Option<Idle>) -> OwnKey {
    OwnKey {
        key: EngineKey::Setting(field),
        part,
        label: t!(format!("desktop.engine.keys.names.{}", field.name())),
        text: settings.key(field).unwrap_or_default(),
        default: "",
        idle,
        takes_modifiers: field.takes_modifiers(settings.backend),
    }
}

/// The keys this build listens to. `in_wuwa` adds what only works in Wuthering Waves.
pub fn own(engine: &Engine, in_wuwa: bool) -> Vec<OwnKey> {
    let (settings, support) = (settings::read(engine), engine.support());
    let mut keys = Vec::new();
    if support.control {
        keys.push(of_settings(&settings, EngineField::ModsKey, KeyPart::Mods, None));
    }
    if !in_wuwa {
        return keys;
    }
    if support.takes(EngineField::HudKey, engine.backend) {
        keys.push(of_settings(&settings, EngineField::HudKey, KeyPart::Picture, None));
    }
    if support.camera {
        keys.extend(of_camera(engine));
    }
    let off = (!settings.is_on(EngineField::Stage)).then_some(Idle::MotionOff);
    if support.motion {
        keys.extend(MOTION.map(|field| of_settings(&settings, field, KeyPart::Motion, off)));
    }
    // An older build would refuse the whole file for one of these.
    if support.places {
        keys.push(of_settings(&settings, EngineField::DragKey, KeyPart::Motion, off));
        keys.extend(STAGE.map(|field| of_settings(&settings, field, KeyPart::Stage, off)));
    }
    if support.takes(EngineField::GuestsKey, engine.backend) {
        let nobody = settings.doubles() == 0 && settings.guests().next().is_none();
        let idle = match settings.is_on(EngineField::GameObjects) {
            false => Some(Idle::GameOff),
            true => nobody.then_some(Idle::GroupOff),
        };
        keys.push(of_settings(&settings, EngineField::GuestsKey, KeyPart::Motion, idle));
    }
    keys
}

fn of_camera(engine: &Engine) -> Vec<OwnKey> {
    let camera = camera::keys(engine);
    // The keys that start something come first, the others only move the camera.
    let first = [CameraAction::Toggle, CameraAction::Hold];
    let moving = CameraAction::ALL.into_iter().filter(|action| !first.contains(action));
    let known = first.into_iter().chain(moving).filter_map(|action| Some((action, camera.actions.get(&action)?)));
    let keys = known.map(|(action, key)| OwnKey {
        key: EngineKey::Camera(action),
        part: KeyPart::Camera,
        label: camera::label(action),
        text: Some(key.key.clone()).filter(|key| key != "off").unwrap_or_default(),
        default: Some(camera::default_key(action)).filter(|key| *key != "off").unwrap_or_default(),
        idle: match (camera.exists && camera.enabled, key.active) {
            (false, _) => Some(Idle::CameraOff),
            (true, false) => Some(Idle::GroupOff),
            (true, true) => None,
        },
        takes_modifiers: false,
    });
    keys.collect()
}

/// Saves a key, or none. The camera refuses one that another of its actions has.
pub fn set(game_id: &str, key: EngineKey, text: Option<String>) -> Result<Applied> {
    match key {
        EngineKey::Setting(field) => Ok(super::set(game_id, &[(field, Some(EngineValue::Key(text)))])?.applied),
        EngineKey::Camera(action) => {
            let text = text.map_or_else(|| "off".to_owned(), |text| text.to_lowercase());
            Ok(super::set_camera(game_id, &[(CameraField::Action(action), text.as_str().into())])?.applied)
        }
    }
}

/// A key of a Mod in the running game, with the words its page shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModKey {
    pub title: String,
    pub chords: Vec<String>,
}

/// The keys of the running game. Nothing while it does not run or cannot tell.
pub struct Running {
    pub keys: Vec<ModKey>,
    /// Who has the key of the engine's own instead, by its id of `hotkeys`.
    pub taken: Vec<(String, String)>,
}

fn script_name(section: &str) -> &str {
    section.strip_prefix("key").filter(|rest| !rest.is_empty()).unwrap_or(section)
}

fn running(live: &LiveKeys, library: &Library) -> Running {
    let title = |key: &ScriptKey| {
        let file = live.file_of(key).unwrap_or(&key.scope);
        format!("{} · {}", library.title(file), script_name(&key.section))
    };
    let taken = live.shortcuts.iter().filter_map(|own| {
        let winner = own.disabled_by.as_ref()?;
        let by_key = winner.key.and_then(|index| live.keys.iter().find(|key| key.index == index)).map(title);
        let by_row = winner.row.as_ref().map(|row| {
            let name = row.rsplit_once(':').map_or(row.as_str(), |(_, name)| name);
            name.replace('_', " ")
        });
        Some((own.id.clone(), by_key.or(by_row)?))
    });
    Running {
        taken: taken.collect(),
        keys: live
            .keys
            .iter()
            .map(|key| ModKey {
                title: title(key),
                chords: key.keys.iter().chain(&key.back).cloned().collect(),
            })
            .collect(),
    }
}

/// The sections of `[Key…]` a key of the player's own can be given to: file, name and whether it is a cycle.
pub(crate) fn bindable(live: &LiveKeys) -> impl Iterator<Item = (String, String, bool)> {
    live.keys.iter().filter_map(|key| {
        let cycles = key.trigger == KeyTrigger::Cycle;
        Some((live.file_of(key)?.to_owned(), key.section.clone(), cycles))
    })
}

pub fn in_game(engine: &Engine) -> Option<Running> {
    let control = engine.control();
    if !control.is_running() {
        return None;
    }
    match pipe::hotkeys(&control) {
        Ok(live) => Some(running(&live, &Library::new(&engine.root))),
        Err(error) => {
            debug!("[{}] no keys: {error}", SPEC.name);
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{super::tests::newest, *};
    use crate::games::test_files::write;

    #[test]
    fn keys_are_listed_with_what_keeps_them_from_working() {
        let folder = tempfile::tempdir().unwrap();
        let engine = newest(folder.path());
        write(folder.path(), "mira-camera.ini", "[camera]\ntoggle=f7\nhold=f6\n");
        write(folder.path(), "mira-options.ini", "[mira]\nmods_key = ctrl f11\n");
        let keys = own(&engine, true);
        let key = |id: &str| keys.iter().find(|key| key.key.id() == id).unwrap();
        assert_eq!((keys[0].key.id().as_str(), keys[0].text.as_str(), keys[0].takes_modifiers), ("mira:mods_key", "ctrl f11", true));
        assert_eq!((key("camera:toggle").idle, key("camera:toggle").text.as_str()), (None, "f7"));
        assert_eq!((key("camera:path_add").idle, key("camera:path_add").default), (Some(Idle::GroupOff), "insert"));
        assert_eq!((key("mira:play").idle, key("mira:play").text.as_str()), (Some(Idle::MotionOff), ""));
        let guests = |keys: &[OwnKey]| keys.iter().find(|key| key.key == EngineKey::Setting(EngineField::GuestsKey)).unwrap().clone();
        assert_eq!((guests(&keys).key.id().as_str(), guests(&keys).idle), ("mira:guests.key", Some(Idle::GameOff)));
        write(folder.path(), "mira-game.ini", "[game]\nobjects = on\n[guests]\nguest2 = sk_someone\nkey = F9\n");
        assert_eq!((guests(&own(&engine, true)).text.as_str(), guests(&own(&engine, true)).idle), ("F9", None));
        assert!(keys.iter().all(|key| !key.label.contains('.')), "{keys:?}");
        assert_eq!(own(&engine, false).len(), 1);
        // What a build does not listen to is not offered.
        write(folder.path(), "d3d11.dll", "mira-rigs");
        let older = own(&Engine { runtime: Some(folder.path().join("d3d11.dll")), ..engine }, true);
        assert!(older.len() == MOTION.len() && older.iter().all(|key| key.part == KeyPart::Motion));
        assert_eq!(keys.iter().filter(|key| key.part == KeyPart::Stage && !key.label.contains('.')).count(), STAGE.len());
    }

    #[test]
    fn a_key_that_a_mod_has_names_the_mod() {
        let folder = tempfile::tempdir().unwrap();
        write(folder.path(), "Mods/安可/Coat/mod.ini", "");
        let live: LiveKeys = serde_json::from_value(json!({
            "files": ["Mods\\安可\\Coat\\mod.ini"],
            "keys": [{ "index": 3, "scope": "coat", "section": "keysleeve", "type": "cycle", "keys": ["no_modifiers f11"], "file": 0 }],
            "shortcuts": [
                { "id": "framework:mods_key", "key": "no_modifiers f11", "disabledBy": { "key": 3 } },
                { "id": "framework:reload", "key": "f10", "disabledBy": null },
                { "id": "bind:idle", "key": "f9", "disabledBy": { "row": "hunting:analyse_frame" } }] }))
        .unwrap();
        let running = running(&live, &Library::new(folder.path()));
        assert_eq!(running.taken[0], ("framework:mods_key".to_owned(), "安可 / Coat · sleeve".to_owned()));
        assert_eq!((running.taken.len(), running.taken[1].1.as_str()), (2, "analyse frame"));
        let bindable: Vec<_> = bindable(&live).collect();
        assert_eq!(bindable, [(r"Mods\安可\Coat\mod.ini".to_owned(), "keysleeve".to_owned(), true)]);
    }
}
