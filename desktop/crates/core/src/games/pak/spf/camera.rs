//! SPF's free camera, `[camera]` of `view.ini`. It has the entries of EFMR's and a few more; the file also holds what
//! `settings` sets, and without it everything has its default.

use super::{
    key::{SpfKey, key_label, key_text},
    keys::setting_label,
    settings::{self, SpfField, SpfFile, writing},
};
use crate::{
    games::{
        endfield::native_camera::{CameraAction, CameraField, CameraProfile, CameraSettings, CameraValue, Loaded},
        ini_file::Ini,
    },
    prelude::*,
};

const SECTION: &str = "camera";

pub static SPF: CameraProfile = CameraProfile {
    has: |field, _| {
        let is_efmrs = matches!(field, CameraField::DofNear | CameraField::DofFar | CameraField::DofBand);
        !is_efmrs && !field.is_of_importers()
    },
    default: |field| match field {
        CameraField::Action(action) => default_key(action).into(),
        // A fight can press both sticks by accident.
        CameraField::PadToggle => false.into(),
        field => field.default_value(),
    },
    parse: |field, value| match (field, value) {
        (CameraField::Fov, CameraValue::Word(word)) if word.ends_with('%') => {
            let scale = word.trim_end_matches('%').trim().parse::<f64>().ok()?;
            (50.0..=200.).contains(&scale).then(|| value.clone())
        }
        (CameraField::Action(_), CameraValue::Word(key)) => Some(internal(key).as_str().into()),
        _ => field.parse(value),
    },
    key: |action, key| {
        let key = match key {
            "off" => return Some("off".into()),
            key => SpfKey::parse(key)?,
        };
        // In flight every key works by itself, and the others would fire with each Shift or Ctrl.
        let fits = if is_for_flight(action) { !key.has_modifier() } else { !key.is_modifier() };
        (fits && key.chord().is_some()).then(|| key.to_string())
    },
    needs_file: false,
    load,
    save,
    texts: "desktop.spf.camera",
    beside: |root| {
        let key = settings::read(root).key(SpfField::HudKey)?;
        Some((setting_label(SpfField::HudKey), key.to_string()))
    },
    names: (label, key_label),
};

/// It works while the camera flies, on a key without others.
pub const fn is_for_flight(action: CameraAction) -> bool {
    !matches!(action, CameraAction::Toggle | CameraAction::Hold | CameraAction::Freeze)
}

/// It moves the camera, beside whatever a Mod does on the same key.
pub(super) const fn steers(action: CameraAction) -> bool {
    is_for_flight(action) && action.feature().is_none() && !matches!(action, CameraAction::Reset)
}

/// What players call an action.
pub fn label(action: CameraAction) -> String {
    match action {
        CameraAction::Freeze => t!("desktop.spf.camera.freeze"),
        action => t!(format!("settings.efmrKeys.camera.{}", action.name())),
    }
}

const fn default_key(action: CameraAction) -> &'static str {
    match action {
        CameraAction::Forward => "W",
        CameraAction::Back => "S",
        CameraAction::Left => "A",
        CameraAction::Right => "D",
        CameraAction::Up => "Space",
        CameraAction::Down => "Ctrl",
        CameraAction::RollLeft => "Q",
        CameraAction::RollRight => "E",
        CameraAction::Fast => "Shift",
        CameraAction::Reset => "Home",
        CameraAction::Hold => "F6",
        CameraAction::Toggle => "F7",
        CameraAction::FocusCloser => "PageUp",
        CameraAction::FocusFarther => "PageDown",
        CameraAction::PathAdd => "Insert",
        CameraAction::PathPlay => "End",
        CameraAction::PathClear => "Delete",
        // The rest it does not have.
        _ => "off",
    }
}

/// A key of the file the way both cameras hold it: one spelling, and `off` for none.
fn internal(text: &str) -> String {
    match text {
        "off" => "off".into(),
        text => SpfKey::parse(text).map_or_else(|| "off".into(), |key| key.to_string()),
    }
}

fn load(root: &Path) -> Loaded {
    let ini = match SpfFile::View.read(root) {
        Ok(None) => return Loaded::Missing,
        Ok(Some(ini)) => ini,
        Err(_) => return Loaded::Unusable,
    };
    let names: Vec<String> = ini.section(SECTION).iter().map(|entry| entry.key.to_ascii_lowercase()).collect();
    let mut entries: Vec<(String, String)> = Vec::new();
    for name in names {
        let is_new = !entries.iter().any(|known| known.0 == name);
        if let Some(value) = ini.get(SECTION, &name).filter(|_| is_new) {
            let is_key = matches!(CameraField::from_name(&name), Some(CameraField::Action(_)));
            let value = if is_key { internal(value) } else { value.to_ascii_lowercase() };
            entries.push((name, value));
        }
    }
    Loaded::Entries(entries)
}

fn save(root: &Path, changes: &[(CameraField, CameraValue)], _: &dyn Fn(CameraField) -> CameraValue) -> Result<()> {
    let _writing = writing();
    let mut ini = SpfFile::View.read(root)?.unwrap_or_else(|| Ini::new(SpfFile::View.dialect()));
    for (field, value) in changes {
        let text = match (field, value) {
            (CameraField::Action(_), CameraValue::Word(key)) if key == "off" => key_text(None),
            _ => value.text(),
        };
        ini.set(SECTION, field.name(), &text);
    }
    ini.write(&root.join(SpfFile::View.name()))
}

