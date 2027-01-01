//! Archives inside an unpacked package.
//!
//! Each is unpacked into a folder of its name, where it lay, and then removed: the package is a
//! copy. For Arknights the content decides what a file is, so every archive is opened. For other
//! games an archive beside scripts and meshes is part of the Mod, and only a package that holds
//! nothing but archives is a wrapping.

use std::fs;

use super::{batch_scan::LARGE_ARCHIVE_BYTES, folder::Folder};
use crate::{
    archives::{
        extract::{self, ExtractOptions, PASSWORD_REQUIRED, Purpose, extension},
        hints,
    },
    games::definitions::ARKNIGHTS,
    prelude::*,
    system,
};

/// How many levels below the package itself are opened.
const LEVELS: usize = 2;
const MOST: usize = 200;

pub(super) struct Options<'a> {
    pub game_id: &'a str,
    /// Tried on a locked archive, in this order, after the ones its own author left.
    pub passwords: &'a dyn Fn() -> Vec<String>,
    /// Told the name of the archive that stays locked.
    pub locked: &'a dyn Fn(&str),
    pub cancel: &'a task::CancelToken,
}

/// What was found inside.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Opened {
    /// The package was a wrapping around several archives, each a Mod of its own.
    pub several: bool,
    /// The password one of them was opened with.
    pub password: Option<String>,
    /// Archives that could not be read. They are left out.
    pub failed: Vec<String>,
}

fn is_archive(name: &str) -> bool {
    matches!(extension(Path::new(name)).as_str(), "zip" | "rar" | "7z")
}

/// A text or a picture that says something about a package and is no part of a Mod by itself.
fn is_note(name: &str) -> bool {
    const KINDS: [&str; 19] = [
        "txt", "md", "url", "html", "htm", "mht", "pdf", "doc", "docx", "rtf", "lnk", "nfo", "png", "jpg", "jpeg", "webp", "gif",
        "bmp", "avif",
    ];
    let lower = name.to_lowercase();
    // Artwork of Arknights has the names of the game.
    KINDS.contains(&extension(Path::new(name)).as_str()) && !lower.contains("char_") && !lower.starts_with("avg_")
}

fn files_below(folder: &Folder, found: &mut Vec<PathBuf>) {
    found.extend(folder.files().iter().map(|name| folder.path.join(name)));
    folder.folders().iter().for_each(|child| files_below(child, found));
}

/// The archives to open in a folder.
fn archives(folder: &Folder, game_id: &str) -> Vec<PathBuf> {
    let mut files = Vec::new();
    files_below(folder, &mut files);
    let name = |file: &PathBuf| file.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let (archives, others): (Vec<_>, Vec<_>) = files.into_iter().partition(|file| is_archive(&name(file)));
    if game_id == ARKNIGHTS || others.iter().all(|file| is_note(&name(file))) { archives } else { Vec::new() }
}

/// A folder for the contents beside the archive.
fn place_of(archive: &Path) -> PathBuf {
    let stem = archive.file_stem().unwrap_or_default().to_string_lossy();
    let stem = stem.trim().trim_end_matches('.');
    let stem = if stem.is_empty() { "Mod" } else { stem };
    let names = std::iter::once(stem.to_owned()).chain((2..).map(|number| format!("{stem} ({number})")));
    let mut free = names.map(|name| archive.with_file_name(name)).filter(|folder| !folder.exists());
    free.next().unwrap_or_else(|| archive.with_extension("unpacked"))
}

