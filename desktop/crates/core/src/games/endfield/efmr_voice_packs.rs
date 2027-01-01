//! Packs of recorded voices: `.bevoice` files in `Voices` beside the runtime. A pack is a ZIP with a `manifest.json`,
//! which is all that is read here. `efmr-voices.ini` tells which are used and in which order.

use std::{fs, io::Read};

use crate::{
    archives::zip,
    prelude::*,
    support::{
        collate::compare_numeric,
        dialogs::{self, Message, MessageKind},
    },
    system::files,
};

const FOLDER: &str = "Voices";
const EXTENSION: &str = "bevoice";
const MANIFEST: &str = "manifest.json";
/// Far more than a manifest with every line of the game.
const MANIFEST_BYTES: u64 = 32 << 20;
const KIND: &str = "betterendfield-voice-pack";
const SCHEMA: u64 = 1;
/// Names are shown in one line.
const NAME: usize = 120;
/// Bytes of a file name that EFMR takes, and letters that are kept of a longer one.
const FILE_NAME: usize = 200;
const STEM: usize = 50;

/// A pack in the folder, or one that the settings name.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct VoicePack {
    /// Its name in the folder.
    pub file: String,
    /// What its author calls it, or the file without its ending.
    pub name: String,
    pub version: String,
    pub author: String,
    /// The same for every version of a pack.
    pub id: String,
    /// How many lines it has.
    pub entries: usize,
    pub enabled: bool,
    /// Why it cannot be used.
    pub problem: Option<String>,
}

pub fn folder(root: &Path) -> PathBuf {
    root.join(FOLDER)
}

/// Whether a file could be a pack.
pub fn is_pack(file: &Path) -> bool {
    file.extension().is_some_and(|ending| ending.eq_ignore_ascii_case(EXTENSION))
}

pub(super) fn is_same_file(left: &str, right: &str) -> bool {
    left.to_lowercase() == right.to_lowercase()
}

/// Whether the settings can name a file so.
pub(super) fn is_file_name(name: &str) -> bool {
    is_pack(Path::new(name))
        && name.len() <= FILE_NAME
        && name.trim() == name
        && !name.starts_with(['#', '[', '.'])
        && !name.contains(['=', ';', '/', '\\', ':'])
        && !name.chars().any(char::is_control)
}

fn problem(key: &str) -> String {
    t!(format!("desktop.efmr.packs.problems.{key}"))
}

/// What the manifest says. The error is the name of its text.
fn manifest(file: &Path) -> std::result::Result<VoicePack, &'static str> {
    let source = fs::File::open(file).map_err(|_| "unreadable")?;
    drop(source);
    let mut archive = zip::open(file).map_err(|_| "broken")?;
    let entry = archive.by_name(MANIFEST).map_err(|error| match error {
        ::zip::result::ZipError::FileNotFound => "noManifest",
        _ => "broken",
    })?;
    let mut bytes = Vec::new();
    entry.take(MANIFEST_BYTES + 1).read_to_end(&mut bytes).map_err(|_| "broken")?;
    let text = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    let manifest: Value = serde_json::from_slice(text).map_err(|_| "badManifest")?;
    let word = |key: &str| {
        let words = manifest[key].as_str().unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
        words.chars().take(NAME).collect::<String>()
    };
    if manifest["kind"] != KIND {
        return Err("otherKind");
    }
    if manifest["schemaVersion"] != SCHEMA {
        return Err("newer");
    }
    if ["id", "name", "version"].iter().any(|key| !manifest[key].as_str().is_some_and(|text| !text.trim().is_empty())) {
        return Err("badManifest");
    }
    let entries = manifest["entries"].as_array().map_or(0, Vec::len);
    if entries == 0 {
        return Err("empty");
    }
    Ok(VoicePack { name: word("name"), version: word("version"), author: word("author"), id: word("id"), entries, ..Default::default() })
}

