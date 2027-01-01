//! The game's own bundles by logical path, found the way the tools find them. Only ever read.
//!
//! Downloads come first unless they are from before the installed version, and each root names
//! its files, with their content marks, in its hot update list.

use std::{
    collections::HashMap,
    fs,
    sync::{Arc, LazyLock, Mutex, PoisonError},
};

use regex::Regex;

use super::{files, resource_groups::logical_key, stat};
use crate::{prelude::*, support::collate};

const LIST: &str = "hot_update_list.json";
/// What the game wrote down about the files it downloaded, by the names they have on disk.
const STORED: &str = "persistent_res_list.json";

/// A bundle's file with what identifies its contents.
#[derive(Clone, Debug, PartialEq)]
pub struct BundleFile {
    pub path: PathBuf,
    pub size: u64,
    /// `mtimeMs` as Node gives it.
    pub modified: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateList {
    version_id: Value,
    ab_infos: Vec<BundleInfo>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BundleInfo {
    name: String,
    hash: Option<String>,
    md5: Option<String>,
    ab_size: Option<u64>,
}

impl BundleInfo {
    /// A new distribution hash can still describe the very same installed AB.
    /// Compare the unpacked file size, not the download's totalSize.
    fn same_file(&self, other: &Self) -> bool {
        self.ab_size.is_some_and(|size| size > 0)
            && self.ab_size == other.ab_size
            && self
                .md5
                .as_deref()
                .zip(other.md5.as_deref())
                .is_some_and(|(a, b)| !a.is_empty() && a.eq_ignore_ascii_case(b))
    }
}

struct Listing {
    version: String,
    /// Files below the root by logical path, in the order of the list.
    names: indexmap::IndexMap<String, BundleInfo>,
}

fn parse_list(bytes: &[u8]) -> Option<Listing> {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    // Keep the typed reader on the normal path. One incomplete row or a quoted
    // size in an older list must not switch the entire root to untagged names.
    let list = serde_json::from_slice::<UpdateList>(bytes).ok().or_else(|| {
        let root: Value = serde_json::from_slice(bytes).ok()?;
        let version_id = root["versionId"].clone();
        let ab_infos = root["abInfos"]
            .as_array()?
            .iter()
            .filter_map(|row| {
                let name = row["name"].as_str()?.to_owned();
                let ab_size = row["abSize"].as_u64().or_else(|| row["abSize"].as_str()?.parse().ok());
                Some(BundleInfo {
                    name,
                    hash: row["hash"].as_str().map(str::to_owned),
                    md5: row["md5"].as_str().map(str::to_owned),
                    ab_size,
                })
            })
            .collect();
        Some(UpdateList { version_id, ab_infos })
    })?;
    let version = version_text(list.version_id)?;
    let mut names = indexmap::IndexMap::with_capacity(list.ab_infos.len());
    for info in list.ab_infos {
        if let Some(key) = logical_key(&info.name) {
            names.insert(key, info);
        }
    }
    Some(Listing { version, names })
}

pub(super) fn version_text(value: Value) -> Option<String> {
    match value {
        Value::String(version) => Some(version),
        Value::Number(version) if version.is_u64() || version.is_i64() => Some(version.to_string()),
        _ => None,
    }
}

/// Standard ids sort as timestamps. Numeric counters can grow by a digit.
pub(super) fn older(left: &str, right: &str) -> bool {
    let numeric = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if numeric(left) && numeric(right) {
        let (a, b) = (left.trim_start_matches('0'), right.trim_start_matches('0'));
        (a.len(), a) < (b.len(), b)
    } else {
        left < right
    }
}

/// A list that was read, until its file is another one.
type Lists<T> = LazyLock<Mutex<HashMap<PathBuf, (stat::Stat, Option<Arc<T>>)>>>;

fn read_list<T>(lists: &Lists<T>, file: PathBuf, parse: impl Fn(&[u8]) -> Option<T>) -> Option<Arc<T>> {
    let stamp = stat::read(&file).ok()??;
    let mut lists = lists.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, value)) = lists.get(&file).filter(|known| known.0 == stamp) {
        return value.clone();
    }
    let value = parse(&fs::read(&file).ok()?).map(Arc::new);
    if lists.len() > 8 {
        lists.clear();
    }
    lists.insert(file, (stamp, value.clone()));
    value
}

