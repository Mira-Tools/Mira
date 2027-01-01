//! What AMR on the phone and this manager both know a version by: the names of its parts, and the
//! hash of the bundle it was imported from.

use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Read as _,
};

use sha1::{Digest as _, Sha1};

use super::{files, filing, layout, resource_groups::merged_key, service};
use crate::{mods::store, prelude::*};

/// The hash is kept here once it was taken. The bundle it is of never changes.
const SOURCE: &str = "arknights-source-sha1";

/// An album has several pictures, everything else below `avg` is one picture or one person.
fn is_album(bundle: &str) -> bool {
    bundle.starts_with("avg/imgs/") || bundle.starts_with("avg/bg/")
}

fn stem(bundle: &str) -> &str {
    let name = bundle.rsplit('/').next().unwrap_or(bundle);
    name.strip_suffix(".ab").unwrap_or(name)
}

/// The original look of an operator, whose artwork is one part for each elite stage.
fn is_default_look(outfit: &str) -> bool {
    let mut levels = outfit.split('_');
    let is_number = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    levels.next() == Some("char") && levels.next().is_some_and(is_number) && levels.next().is_some() && levels.next().is_none()
}

/// The names a part has in the exchange form. A key of the older kind without an elite stage
/// stands for all three. None for what is of no known bundle.
pub fn exchange_parts(key: &str) -> Vec<String> {
    let mut levels = key.split("::");
    let bundle = levels.next().unwrap_or_default();
    if bundle.is_empty() || bundle.starts_with('?') {
        return Vec::new();
    }
    let (Some(role), Some(name)) = (levels.next(), levels.next()) else {
        let subject = if bundle.starts_with("avg/characters/") {
            format!("story:{}", stem(bundle))
        } else if bundle.starts_with("avg/images/") || bundle.starts_with("avg/backgrounds/") {
            format!("cg:{}", stem(bundle))
        } else {
            "*".to_owned()
        };
        return vec![format!("{bundle}|{subject}")];
    };
    let kind = match role {
        "illustration" if is_default_look(name) => {
            return ["_1", "_1+", "_2"].map(|stage| format!("{bundle}|art:{name}{stage}")).to_vec();
        }
        "illustration" => "art",
        "picture" => "cg",
        role => role,
    };
    vec![format!("{bundle}|{kind}:{name}")]
}

/// The key of a part named in the exchange form. Nothing for a name that is none.
pub fn part_key(text: &str) -> Option<String> {
    let (bundle, subject) = text.split_once('|')?;
    let is_plain = |text: &str| !text.contains(['\\', ':', '*', '?', '"', '<', '>', '|']) && !text.contains("..");
    if bundle.is_empty() || bundle.starts_with('/') || !bundle.ends_with(".ab") || !is_plain(bundle) {
        return None;
    }
    let bundle = bundle.to_lowercase();
    if subject == "*" {
        return Some(bundle);
    }
    let (kind, name) = subject.split_once(':')?;
    if name.is_empty() || !is_plain(name) {
        return None;
    }
    Some(match kind {
        "art" => format!("{bundle}::illustration::{name}"),
        "battle" | "base" | "dynamic" => format!("{bundle}::{kind}::{name}"),
        "cg" if is_album(&bundle) => format!("{bundle}::picture::{name}"),
        "cg" | "story" => bundle,
        _ => return None,
    })
}

pub fn hash_file(file: &Path) -> Result<String> {
    let mut file = fs::File::open(file).with_context(|| file.display().to_string())?;
    let mut digest = Sha1::new();
    let mut buffer = vec![0; 1 << 18];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            return Ok(files::hexadecimal(&digest.finalize()));
        }
        digest.update(&buffer[..read]);
    }
}

/// The untouched bundle a version was cut from, or that it still is. Nothing for one that was made
/// of loose files or of several bundles.
pub fn source_bundle(folder: &Path) -> Option<PathBuf> {
    let bundles = source_bundles(folder);
    <[PathBuf; 1]>::try_from(bundles).ok().map(|[only]| only)
}

/// The untouched bundles a version was made from. The original that is kept of a conversion is a
/// file, or a folder with everything the tools read.
pub fn source_bundles(folder: &Path) -> Vec<PathBuf> {
    let conversion: Option<Map<String, Value>> = store::json(&store::owner(folder), "conversion");
    let kept = conversion.and_then(|conversion| Some(conversion.get("original")?.as_str()?.to_owned()));
    if let Some(kept) = kept.filter(|kept| !kept.is_empty()) {
        let root = service::paths().root;
        let file = paths::resolve(root.join(kept));
        return match files::inside(&file, &root) {
            true if file.is_file() => vec![file],
            true if file.is_dir() => bundles_in(&file),
            _ => Vec::new(),
        };
    }
    bundles_in(folder)
}

/// The bundles below a folder, known by their first bytes where the name does not say it.
fn bundles_in(folder: &Path) -> Vec<PathBuf> {
    let found = files::walk(folder, files::WalkOptions::names(), None).unwrap_or_default().files;
    found.into_iter().filter(|file| files::is_bundle(&file.extension)).map(|file| file.path).collect()
}

