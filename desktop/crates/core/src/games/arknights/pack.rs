//! Archives AMR or this manager wrote: `pack.json` says what each version in them is called, who
//! made it and where it is from. Everything else in them is an ordinary package, and its content
//! alone decides where a version is filed. Folder names and hashes in the list are checked, never
//! trusted.

use std::{
    collections::HashMap,
    fs,
    sync::{Arc, Mutex, PoisonError},
};

use super::{
    described::{self, Description},
    files, identity,
};
use crate::prelude::*;

pub(crate) const LIST: &str = "pack.json";
const PRESETS: &str = "presets.json";
const FORMAT: &str = "arknights-mods";
const LARGEST_LIST: u64 = 32 << 20;
const LARGEST_PRESETS: u64 = 4 << 20;
const LARGEST_PICTURE: u64 = 8 << 20;
const MOST: usize = 5000;

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct List {
    format: String,
    mods: Vec<Item>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Item {
    folder: String,
    name: String,
    author: String,
    note: String,
    tags: Vec<String>,
    link: String,
    /// What the bundle is in the game.
    bundle: String,
    /// The bundle in the folder. Empty for a version that is kept as loose files.
    file: String,
    sha1: String,
    /// The bundle holds a part cut out of another, whose hash is `source`.
    cut: bool,
    source: String,
    previews: Vec<String>,
}

/// Presets that came along. They are offered once the versions are there.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PackPresets {
    pub count: usize,
    pub document: String,
}

/// An unpacked archive after it was laid out for the import: a folder for each version, or the
/// one version itself.
#[derive(Debug, Default)]
pub struct Pack {
    /// The names of the versions. With several of them they are the folders.
    pub names: Vec<String>,
    /// By folder. The one of a single version has no folder name.
    described: HashMap<String, Description>,
    pub presets: Option<PackPresets>,
    /// Versions that are not what the list says.
    pub refused: Vec<String>,
}

/// The packs of the open reviews, by the folder they are in.
static OPEN: Mutex<Vec<(PathBuf, Arc<Pack>)>> = Mutex::new(Vec::new());

fn read_small(file: &Path, most: u64) -> Option<Vec<u8>> {
    let data = fs::symlink_metadata(file).ok().filter(|data| data.is_file() && data.len() <= most)?;
    (data.len() > 0).then(|| fs::read(file).ok()).flatten()
}

fn list(root: &Path) -> Option<List> {
    let list: List = serde_json::from_slice(&read_small(&root.join(LIST), LARGEST_LIST)?).ok()?;
    (list.format == FORMAT).then_some(list)
}

/// Whether the folder is such an archive, unpacked.
pub fn is_pack(root: &Path) -> bool {
    list(root).is_some()
}

/// A path from the list, which has to stay below `root` and be reached without links.
fn below(root: &Path, relative: &str) -> Option<PathBuf> {
    let mut path = root.to_path_buf();
    for level in relative.split(['/', '\\']) {
        let plain = !level.is_empty() && !level.contains(':') && !level.ends_with(['.', ' ']);
        if !plain {
            return None;
        }
        path.push(level);
        if !fs::symlink_metadata(&path).is_ok_and(|data| !data.is_symlink()) {
            return None;
        }
    }
    Some(path)
}

/// Lays the versions of an unpacked archive out in `root`. Nothing for any other package.
pub fn unfold(root: &Path) -> Result<Option<Arc<Pack>>> {
    let Some(list) = list(root) else { return Ok(None) };
    ensure!(list.mods.len() <= MOST, t!("desktop.ark.pack.empty"));
    ensure!(!list.mods.is_empty() || presets(root).is_none(), t!("desktop.ark.pack.onlyPresets"));
    let aside = root.join(format!(".pack-{}", uuid::Uuid::new_v4()));
    let children: Vec<_> = files::read_folder(root)?.into_iter().map(|child| child.name).collect();
    fs::create_dir(&aside)?;
    for child in &children {
        fs::rename(root.join(child), aside.join(child))?;
    }
    let mut pack = Pack { presets: presets(&aside), ..Default::default() };
    for item in &list.mods {
        let shown = if item.name.trim().is_empty() { &item.folder } else { &item.name };
        let plain = described::folder_name(shown);
        let names = std::iter::once(plain.clone()).chain((2..).map(|number| format!("{plain} ({number})")));
        let name = names.into_iter().find(|name| !root.join(name).exists()).unwrap_or(plain);
        match take(&aside, item, &root.join(&name)) {
            Some(description) => {
                pack.described.insert(name.clone(), description);
                pack.names.push(name);
            }
            None => pack.refused.push(shown.clone()),
        }
    }
    fs::remove_dir_all(&aside)?;
    ensure!(!pack.names.is_empty(), t!("desktop.ark.pack.empty"));
    if let [only] = pack.names.as_slice() {
        lift(root, only)?;
        let description = pack.described.remove(only).unwrap_or_default();
        pack.described.insert(String::new(), description);
    }
    let pack = Arc::new(pack);
    let mut open = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
    open.retain(|(folder, _)| folder.exists() && folder != root);
    open.push((root.to_path_buf(), pack.clone()));
    Ok(Some(pack))
}

