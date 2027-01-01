//! Puts the enabled Mods' packages into the game for one run and takes them out again.
//!
//! They go into one folder of the manager's own below `Content\Paks`; the game mounts packages from any folder there.
//! Links are used where both sides share a volume, copies otherwise. The library itself is never touched.

use std::{fs, io, time::Duration};

use super::{
    check::raised,
    files::{self, Package, plain_name},
};
use crate::{json_store, prelude::*};

const RECORD: &str = "deployment.json";
/// The code of the error when something else has the name of the manager's folder. The message is its path.
pub const TARGET_TAKEN: &str = "PAK_TARGET_TAKEN";

/// A Mod to put into the game.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeployedMod {
    pub character: String,
    pub name: String,
    pub path: PathBuf,
    /// How many places its packages go up in the order of loading. Only their names in the game's folder change.
    pub lift: u32,
}

/// What is in the game, written before anything is put there.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub target: PathBuf,
    #[serde(default)]
    pub files: usize,
    /// The folders of the Mods in the library as they were called at the start.
    #[serde(default)]
    pub mods: Vec<PathBuf>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Deployed {
    pub files: usize,
    /// The names of Mods that were left out in whole or in part, for packages that are not complete.
    pub skipped: Vec<String>,
}

/// The files of a package keep a name in common.
fn name_in_game(package: &Package, file: &Path, lift: u32) -> String {
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let extension = plain_name(&name).rsplit_once('.').map_or("", |(_, extension)| extension);
    if lift == 0 { plain_name(&name).to_owned() } else { format!("{}.{extension}", raised(&package.name, lift)) }
}

fn is_real_folder(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|data| data.is_dir() && !data.file_type().is_symlink())
}

fn place(source: &Path, target: &Path) -> io::Result<()> {
    if let Some(folder) = target.parent() {
        fs::create_dir_all(folder)?;
    }
    match fs::hard_link(source, target) {
        // Another volume or a file system without links.
        Err(error) if !matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::AlreadyExists) => {
            fs::copy(source, target).map(|_| ())
        }
        result => result,
    }
}

/// Removes a folder and what is in it. A scanner may hold a file for a moment.
fn remove_folder(folder: &Path) -> io::Result<()> {
    let mut attempt = 0;
    loop {
        match fs::remove_dir_all(folder) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                attempt += 1;
                if attempt > 4 {
                    return Err(error);
                }
                std::thread::sleep(Duration::from_millis(250 * attempt));
            }
            _ => return Ok(()),
        }
    }
}

/// `state` is the folder with the record. `folder` is the manager's own below `Paks`.
#[derive(Clone, Debug)]
pub struct Deployment {
    state: PathBuf,
    folder: &'static [&'static str],
}