fn read(file: &Path) -> VoicePack {
    let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let stem = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let (mut pack, reason) = match manifest(file) {
        Ok(pack) => (pack, (!is_file_name(&name)).then_some("badName")),
        Err(reason) => (VoicePack::default(), Some(reason)),
    };
    if pack.name.is_empty() {
        pack.name = stem;
    }
    VoicePack { file: name, problem: reason.map(problem), ..pack }
}

/// The packs of the folder in the order they count: those of the settings, then the others by name, which are not used.
pub(super) fn library(root: &Path, listed: &[(String, bool)]) -> Vec<VoicePack> {
    let entries = fs::read_dir(folder(root)).into_iter().flatten().flatten().map(|entry| entry.path());
    let mut there: Vec<VoicePack> = entries.filter(|path| is_pack(path) && path.is_file()).map(|path| read(&path)).collect();
    there.sort_by(|left, right| compare_numeric(&left.file, &right.file));
    let listed = listed.iter().map(|(file, enabled)| {
        let found = there.iter().position(|pack| is_same_file(&pack.file, file)).map(|index| there.remove(index));
        let pack = found.unwrap_or_else(|| VoicePack {
            name: Path::new(file).file_stem().unwrap_or_default().to_string_lossy().into_owned(),
            problem: Some(problem("missing")),
            ..Default::default()
        });
        VoicePack { file: file.clone(), enabled: *enabled, ..pack }
    });
    let mut packs: Vec<VoicePack> = listed.collect();
    packs.append(&mut there);
    packs
}

/// What came of an import.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PackImport {
    /// The files in the folder.
    pub files: Vec<String>,
    /// What the packs are called.
    pub names: Vec<String>,
    /// Files that could not be taken, with the reason.
    pub failed: Vec<(String, String)>,
}

/// What to do with a pack that is there already.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Meeting {
    Skip,
    KeepBoth,
    Replace,
}

fn ask(new: &VoicePack, old: &VoicePack) -> Meeting {
    let version = |pack: &VoicePack| if pack.version.is_empty() { t!("desktop.efmr.packs.noVersion") } else { pack.version.clone() };
    let answer = dialogs::show(Message {
        kind: MessageKind::Question,
        title: t!("desktop.efmr.packs.exists.title", name = new.name),
        detail: t!("desktop.efmr.packs.exists.detail", file = old.file, old = version(old), new = version(new)),
        buttons: vec![
            t!("desktop.efmr.packs.exists.skip"),
            t!("desktop.efmr.packs.exists.both"),
            t!("desktop.efmr.packs.exists.replace"),
        ],
        default_id: 2,
        ..Default::default()
    });
    match answer {
        1 => Meeting::KeepBoth,
        2 => Meeting::Replace,
        _ => Meeting::Skip,
    }
}

/// What is before the ending of a file, as the settings can hold it.
fn stem(source: &Path) -> String {
    let stem = source.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let stem: String = stem.chars().map(|letter| if matches!(letter, '=' | ';') || letter.is_control() { '_' } else { letter }).collect();
    let stem: String = stem.trim_start_matches(['#', '[', '.', ' ']).chars().take(STEM).collect();
    let stem = stem.trim();
    if stem.is_empty() { "voices".into() } else { stem.to_owned() }
}

/// A name no other file of the folder has.
fn free_name(folder: &Path, source: &Path) -> String {
    let stem = stem(source);
    let names = (1..).map(|number| if number == 1 { stem.clone() } else { format!("{stem} ({number})") });
    let mut names = names.map(|name| format!("{name}.{EXTENSION}"));
    names.find(|name| !folder.join(name).exists()).unwrap_or_default()
}

/// Copies through a file beside the target, so a running game never finds half a pack.
fn copy(source: &Path, target: &Path) -> Result<()> {
    let aside = target.with_extension(format!("{}.part", uuid::Uuid::new_v4().simple()));
    let copied = fs::copy(source, &aside).and_then(|_| fs::rename(&aside, target));
    if copied.is_err() {
        let _ = fs::remove_file(&aside);
    }
    copied.map_err(|error| {
        warn!("{}: {error}", target.display());
        // The game holds the packs it plays.
        let key = if target.exists() { "inUse" } else { "copyFailed" };
        Error::msg(t!(format!("desktop.efmr.packs.{key}")))
    })
}

