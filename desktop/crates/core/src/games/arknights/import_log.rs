//! What came in with which import, so that all of it can be found, used or removed again.
//!
//! An import is what the user started in one go, however many packages it had. Its versions keep
//! its id in a field of their own, which goes with them when they are renamed or moved; a small
//! record keeps the rest. Versions from before go by the name of the package they came with.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    fs,
    time::UNIX_EPOCH,
};

use uuid::Uuid;

use super::{
    files, filing, history,
    layout::{self, ModName},
    removal::{self, Removed},
    service::{self, Imported},
    sets::{self, Switched},
    storage::{self, Owners},
};
use crate::{mods::store, prelude::*};

/// The id of its import, kept by each version.
pub const IMPORT: &str = "arknights-import";
/// The owner of the records, one field for each import.
const RECORDS: &str = "arknights-imports";
/// Names of files a record keeps.
const NAMED: usize = 50;

/// An import has more versions than before, or fewer.
pub static IMPORTS_CHANGED: Topic<()> = Topic::new();

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Record {
    /// Milliseconds since 1970.
    at: i64,
    /// What the first package is called.
    title: String,
    packages: usize,
    /// The names of the files and folders it read, the first ones of many.
    sources: Vec<String>,
    /// Versions that were not kept because they were there already.
    left_out: usize,
}

struct Running {
    id: String,
    record: Record,
    /// The record as it was written last, if it was.
    written: Option<Record>,
}

thread_local! {
    static RUNNING: RefCell<Option<Running>> = const { RefCell::new(None) };
}

/// Until it is dropped, everything this thread imports belongs to one import.
#[must_use = "the import ends when this is dropped"]
pub struct Scope {
    is_own: bool,
}

/// Begins an import of packages, each with the name it will have, which can be empty, and where it
/// comes from. Within another one it is a part of that.
pub fn begin<'a>(packages: impl IntoIterator<Item = (&'a str, &'a Path)>) -> Scope {
    if RUNNING.with_borrow(Option::is_some) {
        return Scope { is_own: false };
    }
    let mut record = Record { at: chrono::Utc::now().timestamp_millis(), ..Default::default() };
    let mut seen = HashSet::new();
    for (name, source) in packages {
        if !seen.insert(paths::comparable(source)) {
            continue;
        }
        let file = files::file_name(source);
        if record.packages == 0 {
            let stem = if source.is_dir() { &file } else { file.rsplit_once('.').map_or(&*file, |(stem, _)| stem) };
            let name = if name.trim().is_empty() { files::strip_disabled(stem) } else { name.trim() };
            record.title = name.to_owned();
        }
        record.packages += 1;
        if record.sources.len() < NAMED {
            record.sources.push(file);
        }
    }
    let id = Uuid::new_v4().simple().to_string()[..12].to_owned();
    RUNNING.set(Some(Running { id, record, written: None }));
    Scope { is_own: true }
}

impl Drop for Scope {
    fn drop(&mut self) {
        if !self.is_own {
            return;
        }
        let Some(mut running) = RUNNING.take() else { return };
        // What the last packages left out is not in the record yet.
        if running.written.is_some()
            && let Err(error) = running.write(&[])
        {
            warn!("import log: {error:#}");
        }
        if running.written.is_some() {
            IMPORTS_CHANGED.emit(());
        }
    }
}

impl Running {
    fn write(&mut self, versions: &[PathBuf]) -> Result<()> {
        if versions.is_empty() && self.written.as_ref() == Some(&self.record) {
            return Ok(());
        }
        store::transaction(|| {
            for version in versions {
                store::set(&store::owner(version), IMPORT, self.id.as_str())?;
            }
            store::set_json(RECORDS, &self.id, &self.record)
        })?;
        self.written = Some(self.record.clone());
        Ok(())
    }
}