/// Opens what is inside `root`. Fails with [`PASSWORD_REQUIRED`] when no password fits one.
pub(super) fn open(root: &Path, options: &Options) -> Result<Opened> {
    let mut opened = Opened::default();
    let (mut count, mut total) = (0, 0);
    let mut first_error = None;
    let mut folders = vec![root.to_path_buf()];
    for level in 0..LEVELS {
        let found: Vec<_> = folders.iter().flat_map(|folder| archives(&Folder::new(folder), options.game_id)).collect();
        if found.is_empty() {
            break;
        }
        count += found.len();
        ensure!(count <= MOST, t!("desktop.import.nested.tooMany", count = MOST));
        if level == 0 {
            let beside = Folder::new(root);
            let wrapped = beside.files().iter().all(|name| is_archive(name) || is_note(name));
            opened.several = wrapped && found.len() > 1;
        }
        folders.clear();
        for archive in found {
            let place = place_of(&archive);
            let name = archive.file_name().unwrap_or_default().to_string_lossy();
            match unpack(&archive, &place, options) {
                Ok(password) => {
                    opened.password = opened.password.take().or(password);
                    total += size_of_files(&place);
                    ensure!(total <= LARGE_ARCHIVE_BYTES, t!("desktop.import.nested.tooLarge"));
                    folders.push(place);
                }
                Err(error) if error_code(&error) == Some(PASSWORD_REQUIRED) => {
                    (options.locked)(&name);
                    return Err(error);
                }
                Err(error) if is_canceled(&error) => return Err(error),
                Err(error) => {
                    warn!("{} inside a package was not unpacked: {error:#}", archive.display());
                    let _ = fs::remove_dir_all(&place);
                    opened.failed.push(name.clone().into_owned());
                    first_error.get_or_insert(error);
                }
            }
            fs::remove_file(&archive)?;
        }
    }
    if count == 0 {
        return Ok(opened);
    }
    if let Some(error) = first_error.filter(|_| !system::files::directory_has_any_file(root)) {
        return Err(error);
    }
    opened.several &= Folder::new(root).visible_folders().filter(|folder| folder.has_files()).count() > 1;
    // The folder of an only archive says nothing the package did not say.
    extract::flatten_single_subfolder(root);
    Ok(opened)
}

fn size_of_files(folder: &Path) -> u64 {
    let files = walkdir::WalkDir::new(folder).into_iter().flatten().filter(|entry| entry.file_type().is_file());
    files.filter_map(|entry| Some(entry.metadata().ok()?.len())).sum()
}

