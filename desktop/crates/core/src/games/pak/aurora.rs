//! Aurora, the loader Pak Mods run on. QAQR downloads the complete official portable archive on
//! request. The launcher and its engine stay together and neither ships with QAQR.

use std::{
    env, fs,
    io::{self, BufReader, Read},
};

use crate::{
    characters::skins::is_safe_path_segment,
    games::{
        genshin::diagnostics::is_x64_program, installed_programs, neverness, running_programs, silver_palace,
        update_versions,
    },
    install::{
        external::{AURORA, Staging, newer},
        mi_forks::ensure_plain,
    },
    json_store,
    net::{self, DownloadOptions},
    prelude::*,
    support::jobs::{self, JobProgress, JobSpec},
    system::windows::file_version,
    task::Solo,
};

pub const PAGE: &str = "https://github.com/Daturaxoxo/Aurora/releases/latest";
pub const EXECUTABLE: &str = "Aurora.exe";

/// Both games share the same quick-start settings and the same managed copy.
pub(super) static OPERATION: Solo = Solo::new();

fn root() -> PathBuf {
    paths::data_root().join("Aurora")
}

pub(super) fn managed() -> PathBuf {
    root().join("portable").join(EXECUTABLE)
}

pub fn find() -> Option<PathBuf> {
    let file = managed();
    if file.is_file() {
        return Some(file);
    }
    installed_programs::install_folder("Aurora").map(|folder| folder.join(EXECUTABLE)).filter(|file| file.is_file())
}

#[derive(Deserialize)]
struct Manifest {
    version: String,
}

/// The 2.4.1 launcher still has 2.0.0 in its Windows resources.
fn manifest_version(file: &Path) -> Option<String> {
    let manifest: Manifest = json_store::read(&file.with_file_name("manifest.json")).ok()?;
    update_versions::version(manifest.version.trim_start_matches('v')).map(str::to_owned)
}

pub(super) fn version(file: &Path) -> Option<String> {
    if !file.file_name()?.eq_ignore_ascii_case(EXECUTABLE) || !file.is_file() {
        return None;
    }
    manifest_version(file).or_else(|| file_version(file).filter(|v| v.numbers != [0; 4]).map(|v| v.text()))
}

/// The logs of the last starts, the newest first.
pub fn logs(program: &Path, count: usize) -> Vec<PathBuf> {
    let entries = fs::read_dir(program.with_file_name("Logs")).into_iter().flatten().flatten();
    let is_log = |name: &str| name.starts_with("aurora") && name.ends_with(".log");
    let logs = entries.filter(|entry| is_log(&entry.file_name().to_string_lossy().to_ascii_lowercase()));
    let mut logs: Vec<_> = logs.filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path()))).collect();
    logs.sort_by(|a, b| b.cmp(a));
    logs.into_iter().take(count).map(|(_, file)| file).collect()
}

fn invalid() -> Error {
    Error::msg(t!("desktop.packages.invalidAurora"))
}

fn unpack(archive: &Path, folder: &Path, version: &str, cancel: &CancelToken) -> Result<()> {
    let mut zip = zip::ZipArchive::new(BufReader::new(fs::File::open(archive)?))?;
    ensure!(zip.len() <= 4096, invalid());
    let mut left = 512_u64 << 20;
    for index in 0..zip.len() {
        cancel.check()?;
        let entry = zip.by_index(index)?;
        let name = entry.name().replace('\\', "/");
        let parts = name.strip_suffix('/').unwrap_or(&name).split('/');
        ensure!(!entry.is_symlink() && parts.into_iter().all(|p| p == p.trim() && is_safe_path_segment(p)), invalid());
        let path = folder.join(name);
        if entry.is_dir() {
            fs::create_dir_all(path)?;
            continue;
        }
        let size = entry.size();
        left = left.checked_sub(size).ok_or_else(invalid)?;
        fs::create_dir_all(path.parent().ok_or_else(invalid)?)?;
        let mut destination = fs::File::create_new(path)?;
        ensure!(io::copy(&mut entry.take(size + 1), &mut destination)? == size, invalid());
    }
    let program = folder.join(EXECUTABLE);
    ensure!(manifest_version(&program).as_deref() == Some(version) && is_x64_program(&program), invalid());
    Ok(())
}

fn idle() -> Result<()> {
    let names = [EXECUTABLE, neverness::paths::PROCESS, silver_palace::paths::PROCESS];
    ensure!(running_programs::running_programs(&names)?.is_empty(), t!("desktop.packages.closeAurora"));
    Ok(())
}

