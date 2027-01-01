//! What builds take of the enabled Mods: every file with what it replaces, read from the library
//! itself. A Mod that cannot be read stands aside with its reason and holds up nobody else.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io,
    sync::{Arc, Mutex, PoisonError},
    thread,
};

use sha2::{Digest, Sha256};

use super::{
    GAME,
    files::{self, Inspection, LinkChecks, ObjectRef},
    stat::{self, Stat},
    voices,
};
use crate::{
    mods::store,
    prelude::*,
    support::{collate, js},
};

const MOD_IDS: &str = "deployment-ids-v1";

/// An enabled Mod.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModEntry {
    pub path: PathBuf,
    /// `character/Mod`.
    pub name: String,
}

/// The names Mods have in builds and patches. Early versions made them from absolute paths; those
/// are remembered, so that a game started then can still be told what to drop.
pub(super) struct ModIds<'a> {
    library: &'a Path,
    aliases: HashMap<String, String>,
}

impl<'a> ModIds<'a> {
    pub fn load(library: &'a Path) -> Self {
        let mut aliases: HashMap<String, String> = store::json(GAME, MOD_IDS).unwrap_or_default();
        aliases.retain(|_, id| id.len() == 20 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
        Self { library, aliases }
    }

    /// The same for a version whether it is switched on or off.
    pub fn of(&self, directory: &Path) -> String {
        let name = files::file_name(directory);
        let plain = directory.with_file_name(files::strip_disabled(&name));
        let key = files::slashed(&files::relative(&plain, self.library));
        self.aliases.get(&key).cloned().unwrap_or_else(|| {
            let mut id = store::digest(key.as_bytes());
            id.truncate(20);
            id
        })
    }
}

/// A file of a Mod and what it replaces.
#[derive(Clone, Debug, PartialEq)]
pub struct Resource {
    /// Below the Mod, with slashes.
    pub file: String,
    /// Empty when nothing says which bundle the file is for.
    pub bundle: String,
    /// The bundle the file says, for recordings that are heard in other languages than theirs.
    spoken: Option<String>,
    pub target: String,
    pub object: Option<ObjectRef>,
    pub appearance_aliases: Vec<String>,
    /// What the file competes for with other Mods.
    key: String,
}

/// What an enabled Mod gives to builds.
#[derive(Clone, Debug)]
pub struct Supply {
    pub entry: ModEntry,
    pub id: String,
    /// Its folder below the library, with slashes.
    folder: String,
    /// A recording is there once for each language it is heard in.
    pub resources: Vec<Resource>,
    /// The languages the user chose for the recordings.
    voice_folders: Option<Vec<String>>,
    assets: Map<String, Value>,
    /// What it gives to each bundle, as a digest of names, sizes and times. The empty name stands
    /// for the files without a bundle.
    pub shares: BTreeMap<String, String>,
}

impl Supply {
    fn new(entry: ModEntry, id: String, library: &Path, found: &Inspection) -> Self {
        let speaks = found.identities.iter().any(|identity| voices::split(&identity.bundle).is_some());
        let voice_folders = if speaks { voices::chosen(&entry.path) } else { None };
        let languages = if speaks { voices::installed() } else { Arc::default() };
        let heard = found.identities.iter().zip(&found.resources).flat_map(|(identity, file)| {
            let bundles = languages.heard(&identity.bundle, voice_folders.as_deref());
            bundles.into_iter().map(move |bundle| (identity, file, bundle))
        });
        let mut digests: BTreeMap<String, Sha256> = BTreeMap::new();
        let resources = heard.map(|(identity, file, bundle)| {
            let row = Resource {
                file: files::slashed(&file.relative),
                spoken: (bundle != identity.bundle).then(|| identity.bundle.clone()),
                bundle,
                target: identity.target.clone(),
                object: identity.object.clone(),
                appearance_aliases: identity.appearance_aliases.clone(),
                key: identity.key.clone(),
            };
            let digest = digests.entry(row.bundle.clone()).or_default();
            let object = row.object.as_ref().map_or("", |object| &object.path_id);
            let text =
                format!("{}\0{}\0{object}\0{}\0{}\0{}\n", row.file, row.target, file.size, file.modified, file.changed);
            digest.update(text);
            row
        });
        let resources: Vec<_> = resources.collect();
        let mut shares = BTreeMap::new();
        for (bundle, digest) in digests {
            shares.insert(bundle, files::hexadecimal(&digest.finalize()[..16]));
        }
        Self {
            folder: files::slashed(&files::relative(&entry.path, library)),
            assets: files::remembered_assets(&found.manifests),
            entry,
            id,
            resources,
            voice_folders,
            shares,
        }
    }