impl Deployment {
    pub fn new(state: PathBuf, folder: &'static [&'static str]) -> Self {
        Self { state, folder }
    }

    fn record(&self) -> PathBuf {
        self.state.join(RECORD)
    }

    /// The name of the manager's folder among those of others.
    pub fn folder_name(&self) -> &'static str {
        self.folder.last().copied().unwrap_or_default()
    }

    pub fn read(&self) -> Option<Record> {
        json_store::read(&self.record()).ok()
    }

    /// Only a folder with the manager's own name below a `Paks` folder is ever removed.
    fn is_own(&self, target: &Path) -> bool {
        let mut parts = target.components().rev().map(|part| part.as_os_str());
        target.is_absolute()
            && self.folder.iter().rev().all(|own| parts.next().is_some_and(|part| part == *own))
            && parts.next().is_some_and(|part| part.eq_ignore_ascii_case("paks"))
    }

    /// Takes everything out of the game and returns how many files that were.
    pub fn clear(&self) -> Result<usize> {
        let Some(current) = self.read() else { return Ok(0) };
        let own = self.is_own(&current.target);
        // Never through a link.
        if own && is_real_folder(&current.target) {
            remove_folder(&current.target)?;
        }
        if own {
            // The folders around it stay when they hold anything else.
            for folder in current.target.ancestors().skip(1).take(self.folder.len() - 1) {
                let _ = fs::remove_dir(folder);
            }
        }
        match fs::remove_file(self.record()) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error.into()),
            _ => Ok(current.files),
        }
    }

    pub fn deploy(&self, paks: &Path, mods: &[DeployedMod]) -> Result<Deployed> {
        self.clear()?;
        let target = self.folder.iter().fold(paks.to_path_buf(), |path, part| path.join(part));
        if fs::symlink_metadata(&target).is_ok() {
            if !is_real_folder(&target) {
                return Err(coded(TARGET_TAKEN, target.display().to_string()));
            }
            remove_folder(&target)?;
        }
        let mut record = Record { target: target.clone(), files: 0, mods: mods.iter().map(|item| item.path.clone()).collect() };
        // Written before anything is put in, so an interrupted run is still taken out.
        json_store::write_pretty(&self.record(), &record)?;
        let mut skipped = Vec::new();
        for item in mods {
            let found = files::in_game(&item.path);
            if found.is_empty() || files::packages(&item.path).iter().any(|package| !package.complete) {
                skipped.push(item.name.clone());
            }
            let base = target.join(format!("{} - {}", item.character, item.name));
            for package in &found {
                for relative in package.files.values() {
                    let target = base.join(relative.with_file_name(name_in_game(package, relative, item.lift)));
                    place(&item.path.join(relative), &target).with_context(|| relative.display().to_string())?;
                    record.files += 1;
                }
            }
        }
        json_store::write_pretty(&self.record(), &record)?;
        Ok(Deployed { files: record.files, skipped })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::test_files::{list, write};

    const FOLDER: &[&str] = &["MOD", "QAQR"];

    #[test]
    fn mods_go_into_one_folder_of_the_game_and_leave_nothing_behind() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        write(root, "game/Paks/base.pak", "");
        write(root, "game/Paks/MOD/mine.pak", "");
        write(root, "lib/Mint/Dress/x_P.pak", "one");
        write(root, "lib/Mint/Dress/sub/y_P.pak", "two");
        write(root, "lib/Mint/Dress/sub/z_P.pak.disabled", "another version");
        write(root, "lib/Mint/Dress/preview.png", "");
        write(root, "lib/Mint/Broken/z_P.pak", "");
        write(root, "lib/Mint/Broken/z_P.ucas", "");
        let deployment = Deployment::new(root.join("state"), FOLDER);
        let mods = ["Dress", "Broken"].map(|name| DeployedMod {
            character: "Mint".into(),
            name: name.into(),
            path: root.join("lib/Mint").join(name),
            lift: 0,
        });
        let result = deployment.deploy(&root.join(r"game\Paks"), &mods).unwrap();
        assert_eq!(result, Deployed { files: 2, skipped: vec!["Broken".into()] });
        assert_eq!(
            list(&root.join("game/Paks/MOD/QAQR")),
            ["Mint - Dress", "Mint - Dress/sub", "Mint - Dress/sub/y_P.pak", "Mint - Dress/x_P.pak"]
        );
        // A new instance is what a restarted manager has: only the record tells it what to take out.
        assert_eq!(Deployment::new(root.join("state"), FOLDER).clear().unwrap(), 2);
        assert_eq!(list(&root.join("game")), ["Paks", "Paks/MOD", "Paks/MOD/mine.pak", "Paks/base.pak"]);
        assert_eq!(fs::read_to_string(root.join("lib/Mint/Dress/x_P.pak")).unwrap(), "one");
    }

    #[test]
    fn a_mod_goes_above_the_updates_of_the_game_with_its_packages_in_order() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        for name in ["Base_P.pak", "Base_P.utoc", "Base_P.ucas", "More_2_P.pak", "plain.pak"] {
            write(root, &format!("lib/Coat/{name}"), "");
        }
        let item = DeployedMod { character: "Mint".into(), name: "Coat".into(), path: root.join("lib/Coat"), lift: 34 };
        Deployment::new(root.join("state"), FOLDER).deploy(&root.join(r"game\Paks"), &[item]).unwrap();
        let expected = ["Base_34_P.pak", "Base_34_P.ucas", "Base_34_P.utoc", "More_36_P.pak", "plain.pak"];
        assert_eq!(list(&root.join("game/Paks/MOD/QAQR/Mint - Coat")), expected);
        assert!(root.join("lib/Coat/Base_P.pak").exists());
    }

    #[test]
    fn a_record_that_names_another_folder_never_has_it_deleted() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let kept = write(root, "elsewhere/keep.pak", "");
        let record = Record { target: root.join("elsewhere"), files: 1, ..Default::default() };
        json_store::write(&root.join("state/deployment.json"), &record).unwrap();
        Deployment::new(root.join("state"), FOLDER).clear().unwrap();
        assert!(kept.exists());
    }
}
