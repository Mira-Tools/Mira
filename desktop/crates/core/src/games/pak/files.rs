//! Unreal Engine packages inside a Mod folder: which files belong together.

use std::{collections::BTreeMap, fs};

use crate::prelude::*;

const EXTENSIONS: [&str; 4] = [".pak", ".ucas", ".utoc", ".sig"];
const MAX_DEPTH: usize = 12;

/// A package: the files that share a name. The game mounts the `.pak`; with IoStore data beside it, both the table
/// (`.utoc`) and the data (`.ucas`) have to be there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Package {
    pub name: String,
    /// The folder below the Mod's.
    pub folder: PathBuf,
    /// Relative paths by extension, `.pak` and so on.
    pub files: BTreeMap<&'static str, PathBuf>,
    pub complete: bool,
    /// The author or another manager switched it off by its name.
    pub off: bool,
}

/// The name without the `.disabled` other managers append to switch a package off.
pub fn plain_name(name: &str) -> &str {
    match name.len().checked_sub(9).filter(|at| name.is_char_boundary(*at)) {
        Some(at) if name[at..].eq_ignore_ascii_case(".disabled") => &name[..at],
        _ => name,
    }
}

/// The name without its extension, and the extension if it is one of a package.
fn split(name: &str) -> Option<(&str, &'static str)> {
    let name = plain_name(name);
    let at = name.rfind('.').filter(|at| *at > 0)?;
    let extension = EXTENSIONS.into_iter().find(|extension| name[at..].eq_ignore_ascii_case(extension))?;
    Some((&name[..at], extension))
}

pub fn is_package_file(name: &str) -> bool {
    split(name).is_some()
}

fn walk(root: &Path, relative: &Path, depth: usize, visit: &mut impl FnMut(PathBuf, String)) {
    let Ok(entries) = fs::read_dir(root.join(relative)) else { return };
    for entry in entries.flatten() {
        let path = relative.join(entry.file_name());
        match entry.file_type() {
            Ok(kind) if kind.is_dir() && depth < MAX_DEPTH => walk(root, &path, depth + 1, visit),
            Ok(kind) if kind.is_file() => visit(path, entry.file_name().to_string_lossy().into_owned()),
            _ => {}
        }
    }
}

/// The packages of a Mod, in the order of their folders and names.
pub fn packages(folder: &Path) -> Vec<Package> {
    find(folder, 0)
}

/// The packages that go into the game. Of several versions only those that are not switched off, but a Mod that was
/// switched off as a whole goes by its folder here.
pub fn in_game(folder: &Path) -> Vec<Package> {
    let mut packages = packages(folder);
    packages.retain(|package| package.complete);
    if packages.iter().any(|package| !package.off) {
        packages.retain(|package| !package.off);
    }
    packages
}

/// The packages right in a folder, without those below it.
pub fn loose_packages(folder: &Path) -> Vec<Package> {
    find(folder, MAX_DEPTH)
}

fn find(folder: &Path, depth: usize) -> Vec<Package> {
    let mut found: BTreeMap<String, Package> = BTreeMap::new();
    walk(folder, Path::new(""), depth, &mut |path, name| {
        let Some((stem, extension)) = split(&name) else { return };
        let folder = path.parent().unwrap_or(Path::new("")).to_path_buf();
        let key = folder.join(stem).to_string_lossy().to_lowercase();
        let package = found
            .entry(key)
            .or_insert_with(|| Package { name: stem.to_owned(), folder, files: BTreeMap::new(), complete: false, off: true });
        // Of a file that is there switched on and off, the one switched on counts.
        if plain_name(&name) == name {
            package.off = false;
            package.files.insert(extension, path);
        } else {
            package.files.entry(extension).or_insert(path);
        }
    });
    found
        .into_values()
        .filter_map(|mut package| {
            let has = |extension| package.files.contains_key(extension);
            let (pak, table, data) = (has(".pak"), has(".utoc"), has(".ucas"));
            package.complete = pak && table == data;
            (pak || table || data).then_some(package)
        })
        .collect()
}

