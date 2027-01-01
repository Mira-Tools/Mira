//! Versions to the phone, one file after the other.
//!
//! AMR takes what it takes from anywhere: a game bundle, or an archive with one and the pictures
//! and notes beside it. A version that was made of pictures goes as these, named the way the game
//! names them; AMR puts them into the bundle it has. Files that arrive shortly after each other
//! are one import there.

use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{self, Write as _},
    sync::mpsc,
    thread,
};

use ::zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

use super::{
    super::{described, files, filing, identity, layout::{self, ModName}, service, thumbnails},
    Failed,
    client::Connection,
};
use crate::{
    mods::{
        metadata::{self, Metadata},
        preview_gallery, store,
        store::StoreValue,
    },
    prelude::*,
    system::files::temporary_beside,
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sent {
    /// How many files the phone has now. Versions of one bundle are one file.
    pub files: usize,
    pub failed: Vec<Failed>,
}

enum Contents {
    /// One in nearly every case. Those of a package that was converted as a whole stay together.
    Bundles(Vec<PathBuf>),
    /// Files with the names the game has for them.
    Pictures(Vec<(PathBuf, String)>),
}

/// One file for the phone, before it is written.
struct Package {
    /// What the phone suggests as the name.
    name: String,
    /// The version whose notes and picture go along.
    folder: PathBuf,
    contents: Contents,
    size: u64,
}

pub(super) fn run(connection: &Connection, versions: &[ModName], folder: &Path) -> Result<Sent> {
    let (packages, mut failed) = packages(versions);
    let total = packages.iter().map(|package| package.size).sum::<u64>();
    let cancel = CancelToken::new();
    let spec = JobSpec::new("arknights-transfer", "desktop.ark.transfer.sending").value("count", packages.len());
    jobs::track(spec.cancel(&cancel), |job| {
        let mut sent = Sent::default();
        let mut bytes = 0;
        let count = packages.len();
        let report = |files: usize, bytes: i64| {
            let phase = JobProgress::phase("desktop.ark.transfer.phase").value("done", files).value("total", count);
            job.progress(phase.of((bytes.max(0) as u64).min(total), total).bytes());
        };
        report(0, 0);
        thread::scope(|scope| {
            // The next file is ready when one is through: the phone waits a second for more.
            let (sender, ready) = mpsc::sync_channel(1);
            let stop = cancel.clone();
            scope.spawn(move || {
                for (index, package) in packages.iter().enumerate() {
                    let file = stop.check().and_then(|()| write(package, folder, index, &stop));
                    if sender.send((package.name.clone(), file)).is_err() {
                        break;
                    }
                }
            });
            let mut lost: Option<String> = None;
            for (done, (name, file)) in ready.into_iter().enumerate() {
                let result = file.and_then(|file| {
                    if let Some(reason) = &lost {
                        bail!(reason.clone());
                    }
                    let extension = file.path().extension().unwrap_or_default().to_string_lossy().into_owned();
                    let mut progress = |more: i64| {
                        bytes += more;
                        report(done, bytes);
                    };
                    connection.upload(&format!("{name}.{extension}"), file.path(), &mut progress, &cancel)
                });
                report(done + 1, bytes);
                match result {
                    Ok(()) => sent.files += 1,
                    Err(error) if is_canceled(&error) => {}
                    Err(error) => {
                        job.log(format!("{name}: {error:#}"));
                        if connection.hello().is_err() {
                            lost = Some(error.to_string());
                        }
                        failed.push(Failed { name, error: error.to_string() });
                    }
                }
            }
        });
        if sent.files == 0 {
            cancel.check()?;
            if let Some(first) = failed.first() {
                bail!(first.error.clone());
            }
        }
        sent.failed = failed;
        Ok(sent)
    })
}

/// Removed once it was sent.
struct Temporary(PathBuf);

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// A file that is sent: the untouched bundle itself, or one written for this.
enum Ready {
    Kept(PathBuf),
    Written(Temporary),
}

impl Ready {
    fn path(&self) -> &Path {
        match self {
            Self::Kept(path) | Self::Written(Temporary(path)) => path,
        }
    }
}

/// The files for these versions, and those that cannot be sent.
fn packages(versions: &[ModName]) -> (Vec<Package>, Vec<Failed>) {
    let (mut packages, mut failed) = (Vec::<Package>::new(), Vec::new());
    let mut known: HashMap<Vec<PathBuf>, usize> = HashMap::new();
    for version in versions {
        let name = layout::version_label(&version.mod_name).to_owned();
        match package(version) {
            Ok(package) => {
                if let Contents::Bundles(bundles) = &package.contents {
                    if let Some(index) = known.get(bundles) {
                        // Several versions of one bundle: it gets the name it came with.
                        if let Some(own) = package_name(&package.folder) {
                            packages[*index].name = own;
                        }
                        continue;
                    }
                    known.insert(bundles.clone(), packages.len());
                }
                packages.push(package);
            }
            Err(error) => failed.push(Failed { name, error: error.to_string() }),
        }
    }
    (packages, failed)
}

/// What the package a version was cut from was called.
fn package_name(folder: &Path) -> Option<String> {
    let origin: Map<String, Value> = store::json(&store::owner(folder), filing::ORIGIN)?;
    Some(origin.get("source")?.as_str()?.trim().to_owned()).filter(|name| !name.is_empty())
}

fn package(version: &ModName) -> Result<Package> {
    let folder = service::resolve_mod(&version.character_name, &version.mod_name)?;
    let described = metadata::read_mod_metadata(&folder);
    let shown = Some(described.display_name().trim()).filter(|name| !name.is_empty());
    let name = shown.unwrap_or_else(|| layout::version_label(&version.mod_name)).to_owned();
    let bundles = identity::source_bundles(&folder);
    if !bundles.is_empty() {
        let size = bundles.iter().map(|bundle| Ok(fs::metadata(bundle)?.len())).sum::<Result<u64>>()?;
        return Ok(Package { name, folder, contents: Contents::Bundles(bundles), size });
    }
    let found = files::inspect(&folder)?;
    let pictures: Vec<_> = found
        .identities
        .into_iter()
        .filter(|file| file.bundle.is_empty() || ["chararts/", "skinpack/"].iter().any(|start| file.bundle.starts_with(start)))
        .filter(|file| matches!(files::extension(&file.target).as_str(), ".png" | ".skel" | ".atlas"))
        .map(|file| (file.path, file.target.rsplit(['/', '\\']).next().unwrap_or_default().to_owned()))
        .collect();
    ensure!(
        pictures.iter().any(|(_, target)| target.to_lowercase().ends_with(".png")),
        t!("desktop.ark.transfer.onlyHere")
    );
    let size = pictures.iter().filter_map(|(file, _)| Some(fs::metadata(file).ok()?.len())).sum();
    Ok(Package { name, folder, contents: Contents::Pictures(pictures), size })
}

/// The picture of a version, unless the manager drew it. AMR draws its own.
fn picture(folder: &Path) -> Option<(Vec<u8>, String)> {
    let owner = store::owner(folder);
    if matches!(store::get(&owner, thumbnails::MARK).ok()?, Some(StoreValue::Number(_))) {
        return None;
    }
    let selection = store::text(&owner, "selection").ok()??;
    if selection == preview_gallery::CUSTOM {
        return preview_gallery::stored_image(&owner).ok()?.map(|image| (image.bytes, image.format));
    }
    let file = preview_gallery::image_path(folder, &selection)?;
    Some((fs::read(&file).ok()?, files::extension(&files::file_name(&file)).trim_start_matches('.').to_owned()))
}

/// The author, the page and the notes as AMR reads them from a text beside a bundle.
fn notes(described: &Metadata) -> String {
    let author = described.text("author").trim();
    let page = described.text("sourceUrl").trim();
    let lines = [
        if author.is_empty() { String::new() } else { format!("作者：{author}") },
        page.to_owned(),
        described.notes().trim().to_owned(),
    ];
    lines.into_iter().filter(|line| !line.is_empty()).collect::<Vec<_>>().join("\n")
}

/// Something for an archive: a file of the library, or what was written down about a version.
enum Piece {
    File(PathBuf),
    Text(Vec<u8>),
}

impl Piece {
    fn size(&self) -> u64 {
        match self {
            Self::File(file) => fs::metadata(file).map_or(0, |data| data.len()),
            Self::Text(bytes) => bytes.len() as u64,
        }
    }
}

/// What goes along with the files of a package: the picture of the version, and its notes.
fn beside(package: &Package) -> Vec<(Piece, String)> {
    // Beside loose pictures another one would be taken for artwork.
    let picture = match package.contents {
        Contents::Bundles(_) => picture(&package.folder),
        Contents::Pictures(_) => None,
    };
    let notes = notes(&metadata::read_mod_metadata(&package.folder));
    let picture = picture.map(|(bytes, format)| (Piece::Text(bytes), format!("preview.{format}")));
    let notes = (!notes.is_empty()).then(|| (Piece::Text(notes.into_bytes()), "说明.txt".to_owned()));
    picture.into_iter().chain(notes).collect()
}

/// The files of a package by the names they get in an archive.
fn contents(package: &Package) -> Vec<(Piece, String)> {
    let pieces = match &package.contents {
        Contents::Bundles(bundles) => {
            // Each in a folder of its own, because they can have the same name.
            let place = |(index, bundle): (usize, &PathBuf)| {
                let name = files::file_name(bundle);
                let name = if bundles.len() > 1 { format!("{}/{name}", index + 1) } else { name };
                (Piece::File(bundle.clone()), name)
            };
            bundles.iter().enumerate().map(place).collect::<Vec<_>>()
        }
        Contents::Pictures(pictures) => {
            pictures.iter().map(|(file, name)| (Piece::File(file.clone()), name.clone())).collect()
        }
    };
    pieces.into_iter().chain(beside(package)).collect()
}

/// Writes an archive to `target`. Bundles and pictures are packed already, so nothing is
/// compressed again. `written` gets how much more there is.
fn archive(pieces: &[(Piece, String)], target: &Path, written: &mut dyn FnMut(u64), cancel: &CancelToken) -> Result<()> {
    let mut archive = ZipWriter::new(File::create(target).with_context(|| target.display().to_string())?);
    let mut buffer = vec![0; 1 << 18];
    for (piece, name) in pieces {
        let large = piece.size() >= u32::MAX.into();
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored).large_file(large);
        archive.start_file(name, options)?;
        let mut input: Box<dyn io::Read> = match piece {
            Piece::File(file) => Box::new(File::open(file).with_context(|| file.display().to_string())?),
            Piece::Text(bytes) => Box::new(bytes.as_slice()),
        };
        loop {
            cancel.check()?;
            let read = input.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            archive.write_all(&buffer[..read])?;
            written(read as u64);
        }
    }
    archive.finish()?.flush()?;
    Ok(())
}