pub fn read(root: &Path) -> CameraSettings {
    SPF.settings(root, None)
}

pub(super) fn write(root: &Path, changes: &[(CameraField, CameraValue)]) -> Result<()> {
    SPF.set(root, changes, None)
}

/// The player set something of it and left it on.
pub(super) fn is_set_up(root: &Path) -> bool {
    matches!(load(root), Loaded::Entries(entries) if !entries.is_empty()) && read(root).is_on(CameraField::Enabled)
}

/// The key an action has at first.
pub fn standard_key(action: CameraAction) -> &'static str {
    default_key(action)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::games::endfield::{efmr_camera_pad::PadField, native_camera::CameraFeature};
    use CameraAction::*;
    use CameraField::{Action, Dof, DofAperture, DofFar, Enabled, Fov, MoveSpeed, Pad, Path as Track, Smooth};

    fn text(folder: &tempfile::TempDir) -> String {
        fs::read_to_string(folder.path().join("view.ini")).unwrap()
    }

    #[test]
    fn it_can_be_set_without_a_file_and_leaves_the_other_sections_alone() {
        let folder = tempfile::tempdir().unwrap();
        let first = read(folder.path());
        assert!(first.exists && first.is_on(Enabled) && first.has(CameraFeature::Dolly));
        assert_eq!((first.word(Action(Toggle)), first.word(Action(Hold))), (Some("F7"), Some("F6")));
        assert_eq!((first.number(DofAperture), first.get(DofFar)), (Some(2.8), None));
        write(folder.path(), &[(MoveSpeed, 5.0.into())]).unwrap();
        assert_eq!(text(&folder), "[camera]\r\nmove_speed=5\r\n");
        fs::write(folder.path().join("view.ini"), "; mine\n[hud]\nhide_key=F9\n\n[camera]\ntoggle=vk_77\nmove_speed=4\n[picture]\nbloom=off\n").unwrap();
        write(folder.path(), &[(Action(Toggle), "off".into()), (Smooth, 0.0.into()), (Fov, "120%".into())]).unwrap();
        assert_eq!(
            text(&folder),
            "; mine\n[hud]\nhide_key=F9\n\n[camera]\ntoggle=none\nmove_speed=4\nsmooth=0\nfov=120%\n[picture]\nbloom=off\n"
        );
        let saved = read(folder.path());
        assert_eq!((saved.word(Action(Toggle)), saved.word(Fov), saved.number(Smooth)), (Some("off"), Some("120%"), Some(0.)));
    }

    #[test]
    fn keys_have_one_owner_and_flying_takes_them_alone() {
        let folder = tempfile::tempdir().unwrap();
        let set = |field, value: &str| write(folder.path(), &[(field, value.into())]);
        set(Action(Toggle), "Ctrl+F7").unwrap();
        set(Action(Freeze), "Mouse4").unwrap_err();
        set(Action(Freeze), "F8").unwrap();
        assert_eq!(read(folder.path()).word(Action(Freeze)), Some("F8"));
        set(Action(Fast), "Alt").unwrap();
        for (field, value) in [
            (Action(Forward), "Ctrl+I"),
            (Action(PathAdd), "Ctrl+I"),
            (Action(Toggle), "Shift"),
            (Action(Hold), "F8"),
            (Action(Left), "D"),
            (Fov, "250%"),
            (Fov, "9"),
            (DofFar, "3"),
            (Pad(PadField::PadRise), "lt"),
        ] {
            assert!(set(field, value).is_err(), "{field}={value}");
        }
        assert_eq!(text(&folder), "[camera]\r\ntoggle=Ctrl+F7\r\nfreeze=F8\r\nfast=Alt\r\n");
        // Keyframes are off, so their keys take nothing until they are turned on.
        set(Action(Freeze), "Insert").unwrap();
        let refused = set(Track, "on").unwrap_err().to_string();
        assert!(refused.contains("Insert") && read(folder.path()).blocked(CameraFeature::Path).is_some());
        set(Dof, "on").unwrap();
        // SPF refuses the file when the interface has a key of the camera.
        fs::write(folder.path().join("view.ini"), "[hud]\nhide_key=pageup\n").unwrap();
        assert!(read(folder.path()).blocked(CameraFeature::Dof).is_some() && set(Dof, "on").is_err());
        assert!(set(Action(Reset), "PgUp").is_err());
    }

    #[test]
    fn a_file_with_unknown_values_is_only_shown_as_protected() {
        let folder = tempfile::tempdir().unwrap();
        fs::write(folder.path().join("view.ini"), "[camera]\nfov=wide\n").unwrap();
        assert!(read(folder.path()).read_only);
        assert!(write(folder.path(), &[(Enabled, false.into())]).is_err());
        fs::write(folder.path().join("view.ini"), "[camera]\nnew_thing=1\nFOV = 60 ; mine\n").unwrap();
        write(folder.path(), &[(Fov, 75.0.into())]).unwrap();
        assert_eq!(text(&folder), "[camera]\nnew_thing=1\nFOV = 75 ; mine\n");
    }
}