/// Whether the folder holds a package the game can load.
pub fn has_packages(folder: &Path) -> bool {
    packages(folder).iter().any(|package| package.complete)
}

/// The package that a file lying among others is part of.
pub fn package_of(file: &Path) -> Option<Package> {
    let name = file.file_name()?;
    if !is_package_file(&name.to_string_lossy()) || !file.is_file() {
        return None;
    }
    let is_part = |package: &Package| package.files.values().any(|part| part.as_os_str().eq_ignore_ascii_case(name));
    loose_packages(file.parent()?).into_iter().find(is_part)
}

/// The files to take along with a loose package: its own, and the manifest and pictures its author put beside it. In a
/// folder with more packages only what has the package's name is surely meant for it.
pub fn members(file: &Path) -> Option<Vec<PathBuf>> {
    const PICTURES: [&str; 6] = ["png", "jpg", "jpeg", "webp", "gif", "bmp"];
    let package = package_of(file)?;
    let folder = file.parent()?;
    let is_alone = loose_packages(folder).len() == 1;
    let names = [package.name.to_lowercase(), title(&package.name).to_lowercase()];
    let mut found: Vec<_> = package.files.values().map(|part| folder.join(part)).collect();
    walk(folder, Path::new(""), MAX_DEPTH, &mut |path, name| {
        let name = name.to_lowercase();
        let (stem, extension) = name.rsplit_once('.').unwrap_or((&name, ""));
        let is_named = |stem: &str| names.iter().any(|name| name == stem);
        let belongs = match extension {
            "ini" if name == "mod.ini" => is_alone && is_manifest(&folder.join(&path)),
            "ini" => stem.strip_suffix(".spf").is_some_and(|stem| is_alone || is_named(stem)),
            "json" => is_alone && name == "mod.json",
            _ if PICTURES.contains(&extension) => {
                is_named(stem) || is_alone && (stem.starts_with("preview") || stem.starts_with("cover"))
            }
            _ => false,
        };
        if belongs {
            found.push(folder.join(path));
        }
    });
    Some(found)
}

/// Other tools call their scripts `mod.ini` as well.
fn is_manifest(file: &Path) -> bool {
    let is_small = fs::metadata(file).is_ok_and(|data| data.len() < 4 << 20);
    let text = is_small.then(|| fs::read(file).ok()).flatten().unwrap_or_default();
    String::from_utf8_lossy(&text).lines().any(|line| {
        line.trim_start_matches('\u{feff}').trim_start().get(..5).is_some_and(|start| start.eq_ignore_ascii_case("[mod]"))
    })
}