/// Only replace QAQR's folder, never a separately installed or hand-picked launcher.
pub(super) fn install(current: Option<&Path>) -> Result<()> {
    idle()?;
    let release = AURORA.check(false)?;
    let target = managed();
    let directory = target.parent().ok_or_else(invalid)?;
    ensure_plain(directory)?;
    for installed in current.and_then(version).into_iter().chain(version(&target)) {
        ensure!(!newer(&installed, &release.version), t!("desktop.packages.newer"));
    }
    let staging = Staging::new(directory)?;
    let archive = staging.0.join("AuroraPortable.zip");
    let incoming = staging.0.join("new");
    let cancel = CancelToken::new();
    let job = JobSpec::new("component-update", "downloads.jobs.kinds.componentUpdate")
        .value("name", "Aurora")
        .value("version", &release.version)
        .cancel(&cancel);
    jobs::track(job, |job| {
        let options = DownloadOptions::default().limit(256 << 20).sha256(&release.sha256);
        net::download_to_file(
            &release.url,
            &archive,
            options,
            |done, total| {
                job.progress(
                    JobProgress::phase("downloads.jobs.phases.download").of(done, total.unwrap_or_default()).bytes(),
                );
            },
            &cancel,
        )?;
        job.progress(JobProgress::phase("downloads.jobs.phases.install"));
        unpack(&archive, &incoming, &release.version, &cancel)?;
        idle()?;
        cancel.check()?;
        // Keep the previous folder outside staging until the new one is in place.
        let backup = crate::system::files::temporary_beside(directory, "previous");
        let previous = directory.exists();
        if previous {
            ensure!(target.is_file() && manifest_version(&target).is_some(), invalid());
            fs::rename(directory, &backup)?;
        }
        if let Err(error) = fs::rename(&incoming, directory) {
            if previous {
                fs::rename(&backup, directory).with_context(|| backup.display().to_string())?;
            }
            return Err(error.into());
        }
        if previous {
            let _ = fs::remove_dir_all(backup);
        }
        Ok(())
    })
}

/// Where Aurora keeps its settings. Tests leave the player's alone.
pub(super) fn app_data() -> PathBuf {
    if cfg!(test) { paths::profile_dir().join("appdata") } else { env::var_os("APPDATA").unwrap_or_default().into() }
}

/// Quick start skips Aurora's own window. The game's launcher can still appear. Aurora reads the selected game
/// and its folder at startup and keeps the settings in memory, so set both before starting it.
///
/// `game` is what Aurora calls the game.
pub fn select_game(game: &str, root: &Path) -> Result<()> {
    select_game_in(&app_data(), game, root)
}

type Fields = Map<String, Value>;

fn fields(value: Option<&Value>) -> Fields {
    value.and_then(Value::as_object).cloned().unwrap_or_default()
}

/// Changes what Aurora remembers of a game. A file that is there but cannot be read holds the player's settings.
fn change_profile(app_data: &Path, game: &str, change: impl FnOnce(&mut Fields, &mut Fields)) -> Result<()> {
    let file = app_data.join(r"Aurora\UserData\config.json");
    let mut config = match std::fs::read_to_string(&file) {
        Ok(text) => serde_json::from_str::<Fields>(&text).with_context(|| file.display().to_string())?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Map::new(),
        Err(error) => return Err(error).with_context(|| file.display().to_string()),
    };
    let before = config.clone();
    let mut games = fields(config.get("games"));
    let mut profile = fields(games.get(game));
    change(&mut config, &mut profile);
    if !profile.is_empty() || games.contains_key(game) {
        games.insert(game.into(), profile.into());
        config.insert("games".into(), games.into());
    }
    if config == before { Ok(()) } else { json_store::write_pretty(&file, &config) }
}

fn select_game_in(app_data: &Path, game: &str, root: &Path) -> Result<()> {
    change_profile(app_data, game, |config, profile| {
        profile.insert("game_path".into(), root.to_string_lossy().into());
        config.insert("selected_game".into(), game.into());
    })
}

const MODULES: &str = "custom_addons";
/// The switch above all modules.
const MODULES_ON: &str = "custom_addons_toggled";

/// Has Aurora load a module of the manager's along with the game, or takes it out of the list again. It copies
/// modules into the game at a start and removes them at its end.
///
/// The player's own modules load as they did. With their switch off, Aurora forgets the list for this start, and
/// reads their folder again when its window opens.
pub fn set_module(game: &str, name: &str, module: Option<&Path>) -> Result<()> {
    set_module_in(&app_data(), game, name, module)
}

