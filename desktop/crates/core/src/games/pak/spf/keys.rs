//! Every key SPF answers in the game: its own, those of its camera and movements, and those of the Mods, with who has
//! a key that several want. While the game runs the keys of the Mods are the ones it reports; otherwise they come from
//! the manifests of the enabled Mods and from what was saved.

use std::collections::HashMap;

use super::{
    camera,
    control::SPEC,
    key::SpfKey,
    manifest,
    pipe::{self, Answer, KeyChange, LiveKeys},
    settings::{self, Applied, SpfField, SpfFile, SpfSettings, SpfValue},
    state::{self, SavedState},
};
use crate::{
    games::endfield::{
        control_pipe::{Control, ControlError, Failure},
        native_camera::{CameraAction, CameraField, CameraKeys, CameraValue},
    },
    prelude::*,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SpfKeySource {
    /// SPF's panel, reload, pause and the interface of the game.
    Framework,
    Camera,
    Motion,
    /// The weather and the look of the squad.
    Looks,
    Mod,
}

/// Where a key is saved.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SpfKeyTarget {
    Setting(SpfField),
    Camera(CameraAction),
    #[serde(rename_all = "camelCase")]
    Mod { mod_id: String, binding: String },
}

/// The Mod of a key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpfKeyOwner {
    pub mod_id: String,
    /// Its item and folder in the library.
    pub title: String,
    pub folder: PathBuf,
    /// Its keys are not switched off.
    pub answers: bool,
}

/// Why a key does nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SpfKeyInactive {
    /// The camera is off.
    CameraOff,
    /// Depth of field or keyframes are.
    GroupOff,
    MotionOff,
    /// The keys of its Mod are.
    ModKeysOff,
    /// Mods are switched in the panel alone.
    MenuOnly,
}

