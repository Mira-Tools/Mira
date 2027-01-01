//! Versions as an archive for this manager or for AMR, and a part as a folder for its author.

use std::{
    fs::{self, File},
    io::{self, BufWriter, Write as _},
};

use ::zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

use super::{
    files::{self, WalkOptions},
    identity,
    layout::{self, ModName},
    pack, preset_exchange, resource_groups, service, transfer,
};
use crate::{
    mods::{metadata, preview_gallery, store},
    prelude::*,
    runtime::software_updates,
};

/// Whom an archive is for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Recipient {
    /// The versions as they are, with everything known about them.
    #[default]
    Computer,
    /// The game files they came from, which AMR makes versions for the phone of.
    Phone,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Exported {
    pub versions: usize,
    /// What could not go along, and why.
    pub left_out: Vec<(String, String)>,
    pub bytes: u64,
}

/// Writes versions, and presets that name them, into one archive. Shown as a task.
pub fn export(names: &[ModName], presets: &[String], recipient: Recipient, target: &Path) -> Result<Exported> {
    let cancel = CancelToken::new();
    let spec = JobSpec::new("arknights-export", "desktop.ark.export.job").value("count", names.len());
    jobs::track(spec.cancel(&cancel), |job| {
        let mut report = |done: u64, total: u64| {
            job.progress(JobProgress::phase("desktop.ark.export.writing").of(done, total).bytes());
        };
        match recipient {
            Recipient::Computer => write(names, presets, target, &mut report, &cancel),
            Recipient::Phone => {
                let sent = transfer::write_archive(names, target, &mut report, &cancel)?;
                let left_out = sent.failed.into_iter().map(|failed| (failed.name, failed.error)).collect();
                Ok(Exported { versions: sent.files, left_out, bytes: fs::metadata(target)?.len() })
            }
        }
    })
}

/// One version on its way into an archive.
struct Entry {
    name: String,
    folder: PathBuf,
    /// Below the folder, with slashes.
    files: Vec<(PathBuf, String)>,
    bytes: u64,
}

fn entry(name: &ModName) -> Result<Entry> {
    let folder = service::resolve_mod(&name.character_name, &name.mod_name)?;
    let shown = metadata::read_mod_metadata(&folder).display_name().trim().to_owned();
    let title = if shown.is_empty() { layout::version_label(&name.mod_name).to_owned() } else { shown };
    let walked = files::walk(&folder, WalkOptions::default(), None)?.files;
    let own = walked.into_iter().filter(|file| file.name != files::RESOURCE_MANIFEST);
    let own: Vec<_> = own.collect();
    let bytes = own.iter().map(|file| file.size).sum();
    let files = own.into_iter().map(|file| (file.path, files::slashed(&file.relative))).collect();
    Ok(Entry { name: title, folder, files, bytes })
}

/// Beside the target, and in its place once it is complete.
struct Unfinished(PathBuf);

impl Drop for Unfinished {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn write(
    names: &[ModName],
    presets: &[String],
    target: &Path,
    report: &mut dyn FnMut(u64, u64),
    cancel: &CancelToken,
) -> Result<Exported> {
    let mut exported = Exported::default();
    let mut entries = Vec::new();
    for name in names {
        match entry(name) {
            Ok(entry) => entries.push(entry),
            Err(error) => exported.left_out.push((layout::version_label(&name.mod_name).to_owned(), error.to_string())),
        }
    }
    ensure!(!entries.is_empty() || !presets.is_empty(), t!("desktop.ark.export.nothing"));
    let total = entries.iter().map(|entry| entry.bytes).sum::<u64>();
    let mut beside = target.as_os_str().to_owned();
    beside.push(".new");
    let unfinished = Unfinished(beside.into());
    let mut archive = ZipWriter::new(BufWriter::new(File::create(&unfinished.0)?));
    // Pictures are packed already.
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored).large_file(total >= u32::MAX.into());
    let packed = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut done = 0;
    let mut list = Vec::new();
    report(0, total);
    for (at, entry) in entries.iter().enumerate() {
        let folder = format!("mods/{:02}", at + 1);
        for (file, relative) in &entry.files {
            cancel.check()?;
            archive.start_file(format!("{folder}/{relative}"), stored)?;
            done += io::copy(&mut File::open(file)?, &mut archive)?;
            report(done.min(total), total);
        }
        // What binds the files to the game is in the database, and a copy without it is lost.
        for manifest in files::read_bindings(&entry.folder, files::ReadOptions::default())?.manifests {
            archive.start_file(format!("{folder}/{}", files::slashed(&manifest.relative)), packed)?;
            archive.write_all(manifest.content.as_bytes())?;
        }
        let mut previews = Vec::new();
        if let Some(image) = picture(&entry.folder) {
            let name = format!("image0.{}", if image.format == "jpeg" { "jpg" } else { &image.format });
            archive.start_file(format!("{folder}/previews/{name}"), stored)?;
            archive.write_all(&image.bytes)?;
            previews.push(name);
        }
        list.push(describe(entry, &folder, previews)?);
        exported.versions += 1;
    }
    if !presets.is_empty() {
        archive.start_file("presets.json", packed)?;
        archive.write_all(serde_json::to_string_pretty(&preset_exchange::document(presets)?)?.as_bytes())?;
    }
    // Not the first file: AMR takes an archive that begins with it for one of its own.
    archive.start_file(pack::LIST, packed)?;
    archive.write_all(serde_json::to_string_pretty(&json!({
        "format": "arknights-mods", "version": 1, "app": format!("Mira {}", software_updates::VERSION),
        "time": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true), "mods": list,
    }))?.as_bytes())?;
    archive.finish()?.flush()?;
    exported.bytes = fs::metadata(&unfinished.0)?.len();
    files::rename_directory(&unfinished.0, target)?;
    Ok(exported)
}