/// The name of a package without what the engine reads from it: `pakchunk99-Alf_Dress_99_P` is `Alf_Dress`.
pub fn title(name: &str) -> &str {
    let without_end = |name: &'_ str, end: &str| -> Option<usize> {
        let at = name.len().checked_sub(end.len()).filter(|at| name.is_char_boundary(*at))?;
        name[at..].eq_ignore_ascii_case(end).then_some(at)
    };
    let mut title = name;
    if let Some(at) = without_end(title, "_P") {
        title = &title[..at];
        title = title.rsplit_once('_').filter(|(_, number)| number.parse::<u32>().is_ok()).map_or(title, |(rest, _)| rest);
    }
    for end in ["-WindowsClient", "-WindowsNoEditor", "-Windows"] {
        title = without_end(title, end).map_or(title, |at| &title[..at]);
    }
    if title.get(..8).is_some_and(|start| start.eq_ignore_ascii_case("pakchunk")) {
        let rest = title[8..].trim_start_matches(|letter: char| letter.is_ascii_digit());
        title = rest.strip_prefix(['-', '_']).unwrap_or(title);
    }
    // Authors put it in front to be loaded last.
    title = title.strip_prefix("zzz_").unwrap_or(title).trim();
    if title.is_empty() { name } else { title }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packages_are_grouped_with_their_companions_and_a_lone_pak_is_complete() {
        let folder = tempfile::tempdir().unwrap();
        let write = |name: &str, contents: &[u8]| {
            let file = folder.path().join(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, contents).unwrap();
        };
        let folder_of = |name: &str| folder.path().join(name);
        write("mod/Paks/A_P.pak", b"");
        write("mod/Paks/A_P.utoc", b"");
        write("mod/Paks/A_P.UCAS", b"");
        write("mod/B_P.pak.disabled", b"");
        write("mod/D_P.pak", b"");
        write("mod/D_P.pak.disabled", b"");
        write("mod/C_P.pak", b"");
        write("mod/C_P.utoc", b"");
        write("mod/readme.txt", b"");
        let mut found: Vec<_> =
            packages(&folder.path().join("mod")).into_iter().map(|item| (item.name, item.complete)).collect();
        found.sort();
        assert_eq!(found, [("A_P".into(), true), ("B_P".into(), true), ("C_P".into(), false), ("D_P".into(), true)]);
        let twice = packages(&folder.path().join("mod")).into_iter().find(|package| package.name == "D_P").unwrap();
        assert_eq!(twice.files[".pak"], Path::new("D_P.pak"));
        let names = |folder: &str| in_game(&folder_of(folder)).into_iter().map(|item| item.name).collect::<Vec<_>>();
        assert_eq!(names("mod"), ["D_P", "A_P"], "B is another version and C lacks a file");
        write("off/E_P.pak.disabled", b"");
        assert_eq!(names("off"), ["E_P"]);
        write("text/only.txt", b"");
        assert!(!has_packages(&folder.path().join("text")));
        assert_eq!(plain_name("薄荷.pak.Disabled"), "薄荷.pak");
    }

    #[test]
    fn a_loose_package_takes_along_only_what_is_meant_for_it() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let write = |name: &str, text: &str| crate::games::test_files::write(root, name, text);
        let names = |file: &str| -> Vec<String> {
            let found = members(&root.join(file)).unwrap_or_default();
            let mut names: Vec<_> = found.iter().map(|file| file.file_name().unwrap().to_string_lossy().into_owned()).collect();
            names.sort();
            names
        };
        for name in ["one/Coat_99_P.pak", "one/Coat_99_P.utoc", "one/Coat_99_P.ucas", "one/holiday.jpg", "one/setup.exe"] {
            write(name, "");
        }
        for name in ["one/preview.png", "one/coat.webp", "one/sub/preview.png"] {
            write(name, "");
        }
        write("one/mod.ini", "; for SPF\n[Mod] ; x\nid=coat");
        let all = ["Coat_99_P.pak", "Coat_99_P.ucas", "Coat_99_P.utoc", "coat.webp", "mod.ini", "preview.png"];
        assert_eq!(names("one/Coat_99_P.ucas"), all);
        // Whose manifest is it with two packages?
        write("one/Hat_P.pak", "");
        assert_eq!(names("one/Coat_99_P.pak"), ["Coat_99_P.pak", "Coat_99_P.ucas", "Coat_99_P.utoc", "coat.webp"]);
        assert_eq!(names("one/Hat_P.pak"), ["Hat_P.pak"]);
        assert!(names("one/setup.exe").is_empty() && names("one/missing_P.pak").is_empty());
    }

    #[test]
    fn a_title_leaves_out_what_only_the_engine_reads() {
        for (name, expected) in [
            ("Alf_99_P", "Alf"),
            ("zzz_FaessyDefaultBody_1_P", "FaessyDefaultBody"),
            ("pakchunk51-BenthamRibbon-WindowsClient_51_P", "BenthamRibbon"),
            ("Coat v2", "Coat v2"),
            ("99_P", "99"),
            ("_P", "_P"),
        ] {
            assert_eq!(title(name), expected);
        }
    }
}
