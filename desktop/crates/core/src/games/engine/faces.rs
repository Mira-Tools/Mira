//! Which shape key of a face shows which expression of a motion, `MMD\faces.ini`. The game numbers the keys of every
//! face in its own way and names none, so the player tries them and writes them down here.

use std::collections::BTreeMap;

use super::settings::{TEXTS, writing};
use crate::{
    games::ini_file::{Dialect, Ini, Wins},
    prelude::*,
    support::js,
};

const FILE: &str = "faces.ini";
const DIALECT: Dialect = Dialect { wins: Wins::Last, trailing_comments: false, max_bytes: 1 << 20, texts: TEXTS };
pub const MOST_KEYS: u32 = 128;
const MOST_WEIGHT: f64 = 10.;

/// The expressions nearly every motion has, in the order they are best tried in.
pub const COMMON: [&str; 16] = [
    "あ", "い", "う", "え", "お", "まばたき", "笑い", "ウィンク", "ウィンク右", "にこり", "怒り", "困る", "真面目", "上", "下", "びっくり",
];

/// A shape key and how strongly it takes part.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct FaceKey {
    pub number: u32,
    pub weight: f64,
}

/// The expressions of a face by the name motions have for them. One without keys is never shown, and not guessed either.
pub type Expressions = BTreeMap<String, Vec<FaceKey>>;

/// What is written down for an expression.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FaceMark {
    /// These shape keys show it.
    Keys(Vec<FaceKey>),
    /// It is left out, which only a build that guesses understands.
    Never,
    /// Nothing, so it is guessed where the build can.
    Forget,
}

const NEVER: &str = "off";

fn parse(text: &str) -> Vec<FaceKey> {
    let keys = text.split(',').filter_map(|item| {
        let mut words = item.split_whitespace();
        let number = words.next()?.parse().ok().filter(|number| *number < MOST_KEYS)?;
        let weight = words.next().map_or(Some(1.), |weight| weight.parse().ok())?;
        (words.next().is_none() && f64::abs(weight) <= MOST_WEIGHT).then_some(FaceKey { number, weight })
    });
    keys.collect()
}

fn text(keys: &[FaceKey]) -> String {
    let item = |key: &FaceKey| match key.weight {
        1. => key.number.to_string(),
        weight => format!("{} {}", key.number, js::number((weight * 100.).round() / 100.)),
    };
    keys.iter().map(item).collect::<Vec<_>>().join(", ")
}

/// The name of a face in a section, `[face 0123456789abcdef]`.
fn face_of(section: &str) -> Option<String> {
    let name = section.strip_prefix("face ")?.trim();
    (name.len() <= 16 && u64::from_str_radix(name, 16).is_ok_and(|face| face != 0)).then(|| format!("{:0>16}", name.to_ascii_lowercase()))
}

/// Every face with what is written down for it.
pub fn read(works: &Path) -> Result<BTreeMap<String, Expressions>> {
    let Some(ini) = Ini::read(&works.join(FILE), DIALECT)? else { return Ok(BTreeMap::new()) };
    let mut faces: BTreeMap<String, Expressions> = BTreeMap::new();
    for (section, entries) in ini.sections() {
        let Some(face) = face_of(section) else { continue };
        let own = faces.entry(face).or_default();
        for entry in entries {
            let keys = parse(entry.value);
            if !keys.is_empty() || entry.value == NEVER {
                own.entry(entry.key.to_owned()).or_default().extend(keys);
            }
        }
    }
    Ok(faces)
}

/// Writes down what shows an expression.
pub(crate) fn set(works: &Path, face: &str, expression: &str, mark: &FaceMark) -> Result<()> {
    let expression = expression.trim();
    let keys: &[FaceKey] = if let FaceMark::Keys(keys) = mark { keys } else { &[] };
    let value = match mark {
        FaceMark::Keys(keys) if !keys.is_empty() => Some(text(keys)),
        FaceMark::Never => Some(NEVER.to_owned()),
        _ => None,
    };
    let is_name = !expression.is_empty() && !expression.contains(['\r', '\n', '=', '[', ';', '#']);
    let fits = keys.iter().all(|key| key.number < MOST_KEYS && key.weight.abs() <= MOST_WEIGHT);
    let face = face_of(&format!("face {face}")).filter(|_| is_name && fits);
    let face = face.with_context(|| t!("desktop.engine.file.invalidValue"))?;
    let _writing = writing();
    std::fs::create_dir_all(works)?;
    let file = works.join(FILE);
    let mut ini = match Ini::read(&file, DIALECT)? {
        Some(ini) => ini,
        None if value.is_none() => return Ok(()),
        None => Ini::new(DIALECT),
    };
    let known = ini.sections().iter().map(|(name, _)| (*name).to_owned()).find(|name| face_of(name).as_ref() == Some(&face));
    let section = known.unwrap_or_else(|| format!("face {face}"));
    match value {
        Some(value) => ini.set(&section, expression, &value),
        None => ini.remove(&section, expression),
    }
    ini.write(&file)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn expressions_are_written_down_for_their_face() {
        let folder = tempfile::tempdir().unwrap();
        let text = || fs::read_to_string(folder.path().join(FILE)).unwrap();
        let key = |number, weight| FaceKey { number, weight };
        let set = |face: &str, name: &str, mark: FaceMark| super::set(folder.path(), face, name, &mark);
        set("00000000000000AB", "あ", FaceMark::Keys(vec![key(12, 1.)])).unwrap();
        set("ab", "まばたき", FaceMark::Keys(vec![key(3, 1.), key(4, 0.8)])).unwrap();
        assert_eq!(text(), "[face 00000000000000ab]\r\nあ=12\r\nまばたき=3, 4 0.8\r\n");
        let faces = read(folder.path()).unwrap();
        assert_eq!(faces["00000000000000ab"]["まばたき"], [key(3, 1.), key(4, 0.8)]);
        set("ab", "あ", FaceMark::Never).unwrap();
        assert_eq!(text(), "[face 00000000000000ab]\r\nあ=off\r\nまばたき=3, 4 0.8\r\n");
        assert!(read(folder.path()).unwrap()["00000000000000ab"]["あ"].is_empty());
        set("ab", "あ", FaceMark::Forget).unwrap();
        assert_eq!(text(), "[face 00000000000000ab]\r\nまばたき=3, 4 0.8\r\n");
        for (face, name, number) in [("ab", "a=b", 1), ("ab", " ", 1), ("xyz", "あ", 1), ("0", "あ", 1), ("ab", "あ", 128)] {
            assert!(set(face, name, FaceMark::Keys(vec![key(number, 1.)])).is_err(), "{face} {name} {number}");
        }
    }

    #[test]
    fn what_cannot_be_read_is_passed_over() {
        let folder = tempfile::tempdir().unwrap();
        fs::write(folder.path().join(FILE), "[face xyz]\nあ=1\n[face 1f]\nあ = 200, 7 0.5, 8 x, 9\n").unwrap();
        let faces = read(folder.path()).unwrap();
        let numbers: Vec<_> = faces["000000000000001f"]["あ"].iter().map(|key| key.number).collect();
        assert_eq!((faces.len(), numbers), (1, vec![7, 9]));
    }
}
