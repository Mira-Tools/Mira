//! Which language the recordings of a Mod are heard in.
//!
//! The game keeps the voices of each language in a folder of its own, and the user downloads the
//! languages one by one. Recordings made for one that is not there are heard in those that are,
//! unless the user chose others for a Mod. The tools follow the same rule when they build.

use std::{
    collections::{BTreeMap, HashSet},
    fs,
    sync::{Arc, Mutex, PoisonError},
    time::SystemTime,
};

use super::{resource_groups::logical_key, service};
use crate::{mods::store, prelude::*};

const PLACE: &str = "audio/sound_beta_2/";
const CHOICE: &str = "arknightsVoiceFolders";

/// The language folder and the file name of a bundle of voices.
pub fn split(bundle: &str) -> Option<(&str, &str)> {
    let (folder, file) = bundle.strip_prefix(PLACE)?.split_once('/')?;
    (folder.starts_with("voice") && !file.contains('/')).then_some((folder, file))
}

/// The bundle and those of the other languages that go with it.
pub fn in_any_language(bundle: &str) -> Vec<String> {
    const FOLDERS: [&str; 5] = ["voice", "voice_cn", "voice_en", "voice_kr", "voice_custom"];
    match split(bundle) {
        Some((_, file)) => FOLDERS.iter().map(|folder| format!("{PLACE}{folder}/{file}")).collect(),
        None => vec![bundle.to_owned()],
    }
}

/// What a language folder is called.
pub fn language(folder: &str) -> String {
    let known = ["voice", "voice_cn", "voice_en", "voice_kr", "topolect"];
    t!(&format!("arknights.preview.languages.{}", if known.contains(&folder) { folder } else { "voice_custom" }))
}

/// The languages on this computer with the bundles each has.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Languages(pub BTreeMap<String, HashSet<String>>);

impl Languages {
    fn read(folders: &[PathBuf]) -> Self {
        let mut found = Self::default();
        for folder in folders {
            let name = folder.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
            let files = fs::read_dir(folder).into_iter().flatten().flatten();
            let files = files.filter_map(|file| {
                let key = logical_key(&format!("{PLACE}{name}/{}", file.file_name().to_string_lossy()))?;
                Some(key.rsplit('/').next()?.to_owned())
            });
            let files: Vec<String> = files.collect();
            found.0.entry(name).or_default().extend(files);
        }
        found.0.retain(|_, files| !files.is_empty());
        found
    }

    /// The folders that have recordings of this name.
    pub fn of(&self, file: &str) -> Vec<&str> {
        self.0.iter().filter(|(_, files)| files.contains(file)).map(|(folder, _)| folder.as_str()).collect()
    }

    /// The bundles in which recordings made for `bundle` are heard. `chosen` are the folders the
    /// user wants for the Mod. Everything else, and what the game has in no language, stays.
    pub fn heard(&self, bundle: &str, chosen: Option<&[String]>) -> Vec<String> {
        let own = || vec![bundle.to_owned()];
        let Some((folder, file)) = split(bundle) else { return own() };
        let there = self.of(file);
        let wanted = |name: &&str| chosen.is_some_and(|chosen| chosen.iter().any(|own| own == name));
        let folders: Vec<&str> = match chosen {
            Some(_) => there.iter().copied().filter(wanted).collect(),
            None if there.contains(&folder) => return own(),
            None => there,
        };
        if folders.is_empty() { own() } else { folders.into_iter().map(|folder| format!("{PLACE}{folder}/{file}")).collect() }
    }

    /// Whether recordings of both bundles can end up in one language. See also [`meet`].
    fn meet(&self, left: &str, right: &str) -> bool {
        let others = self.heard(right, None);
        left == right || (split(left).is_some() && self.heard(left, None).iter().any(|own| others.contains(own)))
    }
}

/// The languages of the game as it is now. The folders are listed again when one changed.
pub fn installed() -> Arc<Languages> {
    type Known = (Vec<(PathBuf, Option<SystemTime>)>, Arc<Languages>);
    static KNOWN: Mutex<Option<Known>> = Mutex::new(None);
    let Some(game) = service::paths().game else { return Arc::default() };
    let data = game.with_file_name("Arknights_Data");
    let roots = ["PersistentData/Bundles", "StreamingAssets/AB/Windows"].map(|root| data.join(root).join(PLACE));
    let mut folders = Vec::new();
    for root in roots {
        let children = fs::read_dir(root).into_iter().flatten().flatten().map(|entry| entry.path());
        folders.extend(children.filter(|path| {
            path.file_name().is_some_and(|name| name.to_string_lossy().to_lowercase().starts_with("voice"))
        }));
    }
    let stamps: Vec<_> = folders.iter().map(|folder| (folder.clone(), fs::metadata(folder).and_then(|stat| stat.modified()).ok())).collect();
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, languages)) = known.as_ref().filter(|(of, _)| *of == stamps) {
        return languages.clone();
    }
    let languages = Arc::new(Languages::read(&folders));
    *known = Some((stamps, languages.clone()));
    languages
}

/// Whether files for both bundles can end up in the same one. Only for recordings of two languages
/// is the game asked: this is called for every two Mods of an operator, thousands of times.
pub fn meet(left: &str, right: &str) -> bool {
    left == right || (split(left).is_some() && split(right).is_some() && installed().meet(left, right))
}

/// The folders the user chose for a version, nothing for the usual rule.
pub fn chosen(folder: &Path) -> Option<Vec<String>> {
    store::json(&store::owner(folder), CHOICE)
}

/// Keeps the user's choice, or forgets it.
pub fn choose(folder: &Path, folders: Option<&[String]>) -> Result<()> {
    let owner = store::owner(folder);
    match folders.filter(|folders| !folders.is_empty()) {
        Some(folders) => store::set_json(&owner, CHOICE, &folders),
        None => store::set(&owner, CHOICE, None::<&str>),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recordings_are_heard_in_the_languages_that_are_there() {
        let folder = tempfile::tempdir().unwrap();
        let folders = [("voice", "char_2_a.3f2a1b.ab"), ("voice_custom", "char_2_a.ab"), ("voice_custom", "char_3_b.ab")].map(|(name, file)| {
            let path = folder.path().join(name);
            fs::create_dir_all(&path).unwrap();
            fs::write(path.join(file), "").unwrap();
            path
        });
        let languages = Languages::read(&folders[..2]);
        let bundle = |folder: &str, name: &str| format!("{PLACE}{folder}/{name}.ab");
        let (own, other) = (bundle("voice_cn", "char_2_a"), bundle("voice_cn", "char_9_z"));
        assert_eq!(languages.heard(&own, None), [bundle("voice", "char_2_a"), bundle("voice_custom", "char_2_a")]);
        assert_eq!(languages.heard(&own, Some(&["voice_custom".into()])), [bundle("voice_custom", "char_2_a")]);
        assert_eq!(languages.heard(&bundle("voice", "char_2_a"), None), [bundle("voice", "char_2_a")]);
        assert_eq!((languages.heard(&other, None), languages.heard("chararts/a.ab", None)), (vec![other.clone()], vec!["chararts/a.ab".into()]));
        assert!(languages.meet(&own, &bundle("voice", "char_2_a")) && !languages.meet(&own, &bundle("voice_cn", "char_3_b")));
    }
}