/// Moves what a version is made of to its place. Nothing when it is not what the list says.
fn take(aside: &Path, item: &Item, target: &Path) -> Option<Description> {
    let folder = below(aside, &item.folder).filter(|folder| folder.is_dir())?;
    let picture = item.previews.iter().find_map(|name| {
        let file = below(&folder, &format!("previews/{name}")).or_else(|| below(&folder, name))?;
        read_small(&file, LARGEST_PICTURE)
    });
    if item.file.is_empty() {
        // Loose files with their bindings. What describes them stays behind.
        let _ = fs::remove_dir_all(folder.join("previews"));
        let _ = fs::remove_file(folder.join("version.json"));
        files::inspect(&folder).ok().filter(|found| found.kind != files::ModKind::Unknown)?;
        fs::rename(&folder, target).ok()?;
    } else {
        let file = below(&folder, &item.file).filter(|file| file.is_file())?;
        let right = item.sha1.is_empty() || identity::hash_file(&file).ok()?.eq_ignore_ascii_case(&item.sha1);
        let name = files::file_name(&file);
        if !right || !(files::is_bundle(&files::extension(&name)) || files::holds_bundle(&file)) {
            return None;
        }
        // At its place in the game a bundle is told apart even where it cannot be converted.
        let place = identity::part_key(&format!("{}|*", item.bundle)).map_or(name, |bundle| bundle.replace('/', "\\"));
        let place = target.join(place);
        fs::create_dir_all(place.parent()?).ok()?;
        fs::rename(&file, place).ok()?;
    }
    Some(Description {
        name: item.name.clone(),
        author: item.author.clone(),
        note: item.note.clone(),
        tags: item.tags.clone(),
        link: item.link.clone(),
        source: if item.cut { item.source.clone() } else { String::new() },
        picture,
    })
}

/// Puts what is in a folder in the place of the folder.
fn lift(root: &Path, name: &str) -> Result<()> {
    let aside = root.join(format!(".pack-{}", uuid::Uuid::new_v4()));
    fs::rename(root.join(name), &aside)?;
    for child in files::read_folder(&aside)? {
        fs::rename(aside.join(&child.name), root.join(&child.name))?;
    }
    fs::remove_dir(&aside)?;
    Ok(())
}

fn presets(folder: &Path) -> Option<PackPresets> {
    let document = String::from_utf8(read_small(&folder.join(PRESETS), LARGEST_PRESETS)?).ok()?;
    let value: Value = serde_json::from_str(&document).ok()?;
    let count = value["presets"].as_array()?.len();
    (count > 0).then_some(PackPresets { count, document })
}

fn known(root: &Path) -> Option<Arc<Pack>> {
    let open = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
    open.iter().find(|(folder, _)| folder == root).map(|(_, pack)| pack.clone())
}

/// Writes what the archive said about `folder`, which is `root` or a folder in it, to the versions
/// it became. Does nothing for other packages.
pub fn describe(root: &Path, folder: &Path, versions: &[PathBuf]) {
    let name = if folder == root { String::new() } else { files::file_name(folder) };
    if let Some(description) = known(root).as_ref().and_then(|pack| pack.described.get(&name)) {
        description.apply(versions);
    }
}