impl SpfKeyInactive {
    /// The name of its text below `desktop.spf.keys.inactive`.
    pub const fn name(self) -> &'static str {
        match self {
            Self::CameraOff => "cameraOff",
            Self::GroupOff => "groupOff",
            Self::MotionOff => "motionOff",
            Self::ModKeysOff => "modKeysOff",
            Self::MenuOnly => "menuOnly",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpfKeyRow {
    pub id: String,
    pub source: SpfKeySource,
    pub target: SpfKeyTarget,
    /// What it does, in the author's words for a Mod.
    pub label: String,
    pub key: Option<SpfKey>,
    /// What it is without a change.
    pub default: Option<SpfKey>,
    pub owner: Option<SpfKeyOwner>,
    /// It steps backwards.
    pub reverse: bool,
    pub inactive: Option<SpfKeyInactive>,
    /// The row that has the key instead.
    pub taken_by: Option<String>,
    /// Rows that answer together with this one.
    pub together: Vec<String>,
}

impl SpfKeyRow {
    pub fn is_changed(&self) -> bool {
        self.key != self.default
    }
    pub fn is_in_conflict(&self) -> bool {
        self.taken_by.is_some() || !self.together.is_empty()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SpfKeys {
    pub rows: Vec<SpfKeyRow>,
    /// The keys of the Mods are the ones the running game reports.
    pub live: bool,
    /// Why they are not, while the game runs.
    pub note: Option<String>,
    pub menu_only: bool,
    /// Files that cannot be changed, with the reason.
    pub protected: Vec<(SpfFile, String)>,
}

impl SpfKeys {
    pub fn row(&self, id: &str) -> Option<&SpfKeyRow> {
        self.rows.iter().find(|row| row.id == id)
    }
    /// How many keys do not do what they say.
    pub fn conflicts(&self) -> usize {
        self.rows.iter().filter(|row| row.is_in_conflict()).count()
    }
}

/// The keys that answer whatever else has them.
pub const FRAMEWORK: [SpfField; 4] = [SpfField::PanelKey, SpfField::AsiPanelKey, SpfField::ReloadKey, SpfField::PauseKey];
const MOTION: [SpfField; 4] =
    [SpfField::MotionPlayKey, SpfField::MotionStopKey, SpfField::MotionNextKey, SpfField::MotionPreviousKey];
const LOOKS: [SpfField; 6] = [
    SpfField::WorldNextTime,
    SpfField::WorldNextWeather,
    SpfField::WorldKey,
    SpfField::VoiceNext,
    SpfField::VoiceKey,
    SpfField::SquadKey,
];

struct ModKey {
    binding: String,
    label: String,
    key: Option<SpfKey>,
    default: Option<SpfKey>,
    reverse: bool,
}

pub(super) struct ModKeys {
    owner: SpfKeyOwner,
    keys: Vec<ModKey>,
}

/// From the manifests below a folder.
fn from_disk(folder: &Path, saved: &SavedState, title: &dyn Fn(&Path, &str) -> String) -> Vec<ModKeys> {
    let of_manifest = |bound: manifest::Bound| {
        let own = saved.get(&bound.mod_id);
        let keys = bound.bindings.into_iter().map(|binding| ModKey {
            key: own.map_or_else(|| binding.key.clone(), |own| own.key(&binding.id, binding.key.as_ref())),
            reverse: binding.reverse,
            binding: binding.id,
            label: binding.label,
            default: binding.key,
        });
        let owner = SpfKeyOwner {
            title: title(&bound.folder, &bound.name),
            answers: own.and_then(|own| own.answers_keys).unwrap_or(true),
            mod_id: bound.mod_id,
            folder: bound.folder,
        };
        ModKeys { owner, keys: keys.collect() }
    };
    manifest::bound(folder).into_iter().map(of_manifest).collect()
}

fn from_game(live: LiveKeys, title: &dyn Fn(&Path, &str) -> String) -> Vec<ModKeys> {
    let mut mods: Vec<ModKeys> = Vec::new();
    for key in live.keys {
        let found = ModKey {
            key: SpfKey::parse(&key.key),
            default: SpfKey::parse(&key.default),
            reverse: key.reverse,
            binding: key.binding,
            label: key.label,
        };
        match mods.iter_mut().find(|known| known.owner.mod_id == key.mod_id) {
            Some(known) => {
                known.owner.answers |= key.enabled;
                known.keys.push(found);
            }
            None => {
                let folder = PathBuf::from(&key.root);
                let title = title(&folder, &key.mod_id);
                let owner = SpfKeyOwner { title, folder, answers: key.enabled, mod_id: key.mod_id };
                mods.push(ModKeys { owner, keys: vec![found] });
            }
        }
    }
    // With all of them silent the switch of a single one cannot be told.
    if live.menu_only && mods.iter().all(|known| !known.owner.answers) {
        mods.iter_mut().for_each(|known| known.owner.answers = true);
    }
    mods
}

fn setting_id(field: SpfField) -> String {
    format!("setting:{}", field.name())
}

/// The name of a key of SPF's own.
pub fn setting_label(field: SpfField) -> String {
    t!(format!("desktop.spf.keys.actions.{}", field.name()))
}

fn own_rows(settings: &SpfSettings, camera: &CameraKeys) -> Vec<SpfKeyRow> {
    let setting = |source, field: SpfField, inactive| SpfKeyRow {
        id: setting_id(field),
        source,
        target: SpfKeyTarget::Setting(field),
        label: setting_label(field),
        key: settings.key(field),
        default: match field.default_value() {
            SpfValue::Key(key) => key,
            _ => None,
        },
        owner: None,
        reverse: false,
        inactive,
        taken_by: None,
        together: Vec::new(),
    };
    let framework = FRAMEWORK.into_iter().chain([SpfField::HudKey]);
    let mut rows: Vec<_> = framework.map(|field| setting(SpfKeySource::Framework, field, None)).collect();
    let action_row = |action: CameraAction, key: &str, active: bool| SpfKeyRow {
        id: format!("camera:{action}"),
        source: SpfKeySource::Camera,
        target: SpfKeyTarget::Camera(action),
        label: camera::label(action),
        key: Some(key).filter(|key| *key != "off").and_then(SpfKey::parse),
        default: Some(camera::standard_key(action)).filter(|key| *key != "off").and_then(SpfKey::parse),
        owner: None,
        reverse: false,
        inactive: match (camera.enabled, active) {
            (false, _) => Some(SpfKeyInactive::CameraOff),
            (true, false) => Some(SpfKeyInactive::GroupOff),
            (true, true) => None,
        },
        taken_by: None,
        together: Vec::new(),
    };
    // The keys that start something come first, the others work only in flight.
    let first = [CameraAction::Toggle, CameraAction::Hold, CameraAction::Freeze].into_iter();
    let flying = CameraAction::ALL.into_iter().filter(|action| camera::is_for_flight(*action));
    let known = first.chain(flying).filter_map(|action| Some((action, camera.actions.get(&action)?)));
    rows.extend(known.map(|(action, key)| action_row(action, &key.key, key.active)));
    let off = (!settings.is_on(SpfField::Motion)).then_some(SpfKeyInactive::MotionOff);
    rows.extend(MOTION.map(|field| setting(SpfKeySource::Motion, field, off)));
    rows.extend(LOOKS.map(|field| {
        let whole = match field {
            SpfField::WorldNextTime | SpfField::WorldNextWeather => Some(SpfField::World),
            SpfField::VoiceNext => Some(SpfField::Voice),
            // The others switch the whole thing on.
            _ => None,
        };
        let off = whole.is_some_and(|whole| !settings.is_on(whole));
        setting(SpfKeySource::Looks, field, off.then_some(SpfKeyInactive::GroupOff))
    }));
    rows
}

fn mod_rows(mods: Vec<ModKeys>, menu_only: bool) -> impl Iterator<Item = SpfKeyRow> {
    mods.into_iter().flat_map(move |ModKeys { owner, keys }| {
        let inactive = match (menu_only, owner.answers) {
            (true, _) => Some(SpfKeyInactive::MenuOnly),
            (false, false) => Some(SpfKeyInactive::ModKeysOff),
            (false, true) => None,
        };
        keys.into_iter().map(move |key| SpfKeyRow {
            id: format!("mod:{}:{}", owner.mod_id.to_ascii_lowercase(), key.binding.to_ascii_lowercase()),
            source: SpfKeySource::Mod,
            target: SpfKeyTarget::Mod { mod_id: owner.mod_id.clone(), binding: key.binding },
            label: key.label,
            key: key.key,
            default: key.default,
            owner: Some(owner.clone()),
            reverse: key.reverse,
            inactive,
            taken_by: None,
            together: Vec::new(),
        })
    })
}

/// How a key stands to others. A lower number has it before a higher one.
fn rank(row: &SpfKeyRow) -> Option<u8> {
    match &row.target {
        SpfKeyTarget::Setting(field) if FRAMEWORK.contains(field) => Some(0),
        SpfKeyTarget::Mod { .. } => Some(1),
        SpfKeyTarget::Setting(_) => Some(2),
        SpfKeyTarget::Camera(action) => (!camera::steers(*action)).then_some(2),
    }
}

/// SPF reserves a key without modifiers with all of them, but for the one that forces its own panel.
fn overlaps(row: &SpfKeyRow, key: &SpfKey, other: &SpfKey) -> bool {
    let reserves = rank(row) == Some(0) && row.target != SpfKeyTarget::Setting(SpfField::AsiPanelKey);
    key == other || reserves && !key.has_modifier() && key.same_key(other)
}

/// Other Mods on the same key are no conflict: each answers for its own character.
fn find_conflicts(rows: &mut [SpfKeyRow]) {
    let mut by_key: HashMap<String, Vec<usize>> = HashMap::new();
    for (index, row) in rows.iter().enumerate() {
        if let Some(key) = row.key.as_ref().filter(|_| row.inactive.is_none() && rank(row).is_some()) {
            by_key.entry(key.name().to_ascii_lowercase()).or_default().push(index);
        }
    }
    for indices in by_key.into_values().filter(|indices| indices.len() > 1) {
        for &index in &indices {
            let row = &rows[index];
            let (Some(key), Some(own)) = (&row.key, rank(row)) else { continue };
            let mut taken = None;
            let mut together = Vec::new();
            for &other in indices.iter().filter(|other| **other != index) {
                let other = &rows[other];
                let (Some(other_key), Some(others)) = (&other.key, rank(other)) else { continue };
                // In flight the camera has its keys before the panel, and the panel has them otherwise.
                let apart = others == 0 && matches!(row.target, SpfKeyTarget::Camera(action) if camera::is_for_flight(action));
                if others < own && !apart && overlaps(other, other_key, key) {
                    taken.get_or_insert_with(|| other.id.clone());
                } else if others == own && key == other_key {
                    let same_mod = row.owner.as_ref().map(|owner| &owner.mod_id) == other.owner.as_ref().map(|owner| &owner.mod_id);
                    if same_mod {
                        together.push(other.id.clone());
                    }
                }
            }
            let row = &mut rows[index];
            row.together = if taken.is_some() { Vec::new() } else { together };
            row.taken_by = taken;
        }
    }
}

fn build(settings: &SpfSettings, camera: &CameraKeys, mods: Vec<ModKeys>, live: bool, menu_only: bool) -> SpfKeys {
    let mut rows = own_rows(settings, camera);
    rows.extend(mod_rows(mods, menu_only));
    find_conflicts(&mut rows);
    let files = [SpfFile::Main, SpfFile::View, SpfFile::Motion, SpfFile::World, SpfFile::Voice, SpfFile::Squad];
    let protected = files.into_iter().filter_map(|file| Some((file, settings.protected(file)?.to_owned())));
    let mut protected: Vec<_> = protected.collect();
    if camera.read_only && protected.iter().all(|(file, _)| *file != SpfFile::View) {
        protected.push((SpfFile::View, t!("desktop.spf.camera.cameraProtected")));
    }
    SpfKeys { rows, live, note: None, menu_only, protected }
}

/// `folders` are those of the enabled Mods, `title` names a Mod by the folder of its manifest.
pub fn read(root: &Path, folders: &[PathBuf], control: &Control, title: &dyn Fn(&Path, &str) -> String) -> SpfKeys {
    let (settings, camera) = (settings::read(root), camera::SPF.keys(root, None));
    let mut note = None;
    if control.is_running() {
        match pipe::hotkeys(control) {
            Ok(live) => {
                let menu_only = live.menu_only;
                return build(&settings, &camera, from_game(live, title), true, menu_only);
            }
            Err(error) => note = Some(explain(&error)),
        }
    }
    let saved = state::read(root);
    let mods = folders.iter().flat_map(|folder| from_disk(folder, &saved, title)).collect();
    let menu_only = settings.is_on(SpfField::MenuOnly);
    SpfKeys { note, ..build(&settings, &camera, mods, false, menu_only) }
}

/// The keys of the Mod in a folder, whether or not it is on. The running game tells them when it has the Mod.
pub(super) fn of_mod(root: &Path, folder: &Path, control: &Control) -> Vec<SpfKeyRow> {
    let title = |_: &Path, name: &str| name.to_owned();
    let ids: Vec<String> = manifest::bound(folder).into_iter().map(|bound| bound.mod_id).collect();
    let own = |keys: SpfKeys| -> Vec<SpfKeyRow> {
        let is_own = |row: &SpfKeyRow| {
            row.owner.as_ref().is_some_and(|owner| ids.iter().any(|id| id.eq_ignore_ascii_case(&owner.mod_id)))
        };
        keys.rows.into_iter().filter(is_own).collect()
    };
    let keys = read(root, &[folder.to_path_buf()], control, &title);
    let (is_live, rows) = (keys.live, own(keys));
    if !is_live || !rows.is_empty() {
        return rows;
    }
    let (settings, camera) = (settings::read(root), camera::SPF.keys(root, None));
    let mods = from_disk(folder, &state::read(root), &title);
    own(build(&settings, &camera, mods, false, settings.is_on(SpfField::MenuOnly)))
}

fn explain(error: &ControlError) -> String {
    match error.remote() {
        Some("unknown_command") => t!("desktop.spf.updateForKeys"),
        Some("range") => t!("desktop.spf.keys.unknown"),
        _ => error.to_string(),
    }
}

fn number_of(live: &LiveKeys, mod_id: &str, binding: &str) -> Option<u32> {
    let is_it = |key: &&pipe::LiveKey| key.mod_id.eq_ignore_ascii_case(mod_id) && key.binding.eq_ignore_ascii_case(binding);
    live.keys.iter().find(is_it).map(|key| key.index)
}

fn bind_live(control: &Control, mod_id: &str, binding: &str, change: &KeyChange) -> Answer<()> {
    let live = pipe::hotkeys(control)?;
    let missing = || SPEC.error(Failure::Remote { error: "not_found".into(), reason: None, detail: None });
    let index = number_of(&live, mod_id, binding).ok_or_else(missing)?;
    pipe::bind(control, live.generation, index, change)
}

/// Changes a key wherever it is saved.
pub fn change(root: &Path, control: &Control, target: &SpfKeyTarget, change: &KeyChange) -> Result<Applied> {
    match target {
        SpfKeyTarget::Setting(field) => {
            ensure!(field.is_key(), t!("desktop.spf.file.invalidValue"));
            if let KeyChange::Set(key) = change {
                let settings = settings::read(root);
                let others = FRAMEWORK.into_iter().chain([SpfField::HudKey]).chain(MOTION).chain(LOOKS).filter(|other| other != field);
                let taken = others.into_iter().find(|other| settings.key(*other).as_ref() == Some(key));
                if let Some(other) = taken {
                    bail!(t!("desktop.spf.keys.taken", name = setting_label(other)));
                }
                // Both are in one file, which SPF refuses for a key that is there twice.
                if *field == SpfField::HudKey {
                    let bound = camera::SPF.keys(root, None).actions;
                    let mut bound = bound.into_iter().filter(|(_, own)| own.active);
                    if let Some((action, _)) = bound.find(|(_, own)| own.key == key.to_string()) {
                        bail!(t!("desktop.spf.keys.taken", name = camera::label(action)));
                    }
                }
                ensure!(!key.is_modifier(), t!("desktop.spf.keys.modifierAlone"));
            }
            let value = match change {
                KeyChange::Set(key) => Some(Some(key.clone()).into()),
                KeyChange::Clear => Some(SpfValue::Key(None)),
                KeyChange::Default => None,
            };
            settings::write(root, &[(*field, value)])?;
            Ok(settings::hand_over(control))
        }
        SpfKeyTarget::Camera(action) => {
            let key: CameraValue = match change {
                KeyChange::Set(key) => key.to_string().as_str().into(),
                KeyChange::Clear => "off".into(),
                KeyChange::Default => camera::standard_key(*action).into(),
            };
            camera::write(root, &[(CameraField::Action(*action), key)])?;
            Ok(settings::hand_over(control))
        }
        SpfKeyTarget::Mod { mod_id, binding } => {
            if let KeyChange::Set(key) = change {
                ensure!(!key.is_modifier(), t!("desktop.spf.keys.modifierAlone"));
            }
            if control.is_running() {
                bind_live(control, mod_id, binding, change).map_err(|error| Error::msg(explain(&error)))?;
                return Ok(Applied { running: true, applied: true, ..Default::default() });
            }
            let key = match change {
                KeyChange::Set(key) => Some(Some(key)),
                KeyChange::Clear => Some(None),
                KeyChange::Default => None,
            };
            state::set_key(root, mod_id, binding, key)?;
            Ok(Applied::default())
        }
    }
}

/// Whether the keys of a Mod answer.
pub fn set_answers(root: &Path, control: &Control, mod_id: &str, on: bool) -> Result<Applied> {
    if !control.is_running() {
        state::set_answers(root, mod_id, on)?;
        return Ok(Applied::default());
    }
    let (generation, program) = program(control, mod_id)?;
    pipe::answer_keys(control, generation, program, on).map_err(|error| Error::msg(explain(&error)))?;
    Ok(Applied { running: true, applied: true, ..Default::default() })
}

/// The number of a Mod in the running game.
pub(super) fn program(control: &Control, mod_id: &str) -> Answer<(u32, u32)> {
    let missing = || SPEC.error(Failure::Remote { error: "not_found".into(), reason: None, detail: None });
    // The list leaves out Mods without anything to use, and an older SPF has no `hotkeys`.
    if let Ok(live) = pipe::hotkeys(control)
        && let Some(key) = live.keys.iter().find(|key| key.mod_id.eq_ignore_ascii_case(mod_id))
    {
        return Ok((live.generation, key.mod_index));
    }
    let list = control.list()?.list;
    let program = list.programs.iter().find(|program| program.id.eq_ignore_ascii_case(mod_id)).ok_or_else(missing)?;
    Ok((list.generation.ok_or_else(missing)?, program.index))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::{
        endfield::control_pipe::{
            Overrides,
            tests::{Answer as Reply, FakePipe},
        },
        test_files::write,
    };

    fn stopped(root: &Path) -> Control {
        Control::with(&SPEC, root, Overrides { process: Some(None), ..Default::default() })
    }

    fn own_name(_: &Path, name: &str) -> String {
        name.to_owned()
    }

    fn library() -> (tempfile::TempDir, Vec<PathBuf>) {
        let folder = tempfile::tempdir().unwrap();
        let coat = "[Mod]\nid=Coat\nname=外套\n[ToggleGroupSleeves]\nlabel=袖子\nkey=Num 1\n[ToggleGroupBelt]\nlabel=腰带\n\
            [KeyGlow]\nlabel=发光\nkey=F11\n[AnimationSway]\nlabel=摇摆\nkey=Num 1\n";
        write(folder.path(), "coat/mod.ini", coat);
        write(folder.path(), "hat/mod.ini", "[Mod]\nid=Hat\n[KeyHat]\nkey=Num 1\n[KeyView]\nkey=F7\n[KeyR]\nkey=Ctrl+F10\n");
        let mods = ["coat", "hat"].map(|name| folder.path().join(name)).to_vec();
        (folder, mods)
    }

    fn row<'a>(keys: &'a SpfKeys, id: &str) -> &'a SpfKeyRow {
        keys.row(id).unwrap_or_else(|| panic!("{id} is not in {:?}", keys.rows.iter().map(|row| &row.id).collect::<Vec<_>>()))
    }

    #[test]
    fn the_keys_of_enabled_mods_are_known_without_the_game() {
        let (folder, mods) = library();
        let root = folder.path().join("SPF");
        let keys = read(&root, &mods, &stopped(&root), &own_name);
        assert!(!keys.live && keys.note.is_none() && keys.protected.is_empty());
        let sleeves = row(&keys, "mod:coat:group:sleeves");
        assert_eq!((sleeves.label.as_str(), sleeves.owner.as_ref().unwrap().title.as_str()), ("袖子", "外套"));
        // Two of the same Mod answer together; another Mod on the key is no conflict.
        assert_eq!(sleeves.together, ["mod:coat:anim:sway"]);
        assert!(!row(&keys, "mod:hat:keyhat").is_in_conflict());
        assert_eq!(row(&keys, "mod:coat:group:belt").key, None);
        // SPF's own keys come before Mods, with every modifier, and Mods before the camera.
        assert_eq!(row(&keys, "mod:coat:keyglow").taken_by.as_deref(), Some("setting:toggle_global_pause"));
        assert_eq!(row(&keys, "mod:hat:keyr").taken_by.as_deref(), Some("setting:reload_controls"));
        assert_eq!(row(&keys, "camera:toggle").taken_by.as_deref(), Some("mod:hat:keyview"));
        assert!(!row(&keys, "camera:forward").is_in_conflict());
        assert_eq!(row(&keys, "camera:path_add").inactive, Some(SpfKeyInactive::GroupOff));
        assert_eq!(row(&keys, "setting:next_time").inactive, Some(SpfKeyInactive::GroupOff));
        assert_eq!(row(&keys, "setting:world_toggle").inactive, None);
        assert_eq!(keys.conflicts(), 5);
        // In flight this is the camera's, and the panel's otherwise.
        write(&root, "view.ini", "[camera]\npath=on\n");
        let keys = read(&root, &mods, &stopped(&root), &own_name);
        let add = row(&keys, "camera:path_add");
        assert_eq!((add.key.as_ref().map(SpfKey::label), add.inactive, add.is_in_conflict()), (Some("Insert".into()), None, false));
    }

    #[test]
    fn changes_are_saved_where_the_key_belongs() {
        let (folder, mods) = library();
        let root = folder.path().join("SPF");
        let control = stopped(&root);
        let of_mod = |binding: &str| SpfKeyTarget::Mod { mod_id: "Coat".into(), binding: binding.into() };
        let to = |key: &str| KeyChange::Set(SpfKey::parse(key).unwrap());
        change(&root, &control, &of_mod("group:belt"), &to("Num 4")).unwrap();
        change(&root, &control, &of_mod("KeyGlow"), &KeyChange::Clear).unwrap();
        change(&root, &control, &SpfKeyTarget::Setting(SpfField::ReloadKey), &to("Ctrl+R")).unwrap();
        change(&root, &control, &SpfKeyTarget::Setting(SpfField::MotionPlayKey), &to("F9")).unwrap();
        change(&root, &control, &SpfKeyTarget::Camera(CameraAction::Toggle), &to("F8")).unwrap();
        set_answers(&root, &control, "Hat", false).unwrap();
        let keys = read(&root, &mods, &control, &own_name);
        let shown = |id: &str| row(&keys, id).key.as_ref().map(SpfKey::label).unwrap_or_default();
        let ids = ["mod:coat:group:belt", "mod:coat:keyglow", "setting:reload_controls", "setting:play_key", "camera:toggle"];
        assert_eq!(ids.map(shown), ["Num 4", "", "Ctrl + R", "F9", "F8"]);
        assert_eq!(row(&keys, "mod:hat:keyr").inactive, Some(SpfKeyInactive::ModKeysOff));
        assert!(row(&keys, "camera:toggle").is_changed() && row(&keys, "mod:coat:keyglow").is_changed());
        change(&root, &control, &of_mod("KeyGlow"), &KeyChange::Default).unwrap();
        assert!(!row(&read(&root, &mods, &control, &own_name), "mod:coat:keyglow").is_changed());
        for (target, change_to) in [
            (SpfKeyTarget::Setting(SpfField::PauseKey), to("Ctrl+R")),
            (SpfKeyTarget::Setting(SpfField::PanelKey), KeyChange::Clear),
            (SpfKeyTarget::Setting(SpfField::HudKey), to("Shift")),
            (SpfKeyTarget::Setting(SpfField::HudKey), to("W")),
            (SpfKeyTarget::Camera(CameraAction::Forward), to("S")),
            (SpfKeyTarget::Setting(SpfField::Bloom), to("F1")),
            (SpfKeyTarget::Setting(SpfField::SquadKey), to("F9")),
        ] {
            assert!(change(&root, &control, &target, &change_to).is_err(), "{target:?}");
        }
    }

    #[test]
    fn a_running_game_reports_its_keys_and_takes_the_change() {
        let pipe = FakePipe::serve(|request| {
            Reply::Json(match request.command.as_str() {
                "status" => json!({ "ok": true, "ready": true, "generation": 6, "features": ["settings"] }),
                "hotkeys" => json!({ "ok": true, "generation": 6, "menuOnly": false, "framework": [], "keys": [
                    { "index": 3, "mod": "Coat", "modIndex": 2, "root": "D:\\Coat", "binding": "group:sleeves", "label": "袖子",
                        "key": "F9", "default": "Num 1", "back": "", "reverse": false, "enabled": false }] }),
                _ => json!({ "ok": true }),
            })
        });
        let folder = tempfile::tempdir().unwrap();
        let control = Control::with(&SPEC, folder.path(), pipe.overrides());
        let keys = read(folder.path(), &[], &control, &own_name);
        let sleeves = row(&keys, "mod:coat:group:sleeves");
        assert!(keys.live && sleeves.is_changed() && sleeves.inactive == Some(SpfKeyInactive::ModKeysOff));
        pipe.requests();
        let target = sleeves.target.clone();
        assert!(change(folder.path(), &control, &target, &KeyChange::Default).unwrap().applied);
        assert_eq!(pipe.requests().last().unwrap(), "bind 6 3 default");
        set_answers(folder.path(), &control, "coat", true).unwrap();
        assert_eq!(pipe.requests().last().unwrap(), "keys 6 2 1");
        assert!(!folder.path().join("state.ini").exists());
        let gone = SpfKeyTarget::Mod { mod_id: "Hat".into(), binding: "KeyX".into() };
        assert!(change(folder.path(), &control, &gone, &KeyChange::Clear).is_err());
    }

    #[test]
    fn an_older_spf_leaves_the_list_to_the_files() {
        let pipe = FakePipe::serve(|_| Reply::Json(json!({ "ok": false, "error": "unknown_command" })));
        let (folder, mods) = library();
        let root = folder.path().join("SPF");
        let control = Control::with(&SPEC, &root, pipe.overrides());
        let keys = read(&root, &mods, &control, &own_name);
        assert!(!keys.live && keys.note.is_some() && keys.row("mod:coat:group:sleeves").is_some());
        let applied = change(&root, &control, &SpfKeyTarget::Setting(SpfField::ReloadKey), &KeyChange::Clear).unwrap();
        assert!(applied.running && !applied.applied && applied.note.is_some());
    }
}