/// What a root's list says. A root without a readable list holds its files under their plain
/// names.
fn listing(root: &Path) -> Option<Arc<Listing>> {
    static LISTINGS: Lists<Listing> = LazyLock::new(Mutex::default);
    read_list(&LISTINGS, root.join(LIST), parse_list)
}

/// The name a listed bundle really has on disk. Files downloaded before names carried a content
/// mark keep their old one as long as their content is the listed one: all voices, and some others.
fn stored_name(root: &Path, key: &str, wanted: &BundleInfo) -> Option<String> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Stored {
        ab_infos: Vec<BundleInfo>,
    }
    static STORED_LISTS: Lists<HashMap<String, BundleInfo>> = LazyLock::new(Mutex::default);
    let parse = |bytes: &[u8]| {
        let list: Stored = serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)).ok()?;
        Some(list.ab_infos.into_iter().filter_map(|info| Some((logical_key(&info.name)?, info))).collect())
    };
    let stored = read_list(&STORED_LISTS, root.join(STORED), parse)?;
    stored.get(key).filter(|info| info.same_file(wanted)).map(|info| info.name.clone())
}

/// The folders bundles are loaded from, the preferred one first.
fn roots(game: &Path) -> Vec<(PathBuf, Option<Arc<Listing>>)> {
    let data = game.with_file_name("Arknights_Data");
    let downloaded = data.join("PersistentData").join("Bundles");
    let installed = data.join("StreamingAssets").join("AB").join("Windows");
    let downloads = listing(&downloaded);
    let install = listing(&installed);
    if matches!((&downloads, &install), (Some(old), Some(current)) if older(&old.version, &current.version)) {
        vec![(installed, install)]
    } else {
        vec![(downloaded, downloads), (installed, install)]
    }
}

/// Only a positive listing can establish that an old binding needs a relocation check.
pub(super) fn unlisted(game: &Path, bundle: &str) -> bool {
    let Some(key) = logical_key(bundle) else { return false };
    let mut known = false;
    for (root, listing) in roots(game) {
        if let Some(list) = listing {
            if list.names.contains_key(&key) {
                return false;
            }
            known |= !list.names.is_empty();
        } else if root.is_dir() {
            // The builder can still load a plain name from a root with no list.
            return false;
        }
    }
    known
}

/// The file the game loads for a logical bundle.
pub fn game_bundle(game: &Path, bundle: &str) -> Option<PathBuf> {
    let key = logical_key(bundle)?;
    let roots = roots(game);
    let mut wanted = None;
    roots.iter().find_map(|(root, listing)| {
        let entry = match listing {
            Some(list) => {
                let entry = list.names.get(&key)?;
                // A missing download must not expose an older skin pack with the same name.
                if entry.hash.as_ref().is_some_and(|hash| !hash.is_empty()) {
                    let current = wanted.get_or_insert(entry);
                    if entry.hash != current.hash && !entry.same_file(current) {
                        return None;
                    }
                }
                Some(entry)
            }
            None => None,
        };
        let usable = |name: &str| {
            let file = root.join(name.replace('/', "\\"));
            let usable = files::inside(&file, root) && files::assert_no_links(&file).is_ok() && file.is_file();
            usable.then_some(file)
        };
        match entry {
            None => usable(&key),
            Some(entry) => usable(&entry.name).or_else(|| usable(&stored_name(root, &key, entry)?)),
        }
    })
}

/// Every logical bundle the game lists below a folder, `arts/ui/namecardskin/`, in the order
/// people count. The empty prefix gives all of them, unsorted. Reads two list files, no folders.
pub fn game_bundles(game: &Path, prefix: &str) -> Vec<String> {
    static FOLDER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(?:[a-z0-9_]+(?:/[a-z0-9_]+)*/)?$").expect("a valid pattern"));
    if !FOLDER.is_match(prefix) {
        return Vec::new();
    }
    let roots = roots(game);
    let mut preferred: Option<&Listing> = None;
    let mut found = Vec::new();
    for list in roots.iter().filter_map(|(_, list)| list.as_deref()) {
        found.extend(
            list.names
                .keys()
                .filter(|key| key.starts_with(prefix) && preferred.is_none_or(|first| !first.names.contains_key(*key)))
                .cloned(),
        );
        preferred = Some(list);
    }
    if !prefix.is_empty() {
        found.sort_by(|left, right| collate::compare_numeric(left, right));
    }
    found
}