/// Copies packs into the folder. The originals stay. It asks about those that are there already.
pub(super) fn import(root: &Path, sources: &[PathBuf]) -> Result<PackImport> {
    import_with(root, sources, ask)
}

fn import_with(root: &Path, sources: &[PathBuf], ask: impl Fn(&VoicePack, &VoicePack) -> Meeting) -> Result<PackImport> {
    let folder = folder(root);
    fs::create_dir_all(&folder).with_context(|| folder.display().to_string())?;
    let mut import = PackImport::default();
    let there = library(root, &[]);
    // Every question comes before the first copy. Without a target a pack gets a name of its own.
    let mut wanted: Vec<(&PathBuf, VoicePack, Option<String>)> = Vec::new();
    for source in sources {
        let pack = read(source);
        // A name that does not fit is changed on the way.
        if let Err(reason) = manifest(source) {
            import.failed.push((pack.file, problem(reason)));
            continue;
        }
        let name = format!("{}.{EXTENSION}", stem(source));
        let is_same_pack = |old: &&VoicePack| is_same_file(&old.file, &name) || !pack.id.is_empty() && old.id == pack.id;
        let is_there = source.parent().is_some_and(|parent| paths::same(parent, &folder)) && is_file_name(&pack.file);
        let target = match there.iter().find(is_same_pack).filter(|_| !is_there).map(|old| (old, ask(&pack, old))) {
            _ if is_there => Some(pack.file.clone()),
            Some((_, Meeting::Skip)) => continue,
            Some((old, Meeting::Replace)) => Some(old.file.clone()),
            Some((_, Meeting::KeepBoth)) | None => None,
        };
        wanted.push((source, pack, target));
    }
    for (source, pack, target) in wanted {
        let target = target.unwrap_or_else(|| free_name(&folder, source));
        let place = folder.join(&target);
        let copied = if paths::same(source, &place) { Ok(()) } else { copy(source, &place) };
        match copied {
            Ok(()) => {
                import.files.push(target);
                import.names.push(pack.name);
            }
            Err(error) => import.failed.push((pack.file, format!("{error:#}"))),
        }
    }
    Ok(import)
}

/// Moves a pack to the recycle bin.
pub(super) fn remove(root: &Path, file: &str) -> Result<()> {
    ensure!(!file.contains(['/', '\\', ':']) && is_pack(Path::new(file)), t!("desktop.efmr.packs.problems.badName"));
    files::move_path_to_recycle_bin(folder(root).join(file), "remove a pack of voices")
}

#[cfg(test)]
pub(super) mod tests {
    use std::io::Write;

    use ::zip::{ZipWriter, write::SimpleFileOptions};

    use super::*;

    pub fn write_pack(file: &Path, manifest: &str) {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let mut archive = ZipWriter::new(fs::File::create(file).unwrap());
        archive.start_file(MANIFEST, SimpleFileOptions::default()).unwrap();
        archive.write_all(manifest.as_bytes()).unwrap();
        archive.start_file("audio/a.wem", SimpleFileOptions::default()).unwrap();
        archive.write_all(b"sound").unwrap();
        archive.finish().unwrap();
    }

    fn pack(id: &str, version: &str, entries: usize) -> String {
        let entry = json!({ "characterId": "chr_0000_example", "voiceId": "v", "file": "audio/a.wem", "durationSeconds": 1.4 });
        json!({ "schemaVersion": 1, "kind": KIND, "id": id, "name": format!("Voices\n of {id}"), "version": version,
            "author": "Example", "entries": vec![entry; entries] })
        .to_string()
    }