/// The presets that came with the package that was unpacked to `root`.
pub fn presets_of(root: &Path) -> Option<PackPresets> {
    known(root)?.presets.clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        archives::zip,
        games::arknights::{
            GAME,
            export::{self, Recipient},
            layout,
            testing::{Library, OUTFIT},
        },
        mods::metadata,
    };

    fn write(root: &Path, file: &str, contents: &str) {
        let file = root.join(file);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, contents).unwrap();
    }

    #[test]
    fn a_list_names_versions_but_decides_nothing_else() {
        let folder = tempfile::tempdir().unwrap();
        let (outside, root) = (folder.path().join("secret"), folder.path().join("unpacked"));
        write(&outside, "a.ab", "outside");
        for (file, contents) in [
            ("mods/01/a.ab", "one"),
            ("mods/01/version.json", "{}"),
            ("mods/01/previews/image0.webp", "RIFF0000WEBPx"),
            ("mods/02/b.ab", "two"),
            ("mods/03/c.ab", "changed"),
            ("mods/04/resources/x.png", "png"),
            ("presets.json", r#"{"presets":[{},{}]}"#),
        ] {
            write(&root, file, contents);
        }
        let hash = |text: &str| crate::support::hash::sha1(text);
        let list = json!({ "format": FORMAT, "version": 1, "mods": [
            { "folder": "mods/01", "file": "a.ab", "name": "阿米娅", "author": "某人", "sha1": hash("one"), "previews": ["image0.webp"] },
            { "folder": "mods/02", "file": "b.ab", "name": "阿米娅", "bundle": "skinpack/char_002_amiya.ab", "cut": true, "source": "0".repeat(40) },
            { "folder": "mods/03", "file": "c.ab", "name": "不符", "sha1": hash("three") },
            { "folder": "mods/04", "name": "图片" },
            { "folder": "../secret", "file": "a.ab", "name": "外面 1" },
            { "folder": "mods", "file": "../../secret/a.ab", "name": "外面 2" },
            { "folder": outside.to_string_lossy(), "file": "a.ab", "name": "外面 3" },
            { "folder": "mods/01", "file": "a.ab", "name": "又一次" },
        ] });
        write(&root, "pack.json", &list.to_string());
        let pack = unfold(&root).unwrap().unwrap();
        assert_eq!(pack.names, ["阿米娅", "阿米娅 (2)", "图片"]);
        assert_eq!(pack.refused, ["不符", "外面 1", "外面 2", "外面 3", "又一次"]);
        assert_eq!(presets_of(&root).unwrap().count, 2);
        assert!(outside.join("a.ab").exists());
        let mut left: Vec<_> = walkdir::WalkDir::new(&root).into_iter().flatten().filter(|entry| entry.file_type().is_file())
            .map(|entry| files::relative(entry.path(), &root)).collect();
        left.sort();
        assert_eq!(left, ["图片\\resources\\x.png", "阿米娅 (2)\\skinpack\\char_002_amiya.ab", "阿米娅\\a.ab"]);
        let first = &pack.described["阿米娅"];
        assert!(first.author == "某人" && first.picture.is_some() && first.source.is_empty());
        assert_eq!(pack.described["阿米娅 (2)"].source.len(), 40);
    }

    #[test]
    fn what_this_manager_exported_is_read_back() {
        let library = Library::new();
        config::update(|config| {
            config.set("arknightsLegacyDataRoot", &library.root);
            config.set("games", json!([{ "id": GAME, "modFolderPath": library.mods }]));
            Ok(())
        })
        .unwrap();
        let versions = ["A版", "B版"].map(|name| library.add(&format!("干员/缪尔赛思/立绘/{name}"), &OUTFIT[..1]));
        metadata::update_metadata(&versions[0], json!({ "author": "某人", "notes": "备注", "tags": ["夏日"] })).unwrap();
        identity::remember_source_hash(&versions[0], &"a".repeat(40)).unwrap();
        let names = versions.each_ref().map(|folder| layout::identify(&library.mods, folder).unwrap().name);
        let target = library.root.join("export.zip");
        export::export(&names, &[], Recipient::Computer, &target).unwrap();

        let root = library.root.join("unpacked");
        zip::extract(&mut zip::open(&target).unwrap(), &root, |_| true).unwrap();
        let pack = unfold(&root).unwrap().unwrap();
        assert_eq!((pack.names.as_slice(), pack.refused.len()), (["A版".to_owned(), "B版".to_owned()].as_slice(), 0));
        let about = &pack.described["A版"];
        assert_eq!((about.author.as_str(), about.note.as_str(), about.tags.len()), ("某人", "备注", 1));
        assert_eq!(about.source, "a".repeat(40));
        let found = files::inspect(&root.join("A版")).unwrap();
        assert_eq!(found.identities.iter().map(|file| (file.bundle.as_str(), file.target.as_str())).collect::<Vec<_>>(), [(OUTFIT[0].1, OUTFIT[0].0)]);
    }

    #[test]
    fn a_single_version_lies_in_the_folder_itself() {
        let folder = tempfile::tempdir().unwrap();
        write(folder.path(), "mods/01/a.ab", "one");
        let list = json!({ "format": FORMAT, "mods": [{ "folder": "mods/01", "file": "a.ab", "name": "a" }] });
        write(folder.path(), "pack.json", &list.to_string());
        let pack = unfold(folder.path()).unwrap().unwrap();
        assert!(pack.names == ["a"] && folder.path().join("a.ab").is_file() && pack.described.contains_key(""));
        let other = tempfile::tempdir().unwrap();
        write(other.path(), "pack.json", r#"{"format":"something"}"#);
        assert!(unfold(other.path()).unwrap().is_none() && other.path().join("pack.json").exists());
    }
}
