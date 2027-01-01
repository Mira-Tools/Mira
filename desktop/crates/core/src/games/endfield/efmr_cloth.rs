//! How the game's cloth behaves on the squad: `efmr-cloth.ini` (`native/efmr/docs/cloth.md`). A rule is a section with the
//! names of the bones it is for, and a cloth goes by the first rule that fits it. EFMR drops the whole file for one
//! entry it cannot read.

use std::collections::BTreeMap;

use super::{
    efmr_motion::is_bone,
    runtime_version::{Version, at_least},
    settings_file::{FileFault, lines_of, save},
};
use crate::{
    games::{
        ini_file::{Ini, Wins},
        pak::spf::dialect,
    },
    prelude::*,
    support::js,
};

const FILE: &str = "efmr-cloth.ini";
const GENERAL: &str = "cloth";
/// The first runtime that reads the file.
pub const SINCE: Version = [1, 1, 0, 401];
const MAX_BYTES: usize = 16384;
/// What EFMR takes.
const RULES: usize = 32;

/// Something of a cloth. All but the speed are factors of what the game gives it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ClothValue {
    Stiffness,
    Damping,
    Gravity,
    Wind,
    Inertia,
    Radius,
    Limit,
    Distance,
    Weight,
    /// Metres in a second.
    MaxSpeed,
}

impl ClothValue {
    /// The order of the page.
    pub const ALL: [Self; 10] = [
        Self::Stiffness,
        Self::Damping,
        Self::Gravity,
        Self::Wind,
        Self::Inertia,
        Self::Radius,
        Self::Limit,
        Self::Distance,
        Self::Weight,
        Self::MaxSpeed,
    ];

    /// The word in the file, and of its texts below `desktop.efmr.cloth.values`.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Stiffness => "stiffness",
            Self::Damping => "damping",
            Self::Gravity => "gravity",
            Self::Wind => "wind",
            Self::Inertia => "inertia",
            Self::Radius => "radius",
            Self::Limit => "limit",
            Self::Distance => "distance",
            Self::Weight => "weight",
            Self::MaxSpeed => "max_speed",
        }
    }

    pub const fn most(self) -> f64 {
        match self {
            Self::Weight => 1.,
            Self::MaxSpeed => 20.,
            _ => 10.,
        }
    }
}