pub fn bundle_file(game: &Path, bundle: &str) -> Option<BundleFile> {
    if !game.exists() {
        return None;
    }
    let path = game_bundle(game, bundle)?;
    let stat = stat::read(&path).ok().flatten()?;
    Some(BundleFile {
        size: stat.size,
        modified: stat.modified_ms(),
        path,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(folder: &Path, version: &str, names: &[&str]) {
        for name in names {
            fs::create_dir_all(folder.join(name).parent().unwrap()).unwrap();
            fs::write(folder.join(name), version).unwrap();
        }
        let infos: Vec<_> = std::iter::once("x.idx")
            .chain(names.iter().copied())
            .map(|name| json!({ "name": name }))
            .collect();
        fs::write(
            folder.join(LIST),
            json!({ "versionId": version, "abInfos": infos }).to_string(),
        )
        .unwrap();
    }

    #[test]
    fn a_download_from_before_names_had_marks_is_found_while_its_content_is_the_listed_one() {
        let folder = tempfile::tempdir().unwrap();
        let game = folder.path().join("Arknights.exe");
        let root = folder.path().join("Arknights_Data/PersistentData/Bundles");
        let row = |name: &str, md5: &str| json!({ "name": name, "hash": "h", "md5": md5, "abSize": 5 });
        let voice = root.join("audio/voice/char_a.ab");
        fs::create_dir_all(voice.parent().unwrap()).unwrap();
        fs::write(&voice, "sound").unwrap();
        let list = json!({ "versionId": "1", "abInfos": [row("audio/voice/char_a.0a1b2c.ab", "AA")] });
        fs::write(root.join(LIST), list.to_string()).unwrap();
        let stored = |md5: &str| {
            let list = json!({ "manifestName": "x.idx", "abInfos": [row("audio/voice/char_a.ab", md5)] });
            fs::write(root.join(STORED), list.to_string()).unwrap();
        };
        let found = || game_bundle(&game, "audio/voice/char_a.ab").map(|file| file.exists());
        assert_eq!(found(), None);
        stored("aa");
        assert_eq!(found(), Some(true));
        stored("changed");
        assert_eq!(found(), None);
    }

    #[test]
    fn updated_lists_keep_their_version_and_usable_rows() {
        let folder = tempfile::tempdir().unwrap();
        let game = folder.path().join("Arknights.exe");
        let data = folder.path().join("Arknights_Data");
        let root = data.join("PersistentData/Bundles");
        let installed = data.join("StreamingAssets/AB/Windows");
        write(
            &installed,
            "26-11-22",
            &["skinpack/current.ab", "skinpack/superseded.ab"],
        );
        let name = "avg/characters/avg_001_demo.efcda1.ab";
        write(&root, "26-12-24", &[name]);
        let body = json!({
            "future": { "versionId": "other", "padding": "x".repeat(300) },
            "abInfos": [null, 123, {}, {"name": name, "abSize": "123"}, {"name": "skinpack/current.ab", "abSize": "?"}],
            "versionId": "26-12-24"
        });
        fs::write(root.join(LIST), format!("\u{feff}{body}")).unwrap();
        assert_eq!(super::super::service::game_version(&game), "26-12-24");
        assert_eq!(
            game_bundle(&game, "avg/characters/avg_001_demo.ab"),
            Some(root.join(name))
        );
        assert_eq!(
            listing(&root).unwrap().names["avg/characters/avg_001_demo.ab"].ab_size,
            Some(123)
        );
        assert_eq!(
            game_bundles(&game, ""),
            [
                "avg/characters/avg_001_demo.ab",
                "skinpack/current.ab",
                "skinpack/superseded.ab"
            ]
        );
        fs::write(
            root.join(LIST),
            format!(r#"{{"data":"{}","versionId":2712,"abInfos":[]}}"#, "x".repeat(320)),
        )
        .unwrap();
        assert_eq!(super::super::service::game_version(&game), "2712");
        assert!(parse_list(b"[]").is_none());
        assert!(older("9", "10"));
        assert!(!older("10", "9"));
    }

    #[test]
    fn missing_download_does_not_fall_back_to_a_superseded_skin_pack() {
        let folder = tempfile::tempdir().unwrap();
        let game = folder.path().join("Arknights.exe");
        let data = folder.path().join("Arknights_Data");
        let downloaded = data.join("PersistentData/Bundles");
        let installed = data.join("StreamingAssets/AB/Windows");
        let name = "skinpack/char_002_amiya.ab";
        for (root, hash) in [(&installed, "before"), (&downloaded, "after")] {
            fs::create_dir_all(root.join("skinpack")).unwrap();
            let list = json!({"versionId": "26-12-23", "abInfos": [{"name": name, "hash": hash}]});
            fs::write(root.join(LIST), list.to_string()).unwrap();
        }
        fs::write(installed.join(name), "old").unwrap();
        assert_eq!(game_bundle(&game, name), None);
        fs::write(downloaded.join(name), "new").unwrap();
        assert_eq!(game_bundle(&game, name), Some(downloaded.join(name)));
    }

    #[test]
    fn a_new_distribution_hash_can_reuse_identical_installed_bytes() {
        let folder = tempfile::tempdir().unwrap();
        let game = folder.path().join("Arknights.exe");
        let data = folder.path().join("Arknights_Data");
        let installed = data.join("StreamingAssets/AB/Windows");
        let downloaded = data.join("PersistentData/Bundles");
        let names = ["chararts/one.ab", "chararts/two.ab", "chararts/three.ab"];
        for (root, hash) in [(&installed, "old"), (&downloaded, "new")] {
            fs::create_dir_all(root.join("chararts")).unwrap();
            let list = json!({"versionId": "26-12-23", "abInfos": [
                {"name": names[0], "hash": hash, "md5": "abcd", "abSize": 4},
                {"name": names[1], "hash": hash, "md5": hash, "abSize": 4},
                {"name": names[2], "hash": hash, "md5": "abcd", "abSize": if hash == "new" { 5 } else { 4 }},
            ]});
            fs::write(root.join(LIST), list.to_string()).unwrap();
        }
        for name in names {
            fs::write(installed.join(name), "data").unwrap();
        }
        assert_eq!(game_bundle(&game, names[0]), Some(installed.join(names[0])));
        assert_eq!(game_bundle(&game, names[1]), None);
        assert_eq!(game_bundle(&game, names[2]), None);
    }

    #[test]
    fn a_bundle_is_the_file_the_current_list_names() {
        let folder = tempfile::tempdir().unwrap();
        let game = folder.path().join("Arknights.exe");
        let downloaded = folder.path().join("Arknights_Data/PersistentData/Bundles");
        let installed = folder.path().join("Arknights_Data/StreamingAssets/AB/Windows");
        write(
            &installed,
            "26-11-22",
            &["avg/imgs/avg_img_1_0.aaaaaa.ab", "arts/ui/namecardskin/[uc]nc_a.ab"],
        );
        write(
            &downloaded,
            "26-12-16",
            &[
                "avg/imgs/avg_img_1_0.bbbbbb.ab",
                "arts/ui/namecardskin/[uc]nc_b.cccccc.ab",
            ],
        );
        fs::write(downloaded.join("avg/imgs/stale.ab"), "unlisted").unwrap();
        let find = |bundle| game_bundle(&game, bundle).map(|file| fs::canonicalize(file).unwrap());
        let real = |file: PathBuf| Some(fs::canonicalize(file).unwrap());
        assert_eq!(
            find("AVG/Imgs/avg_img_1_0.ab"),
            real(downloaded.join("avg/imgs/avg_img_1_0.bbbbbb.ab"))
        );
        assert_eq!(
            find("arts/ui/namecardskin/[uc]nc_a.ab"),
            real(installed.join("arts/ui/namecardskin/[uc]nc_a.ab"))
        );
        assert_eq!(find("avg/imgs/stale.ab"), None);
        assert_eq!(find("../avg/imgs/avg_img_1_0.ab"), None);
        let cards = ["arts/ui/namecardskin/[uc]nc_a.ab", "arts/ui/namecardskin/[uc]nc_b.ab"];
        assert_eq!(game_bundles(&game, "arts/ui/namecardskin/"), cards);
        assert!(game_bundles(&game, "../").is_empty());
        // Downloads from before the installed version are what the game replaces, not what it loads.
        write(&installed, "27-01-01", &["avg/imgs/avg_img_1_0.dddddd.ab"]);
        assert_eq!(
            find("avg/imgs/avg_img_1_0.ab"),
            real(installed.join("avg/imgs/avg_img_1_0.dddddd.ab"))
        );
        assert_eq!(find("arts/ui/namecardskin/[uc]nc_b.ab"), None);
    }
}