/// The cover of a version when it is kept in the database. One that is a file goes along anyway.
fn picture(folder: &Path) -> Option<preview_gallery::StoredImage> {
    let owner = store::owner(folder);
    let chosen = store::text(&owner, "selection").ok()?? == preview_gallery::CUSTOM;
    chosen.then(|| preview_gallery::stored_image(&owner).ok().flatten()).flatten()
}

fn describe(entry: &Entry, folder: &str, previews: Vec<String>) -> Result<Value> {
    let described = metadata::read_mod_metadata(&entry.folder);
    let found = files::inspect(&entry.folder)?;
    let keys = parts_of(&found);
    let bundle = keys.first().and_then(|key| resource_groups::bundle_of(key)).unwrap_or_default();
    let parts: Vec<_> = keys
        .iter()
        .flat_map(|key| identity::exchange_parts(key))
        .filter_map(|part| Some(part.split_once('|')?.1.to_owned()))
        .collect();
    let mut row = json!({
        "folder": folder, "name": entry.name, "author": described.text("author"), "note": described.notes(),
        "tags": described.tags(), "link": described.text("sourceUrl"), "bundle": bundle, "parts": parts,
        "size": entry.bytes, "previews": previews,
    });
    // An unconverted bundle is one file, which its list names.
    if let Some(only) = found.bundles.first() {
        row["file"] = files::slashed(&only.relative).into();
        row["sha1"] = identity::hash_file(&only.path)?.into();
    }
    if let Some(source) = identity::source_hash(&entry.folder) {
        row["source"] = source.into();
        row["cut"] = found.bundles.is_empty().into();
    }
    Ok(row)
}

fn parts_of(found: &files::Inspection) -> Vec<String> {
    let resources: Vec<_> = found
        .identities
        .iter()
        .map(|item| resource_groups::Resource { target: &item.target, bundle: &item.bundle, ..Default::default() })
        .collect();
    resource_groups::group_resources(&resources).into_iter().map(|group| group.key).filter(|key| !key.is_empty()).collect()
}

/// What an author starts from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Base {
    /// The game's own part, by its key.
    Game(String),
    Version(ModName),
}

/// Writes the pictures, models and sounds of a part into a new folder under the names the game
/// has for them, with what binds them, so that the edited folder can be imported as it is.
/// Returns how many files there are.
pub fn export_part(base: &Base, target: &Path) -> Result<usize> {
    let places = service::paths();
    let game = places.game.as_deref().filter(|game| game.is_file());
    let game = game.with_context(|| t!("arknights.preview.errors.noGame"))?;
    files::assert_outside_game(target, Some(game))?;
    ensure!(!files::inside(target, &places.library), t!("desktop.ark.export.insideLibrary"));
    let mut request = json!({ "action": "export", "gamePath": game, "output": target });
    match base {
        Base::Game(key) => {
            let bundle = resource_groups::bundle_of(key).with_context(|| t!("arknights.errors.invalidPath"))?;
            request["part"] = if *key == bundle { Value::Null } else { key.as_str().into() };
            request["bundle"] = bundle.into();
        }
        Base::Version(name) => {
            let folder = service::resolve_mod(&name.character_name, &name.mod_name)?;
            let found = files::inspect(&folder)?;
            let bindings = found.identities.iter().map(|item| {
                let file = files::slashed(&files::relative(&item.path, &folder));
                let mut row = json!({ "file": file, "bundle": item.bundle, "target": item.target });
                if let Some(object) = &item.object {
                    row["pathId"] = object.path_id.as_str().into();
                    row["type"] = object.kind.as_str().into();
                    row["name"] = object.name.as_str().into();
                }
                row
            });
            request["bindings"] = bindings.collect();
            request["source"] = json!(folder);
            request["complete"] = true.into();
        }
    }
    let answer = service::run_worker(&request, None)?;
    Ok(answer["files"].as_array().map_or(0, Vec::len))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::arknights::testing::{Library, OUTFIT};

    #[test]
    fn an_exported_version_comes_back_with_its_bindings_and_description() {
        let library = Library::new();
        let folder = library.add("干员/缪尔赛思/立绘/A版", &OUTFIT[..1]);
        metadata::update_metadata(&folder, json!({ "author": "某人", "tags": ["夏日"], "notes": "说明" })).unwrap();
        let entry = Entry {
            name: "A 版".into(),
            files: files::walk(&folder, WalkOptions::default(), None)
                .unwrap()
                .files
                .into_iter()
                .map(|file| (file.path, files::slashed(&file.relative)))
                .collect(),
            bytes: 1,
            folder: folder.clone(),
        };
        let row = describe(&entry, "mods/01", Vec::new()).unwrap();
        assert_eq!((row["author"].as_str(), row["tags"][0].as_str()), (Some("某人"), Some("夏日")));
        assert_eq!(row["bundle"], OUTFIT[0].1);
        assert_eq!(row["parts"], json!(["art:char_249_mlyss_boc#8"]));
        assert!(row["file"].is_null(), "loose files are bound by their own document");
        let manifests = files::read_bindings(&folder, files::ReadOptions::default()).unwrap().manifests;
        assert!(manifests.iter().all(|manifest| !manifest.physical) && manifests[0].content.contains(OUTFIT[0].1));
    }
}