    fn summary(packs: &[VoicePack]) -> Vec<String> {
        let problems = |pack: &VoicePack| pack.problem.clone().unwrap_or_default();
        packs.iter().map(|pack| format!("{}|{}|{}|{}|{}", pack.file, pack.name, pack.entries, pack.enabled, problems(pack))).collect()
    }

    #[test]
    fn packs_are_listed_in_the_order_they_count_with_what_is_wrong_with_them() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        let at = |name: &str| folder(root).join(name);
        assert!(library(root, &[]).is_empty());
        write_pack(&at("a.bevoice"), &pack("one", "1.0", 2));
        write_pack(&at("B.BEVOICE"), &format!("\u{feff}{}", pack("two", "2", 1)));
        write_pack(&at("x=y.bevoice"), &pack("three", "1", 1));
        write_pack(&at("other.bevoice"), r#"{"kind":"something"}"#);
        write_pack(&at("newer.bevoice"), &pack("four", "1", 1).replace("\"schemaVersion\":1", "\"schemaVersion\":2"));
        write_pack(&at("none.bevoice"), &pack("five", "1", 0));
        write_pack(&at("text.bevoice"), "{");
        fs::write(at("cut.bevoice"), "PK").unwrap();
        fs::write(at("readme.txt"), "").unwrap();
        let listed = [("b.bevoice".to_owned(), true), ("gone.bevoice".to_owned(), true)];
        let found = library(root, &listed);
        assert_eq!(
            summary(&found),
            [
                "b.bevoice|Voices of two|1|true|".to_owned(),
                format!("gone.bevoice|gone|0|true|{}", problem("missing")),
                "a.bevoice|Voices of one|2|false|".to_owned(),
                format!("cut.bevoice|cut|0|false|{}", problem("broken")),
                format!("newer.bevoice|newer|0|false|{}", problem("newer")),
                format!("none.bevoice|none|0|false|{}", problem("empty")),
                format!("other.bevoice|other|0|false|{}", problem("otherKind")),
                format!("text.bevoice|text|0|false|{}", problem("badManifest")),
                format!("x=y.bevoice|Voices of three|1|false|{}", problem("badName")),
            ]
        );
        assert_eq!((found[0].version.as_str(), found[0].author.as_str()), ("2", "Example"));
    }

    #[test]
    fn an_import_asks_about_packs_that_are_there_and_keeps_the_originals() {
        let temporary = tempfile::tempdir().unwrap();
        let (root, outside) = (temporary.path().join("EFMR"), temporary.path().join("Downloads"));
        let source = |name: &str, manifest: &str| {
            write_pack(&outside.join(name), manifest);
            outside.join(name)
        };
        let import = |sources: &[PathBuf], answer: Meeting| import_with(&root, sources, |_, _| answer).unwrap();
        let first = source("Ann=a.bevoice", &pack("ann", "1", 1));
        fs::write(outside.join("bad.bevoice"), "no").unwrap();
        let done = import(&[first.clone(), outside.join("bad.bevoice")], Meeting::Skip);
        assert_eq!((done.files, done.names), (vec!["Ann_a.bevoice".to_owned()], vec!["Voices of ann".to_owned()]));
        assert_eq!(done.failed, [("bad.bevoice".to_owned(), problem("broken"))]);
        assert!(first.exists());
        // Another file of the same pack.
        let second = source("ann v2.bevoice", &pack("ann", "2", 3));
        assert_eq!(import(&[second.clone()], Meeting::Skip), PackImport::default());
        assert_eq!(import(&[second.clone()], Meeting::Replace).files, ["Ann_a.bevoice"]);
        assert_eq!(library(&root, &[])[0].version, "2");
        assert_eq!(import(&[second.clone(), second], Meeting::KeepBoth).files, ["ann v2.bevoice", "ann v2 (2).bevoice"]);
        // One that lies there already is only used.
        let inside = folder(&root).join("ann v2.bevoice");
        assert_eq!(import(&[inside], Meeting::Skip).files, ["ann v2.bevoice"]);
        assert_eq!(library(&root, &[]).len(), 3);
    }
}