    /// The Mod as a request names it, with the resources `wanted` picks. Nothing when it has none.
    pub fn row(&self, wanted: impl Fn(&Resource) -> bool) -> Option<Value> {
        // The tools find the languages of a recording themselves, by the same rule.
        let mut told = HashSet::new();
        let mut rows = Vec::new();
        for resource in self.resources.iter().filter(|resource| wanted(resource)) {
            if voices::split(&resource.bundle).is_none() || told.insert(&resource.file) {
                rows.push(resource.row());
            }
        }
        (!rows.is_empty()).then(|| {
            let mut row = json!({ "id": self.id, "folder": self.folder, "resources": rows });
            if let Some(folders) = &self.voice_folders {
                row["voiceFolders"] = json!(folders);
            }
            if !self.assets.is_empty() {
                row["assets"] = self.assets.clone().into();
            }
            row
        })
    }
}

impl Resource {
    /// A recording that is heard in another language than its own. The game has its bundle.
    pub fn is_translated(&self) -> bool {
        self.spoken.is_some()
    }

    fn row(&self) -> Value {
        let mut row = json!({ "file": self.file, "target": self.target });
        let bundle = self.spoken.as_ref().unwrap_or(&self.bundle);
        if !bundle.is_empty() {
            row["bundle"] = bundle.as_str().into();
        }
        if let Some(object) = &self.object {
            row["pathId"] = object.path_id.as_str().into();
            row["type"] = object.kind.as_str().into();
            if !object.name.is_empty() {
                row["name"] = object.name.as_str().into();
            }
        }
        row
    }
}

/// An enabled Mod that cannot be built from.
#[derive(Clone, Debug)]
pub struct Refused {
    pub entry: ModEntry,
    pub id: String,
    pub code: Option<&'static str>,
    pub reason: String,
}

/// Two files of different content for one resource, by the names a build gives them.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Rival {
    pub file: String,
    pub sha256: String,
}

#[derive(Clone, Debug, Default)]
pub struct Plan {
    /// In the order they are laid over each other.
    pub mods: Vec<Arc<Supply>>,
    pub refused: Vec<Refused>,
    pub rivals: Vec<[Rival; 2]>,
}

impl Plan {
    /// What a build made from this is known by. Nothing of it is read again to compare.
    pub fn fingerprint(&self) -> String {
        let mods: Vec<_> = self.mods.iter().map(|supply| (&supply.id, &supply.shares)).collect();
        store::digest(js::stringify(&(mods, &self.rivals)).as_bytes())
    }

    /// What every bundle is made of.
    pub fn bundles(&self) -> HashMap<&str, String> {
        let mut found: HashMap<&str, Sha256> = HashMap::new();
        for supply in &self.mods {
            for (bundle, share) in supply.shares.iter().filter(|(bundle, _)| !bundle.is_empty()) {
                found.entry(bundle).or_default().update(format!("{}\0{share}\n", supply.id));
            }
        }
        found.into_iter().map(|(bundle, digest)| (bundle, files::hexadecimal(&digest.finalize()[..16]))).collect()
    }

    /// The fields of a request that say what to build from.
    pub fn request(&self, library: &Path) -> Value {
        let mods: Vec<_> = self.mods.iter().filter_map(|supply| supply.row(|_| true)).collect();
        json!({ "library": library, "mods": mods, "approvedPairs": self.rivals })
    }

    pub fn supply(&self, id: &str) -> Option<&Arc<Supply>> {
        self.mods.iter().find(|supply| supply.id == id)
    }
}

/// The hash of a resource, kept while Windows says that the file is the same.
fn digest(file: &Path) -> io::Result<String> {
    static KNOWN: Mutex<Option<HashMap<PathBuf, (Stat, String)>>> = Mutex::new(None);
    let known = || KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    let now = stat::existing(file)?;
    if let Some((_, hash)) = known().get_or_insert_default().get(file).filter(|(stat, _)| *stat == now) {
        return Ok(hash.clone());
    }
    let hash = files::file_digest(file)?;
    let mut known = known();
    let known = known.get_or_insert_default();
    if known.len() > 10000 {
        known.clear();
    }
    known.insert(file.to_path_buf(), (now, hash.clone()));
    Ok(hash)
}

/// Threads for work on many Mods at once.
pub(super) fn threads() -> usize {
    thread::available_parallelism().map_or(4, usize::from).min(12)
}