/// A rule for some cloth.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClothRule {
    /// The section, by which changes find it.
    pub name: String,
    /// Parts of names of bones. None for every cloth.
    pub bones: Vec<String>,
    /// What differs from the game.
    pub values: BTreeMap<ClothValue, f64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClothSettings {
    /// EFMR ignores the file, and nothing can be changed.
    pub fault: Option<FileFault>,
    pub enabled: bool,
    /// Only while a performance plays.
    pub motion_only: bool,
    /// The first that fits a cloth counts.
    pub rules: Vec<ClothRule>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ClothChange {
    Enabled(bool),
    MotionOnly(bool),
    /// A rule for bones of these names, or for every cloth. That one stays the last, since none behind it would count.
    Add(Vec<String>),
    Remove(String),
    #[serde(rename_all = "camelCase")]
    Bones { rule: String, bones: Vec<String> },
    /// Nothing leaves it to the game.
    #[serde(rename_all = "camelCase")]
    Value { rule: String, value: ClothValue, amount: Option<f64> },
}

/// Reads the lines as EFMR does. The error is the first that is wrong, from 1.
fn parse(lines: &[String]) -> std::result::Result<ClothSettings, usize> {
    let mut settings = ClothSettings { enabled: true, ..Default::default() };
    let (mut general, mut seen): (Option<bool>, Vec<String>) = (None, Vec::new());
    let mut has_general = false;
    for (index, line) in lines.iter().enumerate() {
        let wrong = index + 1;
        let text = line.trim_start_matches('\u{feff}').trim();
        if text.is_empty() || text.starts_with([';', '#']) {
            continue;
        }
        if let Some(rest) = text.strip_prefix('[') {
            let name = rest.strip_suffix(']').ok_or(wrong)?.trim().to_lowercase();
            let is_general = name == GENERAL;
            let known = if is_general { has_general } else { settings.rules.iter().any(|rule| rule.name == name) };
            if name.is_empty() || known || !is_general && settings.rules.len() == RULES {
                return Err(wrong);
            }
            seen.clear();
            general = Some(is_general);
            has_general |= is_general;
            if !is_general {
                settings.rules.push(ClothRule { name, ..Default::default() });
            }
            continue;
        }
        let (key, value) = text.split_once('=').ok_or(wrong)?;
        let (key, value) = (key.trim().to_lowercase(), value.trim());
        if value.is_empty() || seen.contains(&key) {
            return Err(wrong);
        }
        match (general.ok_or(wrong)?, settings.rules.last_mut()) {
            (true, _) => match (key.as_str(), value) {
                ("enabled", "on" | "off") => settings.enabled = value == "on",
                ("when", "always" | "motion") => settings.motion_only = value == "motion",
                _ => return Err(wrong),
            },
            (false, Some(rule)) if key == "bones" => {
                let bones: Vec<String> = value.split(',').map(|bone| bone.trim().to_owned()).collect();
                if !bones.iter().all(|bone| is_bone(bone)) {
                    return Err(wrong);
                }
                rule.bones = bones;
            }
            (false, Some(rule)) => {
                let kind = ClothValue::ALL.into_iter().find(|kind| kind.name() == key).ok_or(wrong)?;
                let amount = value.parse::<f64>().ok().filter(|amount| (0. ..=kind.most()).contains(amount)).ok_or(wrong)?;
                rule.values.insert(kind, amount);
            }
            (false, None) => return Err(wrong),
        }
        seen.push(key);
    }
    if has_general || !settings.rules.is_empty() { Ok(settings) } else { Err(1) }
}

fn read_file(root: &Path) -> std::result::Result<(Ini, ClothSettings), FileFault> {
    match lines_of(root, FILE, MAX_BYTES)? {
        None => Ok((Ini::new(dialect(Wins::Last)), ClothSettings { enabled: true, ..Default::default() })),
        Some(lines) => {
            let settings = parse(&lines).map_err(|line| FileFault { file: FILE, line: Some(line) })?;
            Ok((Ini::from_text(&lines.join("\n"), dialect(Wins::Last)), settings))
        }
    }
}

/// Nothing when the EFMR of `version` does not read the file.
pub fn read(root: &Path, version: Option<&str>) -> Option<ClothSettings> {
    at_least(version, SINCE).then(|| match read_file(root) {
        Ok((_, settings)) => settings,
        Err(fault) => ClothSettings { fault: Some(fault), ..Default::default() },
    })
}

/// A name no section has yet.
fn free_name(bones: &[String], rules: &[ClothRule]) -> String {
    let plain = |bone: &String| bone.chars().filter(|letter| letter.is_alphanumeric()).collect::<String>().to_lowercase();
    let base = bones.first().map(plain).filter(|name| !name.is_empty() && name != GENERAL).unwrap_or_else(|| "all".into());
    let is_free = |name: &String| rules.iter().all(|rule| rule.name != *name);
    (1..).map(|count| if count == 1 { base.clone() } else { format!("{base}{count}") }).find(is_free).unwrap_or(base)
}

pub fn write(root: &Path, change: &ClothChange) -> Result<()> {
    let invalid = || Error::msg(t!("backend.efmr.invalidValue"));
    let (mut ini, settings) = read_file(root)?;
    let has = |name: &str| settings.rules.iter().any(|rule| rule.name == name);
    let bones_of = |bones: &[String]| {
        let bones: Vec<_> = bones.iter().map(|bone| bone.trim()).filter(|bone| !bone.is_empty()).collect();
        let fits = bones.iter().all(|bone| is_bone(bone) && !bone.contains([',', '\r', '\n']));
        if fits { Ok(bones.join(",")) } else { Err(Error::msg(t!("desktop.efmr.cloth.badBones"))) }
    };
    match change {
        ClothChange::Enabled(on) => ini.set(GENERAL, "enabled", if *on { "on" } else { "off" }),
        ClothChange::MotionOnly(on) => ini.set(GENERAL, "when", if *on { "motion" } else { "always" }),
        ClothChange::Add(bones) => {
            ensure!(settings.rules.len() < RULES, t!("desktop.efmr.cloth.tooMany"));
            let list = bones_of(bones)?;
            let name = free_name(bones, &settings.rules);
            let last = settings.rules.iter().find(|rule| rule.bones.is_empty()).filter(|_| !list.is_empty());
            ini.add_section(&name, last.map(|rule| rule.name.as_str()));
            if !list.is_empty() {
                ini.set(&name, "bones", &list);
            }
        }
        ClothChange::Remove(rule) => {
            ini.remove_section(rule);
            if settings.rules.len() == 1 {
                // A file without anything would be a wrong one.
                ini.set(GENERAL, "enabled", if settings.enabled { "on" } else { "off" });
            }
        }
        ClothChange::Bones { rule, bones } => {
            ensure!(has(rule), invalid());
            match bones_of(bones)? {
                list if list.is_empty() => ini.remove(rule, "bones"),
                list => ini.set(rule, "bones", &list),
            }
        }
        ClothChange::Value { rule, value, amount } => {
            ensure!(has(rule) && amount.is_none_or(|amount| (0. ..=value.most()).contains(&amount)), invalid());
            match amount {
                Some(amount) => ini.set(rule, value.name(), &js::number((amount * 1000.).round() / 1000.)),
                None => ini.remove(rule, value.name()),
            }
        }
    }
    save(root, FILE, &ini.text(), MAX_BYTES)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    const NEW: Option<&str> = Some("1.1.0.401");

    fn words(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    fn value(rule: &str, value: ClothValue, amount: Option<f64>) -> ClothChange {
        ClothChange::Value { rule: rule.into(), value, amount }
    }

    #[test]
    fn rules_are_added_before_the_one_for_every_cloth() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let text = || fs::read_to_string(root.join(FILE)).unwrap();
        for change in [
            ClothChange::Add(Vec::new()),
            value("all", ClothValue::MaxSpeed, Some(4.)),
            ClothChange::Add(words(&["skirt", "coat "])),
            value("skirt", ClothValue::Stiffness, Some(1.5)),
            ClothChange::Add(words(&["Skirt"])),
        ] {
            write(root, &change).unwrap();
        }
        assert_eq!(
            text(),
            "[skirt]\r\nbones=skirt,coat\r\nstiffness=1.5\r\n\r\n[skirt2]\r\nbones=Skirt\r\n\r\n[all]\r\nmax_speed=4\r\n"
        );
        let settings = read(root, NEW).unwrap();
        assert_eq!(settings.rules.iter().map(|rule| rule.name.as_str()).collect::<Vec<_>>(), ["skirt", "skirt2", "all"]);
        assert!(settings.enabled && !settings.motion_only);
        for name in ["skirt", "all", "skirt2"] {
            write(root, &ClothChange::Remove(name.into())).unwrap();
        }
        assert_eq!(text().trim(), "[cloth]\r\nenabled=on");
        assert!(read(root, NEW).unwrap().fault.is_none() && read(root, Some("1.1.0.400")).is_none());
    }

    #[test]
    fn a_change_keeps_the_rest_of_the_file() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let file = "; mine\n[cloth]\nwhen = always\n\n[Skirt]\n# soft\n  wind =  2\nbones=skirt\n";
        fs::write(root.join(FILE), file).unwrap();
        write(root, &value("skirt", ClothValue::Wind, Some(0.25))).unwrap();
        write(root, &ClothChange::MotionOnly(true)).unwrap();
        write(root, &value("skirt", ClothValue::Damping, Some(2.))).unwrap();
        let text = fs::read_to_string(root.join(FILE)).unwrap();
        assert_eq!(text, "; mine\n[cloth]\nwhen = motion\n\n[Skirt]\n# soft\n  wind =  0.25\nbones=skirt\ndamping=2\n");
        write(root, &value("skirt", ClothValue::Wind, None)).unwrap();
        write(root, &ClothChange::Bones { rule: "skirt".into(), bones: Vec::new() }).unwrap();
        let settings = read(root, NEW).unwrap();
        assert_eq!((settings.motion_only, settings.rules[0].bones.len()), (true, 0));
        assert_eq!(settings.rules[0].values, BTreeMap::from([(ClothValue::Damping, 2.)]));
        assert!(write(root, &value("skirt", ClothValue::Weight, Some(1.5))).is_err());
        assert!(write(root, &value("hair", ClothValue::Wind, Some(1.))).is_err());
        assert!(write(root, &ClothChange::Add(words(&["_"]))).is_err());
    }

    #[test]
    fn a_broken_file_is_named_with_its_line_and_stays() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        for (text, line) in [
            ("[skirt]\nwind=11\n", 2),
            ("[skirt]\nweight=1.5\n", 2),
            ("[skirt]\nbones=skirt,,coat\n", 2),
            ("[skirt]\n[Skirt]\n", 2),
            ("[cloth]\nwhen=never\n", 2),
            ("wind=1\n", 1),
            ("[a]\nwind=1 ; less\n", 2),
            ("; nothing\n", 1),
        ] {
            fs::write(root.join(FILE), text).unwrap();
            assert_eq!(read(root, NEW).unwrap().fault.and_then(|fault| fault.line), Some(line), "{text}");
            assert!(write(root, &ClothChange::Enabled(false)).is_err());
            assert_eq!(fs::read_to_string(root.join(FILE)).unwrap(), text);
        }
    }
}