/// The SHA-1 of the bundle a version was imported from. Nothing for a version that came as loose
/// pictures, or whose original was removed.
pub fn source_hash(folder: &Path) -> Option<String> {
    let owner = store::owner(folder);
    if let Some(known) = store::text(&owner, SOURCE).ok().flatten() {
        return Some(known);
    }
    let bundle = source_bundle(folder)?;
    let hash = hash_file(&bundle).ok()?;
    // An unconverted bundle lies in the library, where it can be exchanged.
    if !files::inside(&bundle, folder) {
        let _ = store::set(&owner, SOURCE, hash.as_str());
    }
    Some(hash)
}

/// Remembers the hash of a bundle that is being imported, which is at hand then.
pub fn keep_source_hash(owner: &str, bundle: &Path) -> Result<()> {
    store::set(owner, SOURCE, hash_file(bundle)?)
}

/// Remembers a hash that came along with a version: what reached this manager was cut from that
/// bundle elsewhere.
pub fn remember_source_hash(folder: &Path, hash: &str) -> Result<()> {
    store::set(&store::owner(folder), SOURCE, hash)
}

/// The hashes taken so far, by the owner of the version.
pub fn known_source_hashes() -> Result<HashMap<String, String>> {
    filing::all_values(SOURCE)
}

/// A version of the library as an exchange sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Known {
    pub name: layout::ModName,
    pub folder: PathBuf,
    pub enabled: bool,
    pub part: String,
}

/// Every version of the library. The part of one that was not filed yet is empty.
pub fn versions(library: &Path) -> Result<Vec<Known>> {
    let parts = filing::all_values(filing::PART)?;
    let known = |version: layout::Version| {
        let name = layout::identify(library, &version.path)?.name;
        let part = parts.get(&store::owner(&version.path)).cloned().unwrap_or_default();
        Some(Known { name, folder: version.path, enabled: version.enabled, part })
    };
    Ok(layout::all_versions(library)?.into_iter().filter_map(known).collect())
}

/// The versions of the library by the part they are of.
pub fn by_part(library: &Path) -> Result<HashMap<String, Vec<Known>>> {
    let mut found: HashMap<String, Vec<Known>> = HashMap::new();
    for known in versions(library)?.into_iter().filter(|known| !known.part.is_empty()) {
        found.entry(known.part.clone()).or_default().push(known);
    }
    Ok(found)
}

/// Parts to look others up in. A key of the older kind stands for every elite stage.
#[derive(Clone, Debug, Default)]
pub struct PartSet {
    keys: HashSet<String>,
    merged: HashSet<String>,
}

/// The older key of a stage. Only artwork has stages; the other keys of a library are not looked into.
fn without_stage(key: &str) -> Option<String> {
    if key.contains("::illustration::") { merged_key(key) } else { None }
}

impl PartSet {
    pub fn has(&self, key: &str) -> bool {
        self.keys.contains(key)
            || self.merged.contains(key)
            || without_stage(key).is_some_and(|merged| self.keys.contains(&merged))
    }
}

impl<T: AsRef<str>> FromIterator<T> for PartSet {
    fn from_iter<I: IntoIterator<Item = T>>(keys: I) -> Self {
        let keys: HashSet<_> = keys.into_iter().map(|key| key.as_ref().to_owned()).filter(|key| !key.is_empty()).collect();
        Self { merged: keys.iter().filter_map(|key| without_stage(key)).collect(), keys }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_have_the_same_meaning_in_both_managers() {
        let pairs = [
            ("chararts/char_002_amiya.ab::illustration::char_002_amiya_2", "chararts/char_002_amiya.ab|art:char_002_amiya_2"),
            ("skinpack/char_002_amiya.ab::battle::char_002_amiya_epoque#4", "skinpack/char_002_amiya.ab|battle:char_002_amiya_epoque#4"),
            ("arts/dynchars/a.ab::dynamic::a", "arts/dynchars/a.ab|dynamic:a"),
            ("avg/imgs/album.ab::picture::36_i01", "avg/imgs/album.ab|cg:36_i01"),
            ("avg/images/75_i02.ab", "avg/images/75_i02.ab|cg:75_i02"),
            ("avg/characters/avg_4178_alanna_1.ab", "avg/characters/avg_4178_alanna_1.ab|story:avg_4178_alanna_1"),
            ("audio/sound_beta_2/music/m_x.ab", "audio/sound_beta_2/music/m_x.ab|*"),
        ];
        for (own, exchanged) in pairs {
            assert_eq!(exchange_parts(own), [exchanged]);
            assert_eq!(part_key(exchanged).as_deref(), Some(own));
        }
        let older = exchange_parts("chararts/char_002_amiya.ab::illustration::char_002_amiya");
        assert_eq!(older.len(), 3);
        assert!(older.contains(&"chararts/char_002_amiya.ab|art:char_002_amiya_1+".to_owned()));
        assert!(exchange_parts("?夏日").is_empty());
        let parts: PartSet = ["a.ab::illustration::char_2_b", "c.ab::illustration::char_2_b_1+"].into_iter().collect();
        assert!(parts.has("a.ab::illustration::char_2_b_2") && parts.has("c.ab::illustration::char_2_b"));
        assert!(!parts.has("c.ab::illustration::char_2_b_2") && !parts.has("a.ab::battle::char_2_b"));
        for refused in ["", "a.ab", "../a.ab|*", "C:/a.ab|*", "a.png|*", "a.ab|voice:x", "a.ab|art:", "a.ab|art:x/../..\\y"] {
            assert_eq!(part_key(refused), None, "{refused}");
        }
    }
}