/// Reads the enabled Mods, apart from those `known` holds already.
pub fn read(library: &Path, entries: Vec<ModEntry>, known: Option<&Plan>) -> Result<Plan> {
    let ids = ModIds::load(library);
    let known: HashMap<&Path, &Arc<Supply>> =
        known.into_iter().flat_map(|plan| &plan.mods).map(|supply| (supply.entry.path.as_path(), supply)).collect();
    let checks = LinkChecks::default();
    let work = entries.into_iter().map(|entry| {
        let (ids, known, checks) = (&ids, &known, &checks);
        move || match known.get(entry.path.as_path()) {
            Some(supply) if supply.entry == entry => Ok(Arc::clone(supply)),
            _ => {
                let id = ids.of(&entry.path);
                match files::assert_loadable(&entry.path, Some(checks)) {
                    Ok(found) => Ok(Arc::new(Supply::new(entry, id, library, &found))),
                    Err(error) => Err(Refused { id, code: error_code(&error), reason: format!("{error:#}"), entry }),
                }
            }
        }
    });
    let mut plan = Plan::default();
    for found in task::parallel(work.collect(), threads()) {
        match found {
            Ok(supply) => plan.mods.push(supply),
            Err(refused) => plan.refused.push(refused),
        }
    }
    plan.rivals = rivals(&plan.mods)?;
    Ok(plan)
}

/// Overlapping targets are normally resolved when a version is switched on. What is left is told
/// to the builder with its content.
fn rivals(mods: &[Arc<Supply>]) -> Result<Vec<[Rival; 2]>> {
    let mut found = Vec::new();
    let mut keys: HashMap<&str, Vec<(&Supply, &Resource)>> = HashMap::new();
    for supply in mods {
        for resource in supply.resources.iter().filter(|resource| !files::is_values(&resource.target)) {
            let others = keys.entry(&resource.key).or_default();
            for (owner, other) in others.iter() {
                let apart = !resource.bundle.is_empty() && !other.bundle.is_empty() && resource.bundle != other.bundle;
                if apart || owner.id == supply.id {
                    continue;
                }
                let rival = |owner: &Supply, resource: &Resource| -> Result<Rival> {
                    let sha256 = digest(&files::join(&owner.entry.path, &resource.file))?;
                    Ok(Rival { file: format!("{}/{}", owner.id, resource.file), sha256 })
                };
                let pair = [rival(owner, other)?, rival(supply, resource)?];
                if pair[0].sha256 != pair[1].sha256 {
                    found.push(pair);
                }
            }
            others.push((supply, resource));
        }
    }
    Ok(found)
}

pub fn in_order(mut entries: Vec<ModEntry>) -> Vec<ModEntry> {
    entries.sort_by(|left, right| collate::compare(&left.name, &right.name));
    entries
}

