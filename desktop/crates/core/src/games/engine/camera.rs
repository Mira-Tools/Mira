//! The engine's free camera, `mira-camera.ini`. Without the file there is none, and the engine refuses it for a line it
//! does not know. The entries are those of EFMR's and a few more.

use super::{
    Engine,
    settings::{TEXTS, writing},
};
use crate::{
    games::{
        endfield::{
            efmr_camera_pad::PadField,
            native_camera::{CameraAction, CameraField, CameraKeys, CameraProfile, CameraSettings, CameraValue, Loaded},
        },
        ini_file::{Dialect, Ini, Wins},
        loader_hotkeys,
    },
    i18n,
    prelude::*,
};

pub(super) const FILE: &str = "mira-camera.ini";
const SECTION: &str = "camera";
const DIALECT: Dialect = Dialect { wins: Wins::Last, trailing_comments: false, max_bytes: 16384, texts: TEXTS };
/// Entries for those who write the file.
const OTHERS: [&str; 1] = ["path_place"];
/// What the profile calls a build that leaves the input to the game. It refuses a file with one of [`is_of_flight`].
const BEFORE_FLIGHT: &str = "0";

/// What came with a camera that takes the keys, the mouse and the gamepad from the game.
fn is_of_flight(field: CameraField) -> bool {
    use CameraField::*;
    matches!(field, TakeInput | Shake | NoFade | Action(CameraAction::Around | CameraAction::FreezePose))
}

fn version(engine: &Engine) -> Option<&'static str> {
    (!engine.support().flight).then_some(BEFORE_FLIGHT)
}

pub static ENGINE: CameraProfile = CameraProfile {
    has: |field, version| {
        use CameraField::*;
        let takes_input = version != Some(BEFORE_FLIGHT);
        match field {
            field if is_of_flight(field) => takes_input,
            Action(action) => {
                let blurs = action.feature() == Some(crate::games::endfield::native_camera::CameraFeature::Dof);
                !blurs && action != CameraAction::Freeze
            }
            Enabled | PadToggle | Follow | Fov | MoveSpeed | TurnSpeed | RollSpeed | Path | PathSegment | PathLoop
            | PathEase | PathMode | PathSubjectDistance | PathTargetFov | Pad(_) => true,
            // Without the input the mouse turns the game's camera, and this one with it.
            MouseTurn | WheelZoom => takes_input,
            field => field.is_of_importers(),
        }
    },
    default: |field| match field {
        CameraField::Action(action) => default_key(action).into(),
        CameraField::TurnSpeed => 90.0.into(),
        field => field.default_value(),
    },
    parse: |field, value| match field {
        CameraField::MoveSpeed => value.between(0.001, 1000.),
        CameraField::TurnSpeed | CameraField::RollSpeed => value.between(0., 720.),
        CameraField::MouseTurn => value.between(0., 10.),
        CameraField::WheelZoom => value.between(1., 10.),
        CameraField::Fov => value.one_of(&["off"]).or_else(|| value.between(10., 150.)),
        field => field.parse(value),
    },
    key: |_, key| (key == "off" || is_key(key)).then(|| key.to_owned()),
    needs_file: true,
    load,
    save,
    texts: "desktop.engine.camera",
    beside: |_| None,
    names: (label, loader_hotkeys::label_of),
};

/// What players call an action.
pub fn label(action: CameraAction) -> String {
    let own = format!("desktop.engine.camera.keys.{}", action.name());
    if i18n::exists(&own) { t!(own) } else { t!(format!("settings.efmrKeys.camera.{}", action.name())) }
}

/// The game hears every key as well, so these stay clear of its own.
pub const fn default_key(action: CameraAction) -> &'static str {
    use CameraAction::*;
    match action {
        Forward => "numpad8",
        Back => "numpad5",
        Left => "numpad4",
        Right => "numpad6",
        Up => "numpad9",
        Down => "numpad7",
        RollLeft => "numpad1",
        RollRight => "numpad3",
        TurnLeft => "left",
        TurnRight => "right",
        TurnUp => "up",
        TurnDown => "down",
        ZoomIn => "add",
        ZoomOut => "subtract",
        Fast => "numpad0",
        Slow => "decimal",
        Reset => "home",
        PathAdd => "insert",
        PathPlay => "end",
        PathClear => "delete",
        Shot => "multiply",
        _ => "off",
    }
}