/// Files a package within the running import, or as an import of its own.
pub(super) fn filing(package: &Path, work: impl FnOnce() -> Result<Imported>) -> Result<Imported> {
    let _scope = begin([("", package)]);
    let imported = work()?;
    let written = RUNNING.with_borrow_mut(|running| {
        let Some(running) = running else { return Ok(()) };
        running.record.left_out += imported.skipped.len();
        if imported.installed.is_empty() { Ok(()) } else { running.write(&imported.installed) }
    });
    // The versions are there; only the list of imports does not know them.
    if let Err(error) = written {
        warn!("import log: {error:#}");
    }
    Ok(imported)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Import {
    pub id: String,
    /// Milliseconds since 1970.
    pub at: i64,
    pub title: String,
    /// How many packages it had, 0 when that was not written down.
    pub packages: usize,
    pub sources: Vec<String>,
    /// Versions that are still there, and how many of them are in use.
    pub count: usize,
    pub in_use: usize,
    pub left_out: usize,
}

fn package_id(name: &str) -> String {
    format!("p-{}", &store::digest(name.to_lowercase().as_bytes())[..12])
}

struct Member {
    import: String,
    /// What the package was called.
    package: String,
}

/// What each version came with, by its owner.
fn members() -> Result<HashMap<String, Member>> {
    let mut imports = filing::all_values(IMPORT)?;
    let mut found = HashMap::new();
    for (owner, receipt) in filing::all_values(filing::ORIGIN)? {
        let receipt: Map<String, Value> = serde_json::from_str(&receipt).unwrap_or_default();
        let package = receipt.get("source").and_then(Value::as_str).unwrap_or_default().trim().to_owned();
        let import = imports.remove(&owner).or_else(|| (!package.is_empty()).then(|| package_id(&package)));
        if let Some(import) = import {
            found.insert(owner, Member { import, package });
        }
    }
    found.extend(imports.into_iter().map(|(owner, import)| (owner, Member { import, package: String::new() })));
    Ok(found)
}

/// The id of the import each version came with, by its [`store::owner`]: what a search for
/// `导入:<id>` compares with.
pub fn ids() -> Result<HashMap<String, String>> {
    Ok(members()?.into_iter().map(|(owner, member)| (owner, member.import)).collect())
}

fn records() -> Result<HashMap<String, Record>> {
    let rows: Vec<(String, String)> = store::with(|database| {
        let query = "SELECT field,value FROM preferences WHERE owner=? AND typeof(value)='text'";
        let mut rows = database.prepare(query)?;
        Ok(rows.query_map([RECORDS], |row| Ok((row.get(0)?, row.get(1)?)))?.collect::<rusqlite::Result<_>>()?)
    })?;
    Ok(rows.into_iter().filter_map(|(id, text)| Some((id, serde_json::from_str(&text).ok()?))).collect())
}

/// When a folder was made, as far as it says.
fn made(folder: &Path) -> i64 {
    let Ok(data) = fs::metadata(folder) else { return i64::MAX };
    let times = [data.created(), data.modified()].into_iter().flatten();
    let since = times.filter_map(|time| time.duration_since(UNIX_EPOCH).ok()).min();
    since.map_or(i64::MAX, |time| time.as_millis() as i64)
}

/// Every import something is left of, the last one first.
pub fn list() -> Result<Vec<Import>> {
    // Read before the versions: each record is written when its versions are there.
    let records = records()?;
    let members = members()?;
    let mut found: HashMap<&str, Import> = HashMap::new();
    for version in layout::all_versions(&service::paths().library)? {
        let Some(member) = members.get(&store::owner(&version.path)) else { continue };
        let record = records.get(&member.import);
        let own = found.entry(&member.import).or_insert_with(|| {
            let id = member.import.clone();
            match record.cloned() {
                Some(Record { at, title, packages, sources, left_out }) => {
                    Import { id, at, title, packages, sources, left_out, ..Default::default() }
                }
                None => Import { id, at: i64::MAX, title: member.package.clone(), ..Default::default() },
            }
        });
        if record.is_none() {
            own.at = own.at.min(made(&version.path));
        }
        own.count += 1;
        own.in_use += usize::from(version.enabled);
    }
    let mut found: Vec<_> = found.into_values().collect();
    found.sort_by(|left, right| right.at.cmp(&left.at).then_with(|| left.title.cmp(&right.title)));
    if !found.is_empty() {
        forget(&records, &members)?;
    }
    Ok(found)
}

/// Removes the records of imports whose last version is gone.
fn forget(records: &HashMap<String, Record>, members: &HashMap<String, Member>) -> Result<()> {
    let owners = Owners::read()?;
    let alive = members.iter().filter(|(owner, _)| !owners.is_gone(owner)).map(|(_, member)| member.import.as_str());
    let alive: HashSet<&str> = alive.collect();
    let gone: Vec<_> = records.keys().filter(|id| !alive.contains(id.as_str())).collect();
    if gone.is_empty() {
        return Ok(());
    }
    store::transaction(|| gone.iter().try_for_each(|id| store::set(RECORDS, id, None::<&str>)))
}

struct Version {
    name: ModName,
    folder: PathBuf,
    enabled: bool,
}

/// The versions by the import they came with.
fn versions_by_import() -> Result<HashMap<String, Vec<Version>>> {
    let library = service::paths().library;
    let members = members()?;
    let mut found: HashMap<String, Vec<Version>> = HashMap::new();
    for version in layout::all_versions(&library)? {
        let Some(member) = members.get(&store::owner(&version.path)) else { continue };
        let Some(known) = layout::identify(&library, &version.path) else { continue };
        let own = Version { name: known.name, folder: version.path, enabled: version.enabled };
        found.entry(member.import.clone()).or_default().push(own);
    }
    Ok(found)
}

/// The versions of an import and whether each is in use, in the order of the library.
pub fn versions(id: &str) -> Result<Vec<(ModName, bool)>> {
    let own = versions_by_import()?.remove(id).unwrap_or_default();
    Ok(own.into_iter().map(|version| (version.name, version.enabled)).collect())
}

/// What the versions of each import take on disk, by its id.
pub fn sizes(cancel: &task::CancelToken) -> Result<HashMap<String, u64>> {
    let (ids, folders): (Vec<_>, Vec<_>) = versions_by_import()?
        .into_iter()
        .flat_map(|(id, own)| own.into_iter().map(move |version| (id.clone(), version.folder)))
        .unzip();
    let mut sizes = HashMap::new();
    for (id, bytes) in ids.into_iter().zip(storage::sizes_of(&folders, cancel)?) {
        *sizes.entry(id).or_default() += bytes;
    }
    Ok(sizes)
}

/// Uses every version of an import, or switches all of them off.
pub fn switch(id: &str, on: bool) -> Result<Switched> {
    let names = versions(id)?.into_iter().filter(|(_, enabled)| *enabled != on).map(|(name, _)| name).collect();
    let (wanted, released) = if on { (names, Vec::new()) } else { (Vec::new(), names) };
    history::because(history::Reason::Choice, || sets::switch(wanted, released))
}

/// Moves what an import brought to the recycle bin.
pub fn remove(id: &str) -> Result<Removed> {
    let names: Vec<_> = versions(id)?.into_iter().map(|(name, _)| name).collect();
    let removed = removal::remove(&names)?;
    IMPORTS_CHANGED.emit(());
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::{super::testing::Library, *};

    fn imported(library: &Library, names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(|name| library.add(&format!("干员/缪尔赛思/立绘/DISABLED_{name}"), &[])).collect()
    }

    fn filed(installed: &[PathBuf]) -> Result<Imported> {
        Ok(Imported { installed: installed.to_vec(), ..Default::default() })
    }

    #[test]
    fn an_import_keeps_its_versions_through_a_rename_and_ends_with_the_last_one() {
        let library = Library::new();
        config::update(|config| {
            config.set("arknightsLegacyDataRoot", &library.root);
            config.unset("games");
            Ok(())
        })
        .unwrap();
        let versions = imported(&library, &["A", "B", "C"]);
        {
            let _scope = begin([("", Path::new(r"C:\下载\夏日合集.zip")), ("", Path::new(r"C:\下载\单张.ab"))]);
            filing(&versions[0], || filed(&versions[..1])).unwrap();
            filing(&versions[1], || filed(&versions[1..2])).unwrap();
        }
        // Without an import around it, a package is one.
        filing(&versions[2], || filed(&versions[2..])).unwrap();
        // From before there were records.
        for name in ["D", "E"] {
            let older = library.add(&format!("干员/缪尔赛思/立绘/DISABLED_{name}"), &[]);
            store::set_json(&store::owner(&older), filing::ORIGIN, &json!({ "source": "旧包" })).unwrap();
        }
        let shown = || {
            let mut shown: Vec<_> = list().unwrap().into_iter().map(|own| (own.title, own.packages, own.count)).collect();
            shown.sort();
            shown
        };
        let (both, older) = (("夏日合集".to_owned(), 2, 2), ("旧包".to_owned(), 0, 2));
        assert_eq!(shown(), [("DISABLED_C".into(), 1, 1), both.clone(), older.clone()].map(|(name, packages, count): (String, _, _)| {
            (files::strip_disabled(&name).to_owned(), packages, count)
        }));

        let renamed = versions[0].with_file_name("DISABLED_改名");
        fs::rename(&versions[0], &renamed).unwrap();
        store::move_owner(&versions[0], &renamed).unwrap();
        fs::remove_dir_all(&versions[2]).unwrap();
        assert_eq!(shown(), [both, older.clone()]);
        let records = || records().unwrap().into_values().filter(|record| record.title == "夏日合集" || record.title == "C").count();
        assert_eq!(records(), 1, "the record of an import goes with its last version");
        for folder in [&renamed, &versions[1]] {
            fs::remove_dir_all(folder).unwrap();
        }
        assert_eq!(shown(), [older]);
        assert_eq!(records(), 0);
    }
}