fn set_module_in(app_data: &Path, game: &str, name: &str, module: Option<&Path>) -> Result<()> {
    change_profile(app_data, game, |_, profile| {
        let is_on = profile.get(MODULES_ON).and_then(Value::as_bool).unwrap_or(false);
        let listed: Vec<Value> = profile.get(MODULES).and_then(Value::as_array).cloned().unwrap_or_default();
        let is_ours = |item: &Value| {
            let file = item.as_str().map(Path::new).and_then(Path::file_name);
            file.is_some_and(|file| file.eq_ignore_ascii_case(name))
        };
        let had = listed.iter().any(is_ours);
        let mut kept: Vec<Value> = listed.into_iter().filter(|item| !is_ours(item)).collect();
        match module {
            Some(module) => {
                if !is_on {
                    kept.clear();
                }
                kept.push(module.to_string_lossy().into());
                profile.insert(MODULES_ON.into(), true.into());
            }
            None if had && is_on => {
                profile.insert(MODULES_ON.into(), (!kept.is_empty()).into());
            }
            None => return,
        }
        profile.insert(MODULES.into(), kept.into());
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn only_a_complete_portable_archive_of_the_announced_version_is_accepted() {
        use std::io::Write;
        let folder = tempfile::tempdir().unwrap();
        let archive = folder.path().join("release.zip");
        let build = |path: &str| {
            let mut zip = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
            let options = zip::write::SimpleFileOptions::default();
            zip.start_file("manifest.json", options).unwrap();
            zip.write_all(br#"{"version":"v2.4.1"}"#).unwrap();
            zip.start_file(path, options).unwrap();
            zip.write_all(&crate::games::genshin::diagnostics::tests::library("Aurora")).unwrap();
            zip.finish().unwrap();
        };
        let extract = |name: &str, version| unpack(&archive, &folder.path().join(name), version, &CancelToken::new());
        build(EXECUTABLE);
        extract("ok", "2.4.1").unwrap();
        assert!(extract("wrong", "2.4.2").is_err());
        build("../Aurora.exe");
        assert!(extract("bad", "2.4.1").is_err());
        assert!(!folder.path().join(EXECUTABLE).exists());
    }

    #[test]
    fn aurora_is_given_the_game_without_losing_any_other_setting() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join(r"Aurora\UserData\config.json");
        select_game_in(folder.path(), "sp", Path::new("D:/SP")).unwrap();
        assert_eq!(json_store::read::<Value>(&file).unwrap()["selected_game"], "sp");

        let theirs = json!({ "theme": "light", "selected_game": "nte",
            "games": { "nte": { "game_path": "N" }, "sp": { "engine_method": 2 } } });
        fs::write(&file, theirs.to_string()).unwrap();
        select_game_in(folder.path(), "sp", Path::new("D:/SP")).unwrap();
        assert_eq!(
            json_store::read::<Value>(&file).unwrap(),
            json!({ "theme": "light", "selected_game": "sp",
                "games": { "nte": { "game_path": "N" }, "sp": { "engine_method": 2, "game_path": "D:/SP" } } })
        );

        // A module of the manager's for one start, beside what the player has.
        let modules = |module: Option<&str>| {
            set_module_in(folder.path(), "sp", "SPF.asi", module.map(Path::new)).unwrap();
            let profile = json_store::read::<Value>(&file).unwrap()["games"]["sp"].clone();
            (profile["custom_addons"].clone(), profile["custom_addons_toggled"].clone())
        };
        assert_eq!(modules(None), (Value::Null, Value::Null));
        assert_eq!(modules(Some("D:/spf/SPF.asi")), (json!(["D:/spf/SPF.asi"]), json!(true)));
        assert_eq!(modules(None), (json!([]), json!(false)));
        let with = |list: Value, on: bool| {
            let mut config: Value = json_store::read(&file).unwrap();
            (config["games"]["sp"]["custom_addons"], config["games"]["sp"]["custom_addons_toggled"]) = (list, json!(on));
            fs::write(&file, config.to_string()).unwrap();
        };
        with(json!(["C:/own.asi", "C:/spf.asi"]), true);
        assert_eq!(modules(Some("D:/spf/SPF.asi")).0, json!(["C:/own.asi", "D:/spf/SPF.asi"]));
        assert_eq!(modules(None), (json!(["C:/own.asi"]), json!(true)));
        // What the player switched off does not start with ours.
        with(json!(["C:/own.asi"]), false);
        assert_eq!(modules(Some("D:/spf/SPF.asi")).0, json!(["D:/spf/SPF.asi"]));

        fs::write(&file, "{broken").unwrap();
        assert!(select_game_in(folder.path(), "sp", Path::new("D:/SP")).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "{broken");
    }
}