/// The names the engine takes, without `vk_`. F10 reloads.
fn is_key(name: &str) -> bool {
    const NAMED: &[&str] = &[
        "lbutton", "rbutton", "mbutton", "xbutton1", "xbutton2", "back", "tab", "return", "shift", "control", "alt",
        "menu", "lshift", "rshift", "lcontrol", "rcontrol", "lmenu", "rmenu", "pause", "capital", "escape", "space",
        "prior", "next", "end", "home", "left", "up", "right", "down", "insert", "delete", "multiply", "add",
        "subtract", "decimal", "divide", "numlock", "scroll", "oem_1", "oem_2", "oem_3", "oem_4", "oem_5", "oem_6",
        "oem_7", "oem_plus", "oem_minus", "oem_comma", "oem_period",
    ];
    let numbered = |prefix: &str, last: u32| (0..=last).any(|number| name == format!("{prefix}{number}"));
    let plain = name.len() == 1 && name.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit());
    plain || NAMED.contains(&name) || numbered("numpad", 9) || numbered("f", 24) && name != "f0" && name != "f10"
}

fn load(root: &Path) -> Loaded {
    let ini = match Ini::read(&root.join(FILE), DIALECT) {
        Ok(None) => return Loaded::Missing,
        Ok(Some(ini)) => ini,
        Err(_) => return Loaded::Unusable,
    };
    let sections = ini.sections();
    let [(SECTION, entries)] = &sections[..] else { return Loaded::Unusable };
    let mut known: Vec<(String, String)> = Vec::new();
    for entry in entries {
        let is_known = CameraField::from_name(entry.key).is_some_and(|field| (ENGINE.has)(field, None));
        if !(is_known || OTHERS.contains(&entry.key)) || known.iter().any(|(name, _)| name == entry.key) {
            return Loaded::Unusable;
        }
        known.push((entry.key.to_owned(), entry.value.to_owned()));
    }
    if ini.strangers().is_empty() { Loaded::Entries(known) } else { Loaded::Unusable }
}

fn save(root: &Path, changes: &[(CameraField, CameraValue)], every: &dyn Fn(CameraField) -> CameraValue) -> Result<()> {
    let _writing = writing();
    let file = root.join(FILE);
    let mut ini = match Ini::read(&file, DIALECT)? {
        Some(ini) => ini,
        None => {
            let mut ini = Ini::new(DIALECT);
            // The engine has no key of its own to turn the camera on.
            let toggle = CameraField::Action(CameraAction::Toggle);
            ini.set(SECTION, toggle.name(), &every(toggle).text());
            ini
        }
    };
    for (field, value) in changes {
        ini.set(SECTION, field.name(), &value.text());
    }
    ini.write(&file)
}

pub fn read(engine: &Engine) -> CameraSettings {
    ENGINE.settings(&engine.root, version(engine))
}

/// The keys are kept from the game while the camera flies.
pub fn takes_input(engine: &Engine) -> bool {
    read(engine).word(CameraField::TakeInput).is_some_and(|word| word != "off")
}

pub(super) fn keys(engine: &Engine) -> CameraKeys {
    ENGINE.keys(&engine.root, version(engine))
}

pub(super) fn write(engine: &Engine, changes: &[(CameraField, CameraValue)]) -> Result<()> {
    ENGINE.set(&engine.root, changes, version(engine))?;
    if version(engine).is_some() { drop_newer(&engine.root) } else { Ok(()) }
}

/// A build from before the camera took the input refuses the whole file for an entry that a newer one left there.
fn drop_newer(root: &Path) -> Result<()> {
    let _writing = writing();
    let file = root.join(FILE);
    let Some(mut ini) = Ini::read(&file, DIALECT)? else { return Ok(()) };
    let keys: Vec<String> = ini.section(SECTION).iter().map(|entry| entry.key.to_owned()).collect();
    let newer: Vec<String> = keys.into_iter().filter(|key| CameraField::from_name(key).is_some_and(is_of_flight)).collect();
    if newer.is_empty() {
        return Ok(());
    }
    newer.iter().for_each(|key| ini.remove(SECTION, key));
    ini.write(&file)
}