fn write(package: &Package, folder: &Path, index: usize, cancel: &CancelToken) -> Result<Ready> {
    if let Contents::Bundles(bundles) = &package.contents
        && let [only] = bundles.as_slice()
        && files::extension(&files::file_name(only)) == ".ab"
        && beside(package).is_empty()
    {
        return Ok(Ready::Kept(only.clone()));
    }
    let temporary = Temporary(folder.join(format!("send-{index}-{}.zip", uuid::Uuid::new_v4())));
    archive(&contents(package), &temporary.0, &mut |_| {}, cancel)?;
    Ok(Ready::Written(temporary))
}

/// Writes versions to one archive the phone can import, each package in a folder of its own.
/// `progress` gets the bytes so far and how many there will be. The archive appears under its name
/// once it is complete.
///
/// AMR takes pictures beside game bundles for previews. Where there are bundles, versions made of
/// pictures are left out and come back in [`Sent::failed`].
pub fn write_archive(
    versions: &[ModName],
    target: &Path,
    progress: &mut dyn FnMut(u64, u64),
    cancel: &CancelToken,
) -> Result<Sent> {
    let (mut packages, mut failed) = packages(versions);
    let is_bundle = |package: &Package| matches!(package.contents, Contents::Bundles(_));
    if packages.iter().any(is_bundle) {
        let pictures = packages.extract_if(.., |package| !is_bundle(package));
        failed.extend(pictures.map(|package| Failed { name: package.name, error: t!("desktop.ark.transfer.picturesApart") }));
    }
    if packages.is_empty() {
        bail!(failed.first().map_or_else(|| t!("desktop.ark.transfer.onlyHere"), |first| first.error.clone()));
    }
    let mut folders = HashSet::new();
    let mut pieces = Vec::new();
    for package in &packages {
        let plain = described::folder_name(&package.name);
        let names = std::iter::once(plain.clone()).chain((2..).map(|number| format!("{plain} ({number})")));
        let free = names.into_iter().find(|name| folders.insert(name.to_lowercase())).unwrap_or(plain);
        pieces.extend(contents(package).into_iter().map(|(piece, name)| (piece, format!("{free}/{name}"))));
    }
    let total = pieces.iter().map(|(piece, _)| piece.size()).sum();
    let mut done = 0;
    progress(0, total);
    let mut written = |more: u64| {
        done += more;
        progress(done, total);
    };
    // Gone at the end, unless it was renamed.
    let temporary = Temporary(temporary_beside(target, "export"));
    archive(&pieces, &temporary.0, &mut written, cancel)?;
    fs::rename(&temporary.0, target).with_context(|| target.display().to_string())?;
    Ok(Sent { files: packages.len(), failed })
}