/// `new Date().toISOString()`.
pub(super) fn now() -> String {
    chrono::Utc::now().format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const PICTURE: &str = "illust_char_4215_buddy_mh#2.png";
    const BUNDLE: &str = "skinpack/char_4215_buddy.ab";

    struct Fixture {
        _folder: tempfile::TempDir,
        library: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            let folder = tempfile::tempdir().unwrap();
            let fixture = Self { library: paths::resolve(folder.path()).join("library"), _folder: folder };
            fixture.write("first", PICTURE, "image");
            fixture
        }

        fn write(&self, name: &str, file: &str, content: &str) -> PathBuf {
            let path = files::join(&self.library.join("operator").join(name), file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, content).unwrap();
            path
        }

        fn bind(&self, name: &str, file: &str, target: &str, bundle: &str) {
            let row = json!({ "file": file, "target": target, "bundle": bundle, "pathId": "-12", "type": "Texture2D", "name": "x" });
            let assets = json!({ bundle: ["dyn/x.prefab"] });
            let manifest = json!({ "schemaVersion": 1, "resources": [row], "bundleAssets": assets });
            self.write(name, files::RESOURCE_MANIFEST, &manifest.to_string());
        }

        fn plan(&self, mods: &[&str], known: Option<&Plan>) -> Plan {
            let entry = |name: &&str| ModEntry {
                path: self.library.join("operator").join(name),
                name: format!("operator/{name}"),
            };
            read(&self.library, mods.iter().map(entry).collect(), known).unwrap()
        }
    }

    /// Edits a file without changing its size or its modification time.
    fn edit_silently(path: &Path, content: &str) {
        let time = fs::metadata(path).unwrap().modified().unwrap();
        fs::write(path, content).unwrap();
        fs::File::options().write(true).open(path).unwrap().set_modified(time).unwrap();
    }

    #[test]
    fn a_mod_that_cannot_be_read_stands_aside_and_the_rest_is_planned() {
        let fixture = Fixture::new();
        fixture.write("raw", "char_4215_buddy.ab", "UnityFS");
        fixture.write("empty", "readme.txt", "nothing to load");
        fixture.write("damaged", PICTURE, "image");
        fixture.bind("damaged", "gone.png", "gone.png", BUNDLE);
        let plan = fixture.plan(&["damaged", "empty", "first", "raw"], None);
        assert_eq!(plan.mods.iter().map(|it| it.entry.name.as_str()).collect::<Vec<_>>(), ["operator/first"]);
        let refused: Vec<_> = plan.refused.iter().map(|it| (it.entry.name.as_str(), it.code)).collect();
        let expected = [
            ("operator/damaged", None),
            ("operator/empty", Some(files::NO_RESOURCES)),
            ("operator/raw", Some(files::UNCONVERTED)),
        ];
        assert_eq!(refused, expected);
        // Switching one of them on or off changes nothing about what is built.
        assert_eq!(plan.fingerprint(), fixture.plan(&["first"], None).fingerprint());
    }

    #[test]
    fn a_request_names_the_files_of_the_library_and_what_they_replace() {
        let fixture = Fixture::new();
        fixture.write("second", "resources/ab/art.png", "image");
        fixture.write("second", "DISABLED_old/other.png", "left out");
        fixture.write("second", "preview.png", "left out");
        fixture.bind("second", "resources/ab/art.png", PICTURE, "skinpack/char_4215_buddy.0a1b2c.ab");
        let plan = fixture.plan(&["second", "first"], None);
        let request = plan.request(&fixture.library);
        assert_eq!(
            request["mods"][0],
            json!({
                "id": plan.mods[0].id, "folder": "operator/second",
                "resources": [{ "file": "resources/ab/art.png", "bundle": BUNDLE, "target": PICTURE, "pathId": "-12", "type": "Texture2D", "name": "x" }],
                "assets": { BUNDLE: ["dyn/x.prefab"] },
            })
        );
        assert_eq!(request["mods"][1]["resources"], json!([{ "file": PICTURE, "target": PICTURE }]));
        // The same name whether it is on or off, and after the library moved.
        let ids = ModIds::load(&fixture.library);
        assert_eq!(ids.of(&fixture.library.join("operator").join("DISABLED_second")), plan.mods[0].id);
        let moved = fixture.library.with_file_name("moved");
        fs::rename(&fixture.library, &moved).unwrap();
        let entry = ModEntry { path: moved.join("operator").join("second"), name: "operator/second".into() };
        let again = read(&moved, vec![entry], None).unwrap();
        assert_eq!((&again.mods[0].id, &again.mods[0].shares), (&plan.mods[0].id, &plan.mods[0].shares));
    }

    #[test]
    fn edits_bindings_and_order_change_what_a_build_is_known_by_and_only_that_bundle() {
        let fixture = Fixture::new();
        fixture.bind("first", PICTURE, PICTURE, BUNDLE);
        let other = fixture.write("second", "a.png", "other");
        fixture.bind("second", "a.png", "a.png", "avg/imgs/a.ab");
        let all = ["first", "second"];
        let plan = fixture.plan(&all, None);
        assert_eq!(fixture.plan(&all, None).fingerprint(), plan.fingerprint());
        assert_ne!(fixture.plan(&["second", "first"], None).fingerprint(), plan.fingerprint());
        edit_silently(&other, "OTHER");
        // What a caller vouches for is not read again.
        assert_eq!(fixture.plan(&all, Some(&plan)).fingerprint(), plan.fingerprint());
        let edited = fixture.plan(&all, None);
        assert_ne!(edited.fingerprint(), plan.fingerprint());
        let (before, after) = (plan.bundles(), edited.bundles());
        assert_eq!(before[BUNDLE], after[BUNDLE]);
        assert_ne!(before["avg/imgs/a.ab"], after["avg/imgs/a.ab"]);
    }

    #[test]
    fn overlaps_are_told_with_their_content_and_only_within_one_bundle() {
        let fixture = Fixture::new();
        let file = "char_4215_buddy_mh_2.png";
        fixture.write("second", file, "different image");
        let both = ["first", "second"];
        let rivals = fixture.plan(&both, None).rivals;
        assert!(rivals.len() == 1 && rivals[0][1].file.ends_with(&format!("/{file}")));
        fixture.write("second", file, "image");
        assert!(fixture.plan(&both, None).rivals.is_empty(), "the same content is no conflict");
        fixture.write("second", file, "other object");
        fixture.bind("first", PICTURE, PICTURE, "skinpack/a.ab");
        fixture.bind("second", file, PICTURE, "skinpack/b.ab");
        assert!(fixture.plan(&both, None).rivals.is_empty());
    }
}