/// The values a pad has at first, for going back to them.
pub fn standard_pad() -> Vec<(CameraField, CameraValue)> {
    PadField::ALL.into_iter().map(|field| (CameraField::Pad(field), field.default_value().into())).collect()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{super::tests::newest, *};
    use crate::games::endfield::native_camera::CameraFeature;
    use CameraAction::{Forward, FreezePose, Hold, PathAdd, Toggle, TurnLeft};
    use CameraField::*;

    fn read(root: &std::path::Path) -> CameraSettings {
        super::read(&newest(root))
    }

    fn write(root: &std::path::Path, changes: &[(CameraField, CameraValue)]) -> Result<()> {
        super::write(&newest(root), changes)
    }

    fn text(folder: &tempfile::TempDir) -> String {
        fs::read_to_string(folder.path().join(FILE)).unwrap()
    }

    #[test]
    fn turning_it_on_makes_a_file_with_a_key_and_nothing_else() {
        let folder = tempfile::tempdir().unwrap();
        let first = read(folder.path());
        assert!(!first.exists && !first.is_on(Enabled) && first.word(Action(Toggle)) == Some("f7"));
        assert!(write(folder.path(), &[(Fov, 60.0.into())]).is_err() && !folder.path().join(FILE).exists());
        write(folder.path(), &[(Enabled, true.into())]).unwrap();
        assert_eq!(text(&folder), "[camera]\r\ntoggle=f7\r\nenabled=on\r\n");
        let changes = [(MaxTurn, 90.0.into()), (FovOffset, (-12.5).into()), (Smoothing, 0.25.into()), (MaxDistance, "off".into())];
        write(folder.path(), &changes).unwrap();
        let saved = read(folder.path());
        assert_eq!((saved.number(FovOffset), saved.number(MaxDistance), saved.word(MaxDistance)), (Some(-12.5), None, Some("off")));
        assert_eq!((saved.number(TurnSpeed), saved.number(MouseTurn), saved.get(DofFocus)), (Some(90.), Some(0.1), None));
        assert!(saved.has(CameraFeature::Shot) && !saved.has(CameraFeature::Dof) && !saved.is_on(Shot));
    }

    #[test]
    fn a_key_has_one_use_and_those_of_paths_and_shots_only_while_these_are_on() {
        let folder = tempfile::tempdir().unwrap();
        let set = |field, value: &str| write(folder.path(), &[(field, value.into())]);
        set(Enabled, "on").unwrap();
        // Free until keyframes are on, which is refused then.
        set(Action(Hold), "insert").unwrap();
        assert!(read(folder.path()).blocked(CameraFeature::Path).is_some());
        assert!(set(Path, "on").unwrap_err().to_string().contains(&label(PathAdd)));
        set(Action(Hold), "multiply").unwrap();
        set(Path, "on").unwrap();
        assert!(set(Shot, "orbit").is_err());
        set(Action(Hold), "off").unwrap();
        set(Shot, "orbit").unwrap();
        for (field, value) in [
            (Action(Toggle), "left"),
            (Action(Forward), "f10"),
            (Action(TurnLeft), "ctrl f5"),
            (ShotSpeed, "400"),
            (Smoothing, "2"),
            (Shot, "spin"),
            (Pad(PadField::PadRise), "lt"),
        ] {
            assert!(set(field, value).is_err(), "{field}={value}");
        }
        set(ShotSpeed, "-20").unwrap();
        assert_eq!(read(folder.path()).number(ShotSpeed), Some(-20.));
    }

    #[test]
    fn a_file_the_engine_refuses_is_left_alone() {
        let folder = tempfile::tempdir().unwrap();
        for broken in [
            "[camera]\ntoggle=f7\nglow=1\n",
            "[camera]\ntoggle=f7\ntoggle=f8\n",
            "[camera]\nfov=60 ; wide\n",
            "toggle=f7\n",
            "[camera]\nnonsense\n",
            "[camera]\n[camera]\n",
        ] {
            fs::write(folder.path().join(FILE), broken).unwrap();
            assert!(read(folder.path()).read_only, "{broken}");
            assert!(write(folder.path(), &[(Enabled, false.into())]).is_err() && text(&folder) == broken);
        }
        let own = "; mine\n[camera]\ntoggle = vk_f8\nmouse_turn=0.2\npath_place=view\nslow=shift\nfov = 60\n";
        fs::write(folder.path().join(FILE), own).unwrap();
        write(folder.path(), &[(Fov, 75.5.into())]).unwrap();
        assert_eq!(text(&folder), own.replace("60", "75.5"));
    }

    #[test]
    fn a_build_that_leaves_the_input_to_the_game_gets_nothing_it_refuses() {
        let folder = tempfile::tempdir().unwrap();
        let changes = [(Enabled, true.into()), (TakeInput, "keys".into()), (Shake, 0.3.into()), (Action(FreezePose), "p".into())];
        write(folder.path(), &changes).unwrap();
        write(folder.path(), &[(NoFade, "camera".into())]).unwrap();
        assert_eq!(text(&folder), "[camera]\r\ntoggle=f7\r\nenabled=on\r\ntake_input=keys\r\nshake=0.3\r\nfreeze_pose=p\r\nno_fade=camera\r\n");
        assert!(write(folder.path(), &[(NoFade, "always".into())]).is_err() && write(folder.path(), &[(Shake, 2.0.into())]).is_err());
        // No program, so nothing of it is known.
        let older = super::super::tests::engine(folder.path());
        let settings = super::read(&older);
        assert!(settings.is_on(Enabled) && settings.get(TakeInput).is_none() && settings.get(MouseTurn).is_none());
        assert!(!keys(&older).actions.contains_key(&FreezePose) && keys(&newest(folder.path())).actions.contains_key(&FreezePose));
        assert!(super::write(&older, &[(Shake, 0.5.into())]).is_err());
        super::write(&older, &[(Follow, true.into())]).unwrap();
        assert_eq!(text(&folder), "[camera]\r\ntoggle=f7\r\nenabled=on\r\nfollow=on\r\n");
    }
}