/// Returns the password that fitted, if one was needed.
fn unpack(archive: &Path, place: &Path, options: &Options) -> Result<Option<String>> {
    options.cancel.check()?;
    let attempt = |password: Option<&str>| {
        // Nothing of a failed attempt may be left among the files.
        let _ = fs::remove_dir_all(place);
        let password = password.map(str::to_owned);
        extract::extract(archive, place, &ExtractOptions { purpose: Purpose::Batch, password, cancel: options.cancel.clone(), flatten: true })
    };
    let locked = match attempt(None) {
        Ok(()) => return Ok(None),
        Err(error) if error_code(&error) == Some(PASSWORD_REQUIRED) => error,
        Err(error) => return Err(error),
    };
    let known = (options.passwords)().into_iter().chain(hints::supplied(archive).unwrap_or_default());
    let mut tried = Vec::new();
    for password in known {
        if password.is_empty() || tried.contains(&password) {
            continue;
        }
        match attempt(Some(&password)) {
            Ok(()) => return Ok(Some(password)),
            Err(error) if error_code(&error) == Some(PASSWORD_REQUIRED) => tried.push(password),
            Err(error) => return Err(error),
        }
    }
    let _ = fs::remove_dir_all(place);
    Err(locked)
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Write as _};

    use ::zip::{ZipWriter, write::SimpleFileOptions};

    use super::*;
    use crate::{archives::disguised::pack, games::definitions::ENDFIELD};

    fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, contents) in files {
            writer.start_file(*name, SimpleFileOptions::default()).unwrap();
            writer.write_all(contents).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn package(files: &[(&str, &[u8])]) -> tempfile::TempDir {
        let folder = tempfile::tempdir().unwrap();
        for (name, contents) in files {
            let file = folder.path().join(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, contents).unwrap();
        }
        folder
    }

    fn open(folder: &Path, game_id: &str, passwords: &[&str]) -> Result<Opened> {
        let passwords = || passwords.iter().map(|password| (*password).to_owned()).collect();
        super::open(folder, &Options { game_id, passwords: &passwords, locked: &|_| {}, cancel: &task::CancelToken::new() })
    }

    fn files(folder: &Path) -> Vec<String> {
        let entries = walkdir::WalkDir::new(folder).into_iter().flatten().filter(|entry| entry.file_type().is_file());
        let relative = |entry: walkdir::DirEntry| entry.path().strip_prefix(folder).unwrap().to_string_lossy().replace('\\', "/");
        let mut files: Vec<_> = entries.map(relative).collect();
        files.sort();
        files
    }

    #[test]
    fn archives_are_opened_two_levels_deep() {
        let third = zip(&[("d.ab", b"d")]);
        let second = zip(&[("c.ab", b"c"), ("third.zip", &third)]);
        let first = zip(&[("b.ab", b"b"), ("second.zip", &second)]);
        let folder = package(&[("a.ab", b"a"), ("sub/first.zip", &first), ("damaged.7z", b"text")]);
        let opened = open(folder.path(), ARKNIGHTS, &[]).unwrap();
        assert_eq!(files(folder.path()), ["a.ab", "sub/first/b.ab", "sub/first/second/c.ab", "sub/first/second/third.zip"]);
        assert_eq!((opened.several, opened.failed.as_slice()), (false, ["damaged.7z".to_owned()].as_slice()));
    }

    #[test]
    fn a_wrapping_around_archives_is_several_mods() {
        let (one, two) = (zip(&[("One/mod.ini", b"")]), zip(&[("mod.ini", b""), ("Textures/a.dds", b"")]));
        let inside: [(&str, &[u8]); 4] = [("one.zip", &one), ("two.zip", &two), ("说明.txt", b"x"), ("预览.png", b"x")];
        let folder = package(&inside);
        assert!(open(folder.path(), ENDFIELD, &[]).unwrap().several);
        assert_eq!(files(folder.path()), ["one/mod.ini", "two/Textures/a.dds", "two/mod.ini", "说明.txt", "预览.png"]);
        // Beside a script an archive belongs to the Mod.
        let folder = package(&[("one.zip", &one), ("mod.ini", b"")]);
        assert_eq!(open(folder.path(), ENDFIELD, &[]).unwrap(), Opened::default());
        assert_eq!(files(folder.path()), ["mod.ini", "one.zip"]);
        // One alone is the package itself.
        let folder = package(&[("one.zip", &one)]);
        assert!(!open(folder.path(), ENDFIELD, &[]).unwrap().several);
        assert_eq!(files(folder.path()), ["mod.ini"]);
    }

    #[test]
    fn a_locked_archive_takes_a_known_password_or_asks() {
        let folder = package(&[("a.ab", b"a")]);
        pack(["a", "locked.7z", "a.ab", "-pinner"], Some(folder.path())).unwrap();
        let locked = open(folder.path(), ARKNIGHTS, &["outer"]).unwrap_err();
        assert_eq!(error_code(&locked), Some(PASSWORD_REQUIRED));
        assert_eq!(files(folder.path()), ["a.ab", "locked.7z"]);
        assert_eq!(open(folder.path(), ARKNIGHTS, &["outer", "inner"]).unwrap().password.as_deref(), Some("inner"));
        assert_eq!(files(folder.path()), ["a.ab", "locked/a.ab"]);
    }

    #[test]
    fn a_package_of_very_many_archives_is_refused() {
        let empty = zip(&[("a.ab", b"a")]);
        let names: Vec<_> = (0..=MOST).map(|number| format!("{number}.zip")).collect();
        let inside: Vec<(&str, &[u8])> = names.iter().map(|name| (name.as_str(), empty.as_slice())).collect();
        assert!(open(package(&inside).path(), ARKNIGHTS, &[]).is_err());
    }
}
