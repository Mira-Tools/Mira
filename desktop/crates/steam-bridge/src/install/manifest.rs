//! Steam validates the default executable before expanding %command%. The file in
//! the library is a copy of the publisher's starter. The bridge lives in its own home.
use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use chrono::Utc;
use serde_json::{Map, Value, json};
use uuid::Uuid;

use super::files::{Changes, no_links, remove_file};
use crate::{model::*, steam};

const MARKER: &str = ".endfield-steam-bridge";
pub(super) const BRIDGE: &str = "steam-bridge.exe";

pub(super) fn read(path: &Path) -> Result<Value> {
    Ok(steam::parse(&fs::read_to_string(path)?)?["appstate"].take())
}

pub(super) fn managed(profile: Profile, manifest: &Value) -> Result<()> {
    ensure!(
        manifest["installdir"]
            .as_str()
            .is_some_and(|name| name.eq_ignore_ascii_case(&profile.directory()))
            && manifest["appid"].as_str() == Some(&profile.app_id.to_string()),
        "Steam 安装记录已更改，已保留当前文件。请检查游戏的安装目录。"
    );
    Ok(())
}

fn starter(state: &Installation) -> PathBuf {
    let exe = if state.steam_executable.is_empty() {
        &state.executable
    } else {
        &state.steam_executable
    };
    state.bridge_directory.join(exe)
}

fn marker(state: &Installation) -> Result<()> {
    ensure!(
        !state.token.is_empty()
            && fs::read_to_string(state.bridge_directory.join(MARKER))? == state.token,
        "桥接目录标记不匹配，已保留目录：{}",
        state.bridge_directory.display()
    );
    Ok(())
}

// A saved installation names files that will be replaced or deleted. Check them
// against Steam's libraries and the profile before using the record.
pub(super) fn validate(profile: Profile, home: &Path, state: &Installation) -> Result<()> {
    let apps = state
        .manifest_path
        .parent()
        .context("Steam 安装记录路径无效")?;
    let id = if state.game_id.is_empty() {
        "endfield"
    } else {
        &state.game_id
    };
    let folder = state
        .native_folder
        .clone()
        .unwrap_or_else(|| profile.directory());
    ensure!(
        steam::discovery::valid_folder(&folder)
            && (state.native_folder.is_none()
                || profile.generic() && !folder.eq_ignore_ascii_case(&profile.directory())),
        "Steam 游戏目录无效"
    );
    ensure!(
        Profile::get(id, state.app_id)? == profile
            && state.steam_root.is_absolute()
            && steam::libraries(&state.steam_root)?
                .iter()
                .any(|root| same(&root.join("steamapps"), apps))
            && same(&apps.join(profile.manifest_name()), &state.manifest_path)
            && same(&apps.join("common").join(&folder), &state.bridge_directory)
            && (state.runtime_executable.as_os_str().is_empty()
                || same(&state.runtime_executable, &home.join("app").join(BRIDGE))),
        "本地桥接记录路径不正确，已停止修改。"
    );
    if state.executable != BRIDGE {
        profile.validate_executable(&state.executable)?;
    }
    if !state.steam_executable.is_empty() {
        profile.validate_executable(&state.steam_executable)?;
    }
    for backup in [
        &state.original_manifest_backup,
        &state.managed_manifest_backup,
        &state.previous_manifest_backup,
    ] {
        if !backup.as_os_str().is_empty() {
            ensure!(
                backup
                    .parent()
                    .and_then(Path::parent)
                    .is_some_and(|p| same(p, &home.join("backups"))),
                "Steam 安装记录备份路径无效。"
            );
            no_links(backup)?;
        }
    }
    no_links(&starter(state))?;
    no_links(&state.manifest_path)?;
    no_links(&home.join("app").join(BRIDGE))?;
    if state.native_folder.is_none()
        && state.bridge_directory.try_exists()?
        && !already_removed(state)
    {
        marker(state)?;
    }
    Ok(())
}

fn already_removed(state: &Installation) -> bool {
    state.phase == "restoring"
        && !state.bridge_directory.join(MARKER).exists()
        && !starter(state).exists()
}

fn legacy(profile: Profile, path: &Path) -> Result<bool> {
    if profile.id != "endfield" || read(path)?["installdir"] != "Endfield CN Bridge" {
        return Ok(false);
    }
    let exe = path
        .with_file_name("common")
        .join("Endfield CN Bridge")
        .join("Endfield.exe");
    if !exe.is_file() {
        return Ok(false);
    }
    // Old EndfieldCN executables store their assembly name in the CLR metadata.
    let bytes = fs::read(exe)?;
    Ok(bytes.windows(4).any(|part| part == b"BSJB")
        && bytes
            .split(|&b| b == 0)
            .any(|s| matches!(s, b"EndfieldCN" | b"EndfieldCNV2" | b"EndfieldCNV3")))
}

pub(super) fn new_state(
    profile: Profile,
    home: &Path,
    config: &RuntimeConfig,
    path: &Path,
    metadata: &Metadata,
) -> Result<Installation> {
    let native =
        steam::discovery::native_folder(&config.steam_root, profile, &metadata.executable)?;
    let directory = native
        .clone()
        .unwrap_or_else(|| path.with_file_name("common").join(profile.directory()));
    ensure!(
        native.is_some() || !directory.try_exists()?,
        "桥接目录已存在，请先检查旧安装：{}",
        directory.display()
    );
    let backup = home.join("backups").join(format!(
        "{}-{}",
        Utc::now().format("%Y%m%d-%H%M%S"),
        Uuid::new_v4().simple()
    ));
    Ok(Installation {
        game_id: profile.id.into(),
        app_id: profile.app_id,
        steam_name: metadata.name.clone(),
        native_folder: native.and_then(|p| p.file_name()?.to_str().map(str::to_owned)),
        channel_id: config.channel_id.clone(),
        version: VERSION.into(),
        steam_root: config.steam_root.clone(),
        manifest_path: path.into(),
        original_manifest_backup: backup.join("original.acf"),
        previous_manifest_backup: backup.join("previous.acf"),
        managed_manifest_backup: backup.join("managed.acf"),
        bridge_directory: directory,
        token: Uuid::new_v4().simple().to_string(),
        task_name: config.task_name.clone(),
        was_installed: path.is_file() && !legacy(profile, path)?,
        phase: "prepared".into(),
        executable: BRIDGE.into(),
        runtime_executable: home.join("app").join(BRIDGE),
        steam_executable: profile.validate_executable(&metadata.executable)?,
        ..Default::default()
    })
}

pub(super) fn prepare(changes: &mut Changes, home: &Path, state: &Installation) -> Result<()> {
    if state.native_folder.is_some() {
        return changes.write(&home.join("installation.json"), &serde_json::to_vec(state)?);
    }
    if state.manifest_path.try_exists()? {
        changes.copy(&state.manifest_path, &state.previous_manifest_backup)?;
        if state.was_installed {
            changes.copy(
                &state.previous_manifest_backup,
                &state.original_manifest_backup,
            )?;
        }
    }
    changes.write(&home.join("installation.json"), &serde_json::to_vec(state)?)?;
    ensure!(!state.bridge_directory.try_exists()?, "桥接目录已存在。");
    changes.write(&state.bridge_directory.join(MARKER), state.token.as_bytes())
}

pub(super) fn commit(
    changes: &mut Changes,
    profile: Profile,
    home: &Path,
    state: &mut Installation,
    source: &Path,
    metadata: &Metadata,
) -> Result<()> {
    if state.native_folder.is_some() {
        ensure!(
            steam::discovery::native_folder(&state.steam_root, profile, &metadata.executable)?
                .is_some_and(|dir| same(&dir, &state.bridge_directory)),
            "Steam 安装目录已变化，请重新设置"
        );
        state.phase = "enabled".into();
        return changes.write(&home.join("installation.json"), &serde_json::to_vec(state)?);
    }
    marker(state)?;
    let target = starter(state);
    changes.copy(source, &target)?;
    let depots = metadata
        .depots
        .iter()
        .map(|(key, id)| (key.clone(), json!({"manifest":id,"size":"0"})))
        .collect::<Map<_, _>>();
    let name = if state.steam_name.is_empty() {
        profile.steam_name
    } else {
        &state.steam_name
    };
    let data = steam::render(&json!({"AppState": {
        "appid":profile.app_id.to_string(), "Universe":"1", "name":name, "StateFlags":"4",
        "installdir":profile.directory(), "LastUpdated":Utc::now().timestamp().to_string(),
        "SizeOnDisk":fs::metadata(target)?.len().to_string(), "buildid":metadata.build, "LastOwner":state.steam_id.to_string(),
        "UpdateResult":"0", "BytesToDownload":"0", "BytesDownloaded":"0", "BytesToStage":"0", "BytesStaged":"0",
        "AutoUpdateBehavior":"1", "AllowOtherDownloadsWhileRunning":"0", "ScheduledAutoUpdate":"0",
        "InstalledDepots":depots, "UserConfig":{"language":"schinese"}, "MountedConfig":{"language":"schinese"}
    }}));
    changes.write(&state.managed_manifest_backup, data.as_bytes())?;
    changes.write(&state.manifest_path, data.as_bytes())?;
    state.phase = "enabled".into();
    changes.write(&home.join("installation.json"), &serde_json::to_vec(state)?)
}

pub(super) fn restore(profile: Profile, home: &Path, state: &mut Installation) -> Result<()> {
    validate(profile, home, state)?;
    if state.native_folder.is_some() {
        state.phase = "restoring".into();
        return save(&home.join("installation.json"), state);
    }
    ensure!(
        matches!(state.phase.as_str(), "enabled" | "restoring" | "prepared"),
        "无法识别 Steam 桥接记录。"
    );
    ensure!(
        !state.was_installed || state.original_manifest_backup.is_file(),
        "缺少原始 Steam 安装记录备份。"
    );
    if state.manifest_path.is_file() {
        // A retry after a failed task deletion may already have restored the original file.
        let previous = if state.was_installed {
            &state.original_manifest_backup
        } else {
            &state.previous_manifest_backup
        };
        let unchanged = state.phase != "enabled"
            && previous.is_file()
            && fs::read(previous)? == fs::read(&state.manifest_path)?;
        if !unchanged {
            managed(profile, &read(&state.manifest_path)?)?;
        }
    }
    state.phase = "restoring".into();
    save(&home.join("installation.json"), state)?;
    if state.was_installed {
        let mut changes = Changes::default();
        changes.copy(&state.original_manifest_backup, &state.manifest_path)?;
        changes.commit();
    } else {
        remove_file(&state.manifest_path)?;
    }
    let dir = &state.bridge_directory;
    if dir.try_exists()? && !already_removed(state) {
        let exe = starter(state);
        remove_file(&exe)?;
        for parent in exe
            .ancestors()
            .skip(1)
            .take_while(|parent| !same(parent, dir))
        {
            let _ = fs::remove_dir(parent);
        }
        remove_file(&dir.join(MARKER))?;
        // User files may remain.
        let _ = fs::remove_dir(dir);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_game_already_installed_by_steam_keeps_its_original_files() -> Result<()> {
        let root = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR"))?;
        let home = root.path().join("bridge");
        let profile = Profile::get("new-game", 98765)?;
        let steam = root.path().join("Steam");
        let apps = steam.join("steamapps");
        let path = apps.join(profile.manifest_name());
        let real = apps.join(r"common\New Game\win64\Game.exe");
        fs::create_dir_all(real.parent().unwrap())?;
        fs::write(&real, "original executable")?;
        let original = r#""AppState" { "appid" "98765" "installdir" "New Game" "custom" "keep" }"#;
        fs::write(&path, original)?;
        let config = RuntimeConfig {
            steam_root: steam,
            game: real.clone(),
            ..Default::default()
        };
        let meta = Metadata {
            name: "New Game".into(),
            executable: r"win64\Game.exe".into(),
            build: "17".into(),
            ..Default::default()
        };
        let mut state = new_state(profile, &home, &config, &path, &meta)?;
        assert_eq!(state.native_folder.as_deref(), Some("New Game"));
        validate(profile, &home, &state)?;
        let mut changes = Changes::default();
        prepare(&mut changes, &home, &state)?;
        commit(&mut changes, profile, &home, &mut state, &real, &meta)?;
        changes.commit();
        assert_eq!(fs::read_to_string(&path)?, original);
        assert!(!state.bridge_directory.join(MARKER).exists());
        fs::write(&path, original.replace("keep", "updated by Steam"))?;
        restore(profile, &home, &mut state)?;
        assert_eq!(
            fs::read_to_string(&path)?,
            original.replace("keep", "updated by Steam")
        );
        assert_eq!(fs::read_to_string(&real)?, "original executable");
        Ok(())
    }

    #[test]
    fn game_ids_cannot_alias_backup_paths_or_a_reserved_steam_entry() {
        for id in [
            "",
            "../outside",
            "a\\b",
            "--restore",
            "hello world",
            "game%command%",
        ] {
            assert!(Profile::get(id, 0).is_err());
        }
        assert!(Profile::get("another", PROFILES[0].app_id).is_err());
        assert!(
            Profile::get("new-game", 123)
                .unwrap()
                .validate_executable("..\\Other.exe")
                .is_err()
        );
    }

    #[test]
    fn refresh_and_restore_preserve_the_first_backup_and_unrelated_files() -> Result<()> {
        let root = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR"))?;
        let home = root.path().join("bridge");
        let profile = PROFILES[0];
        let config = RuntimeConfig {
            steam_root: root.path().join("Steam"),
            ..Default::default()
        };
        let path = config
            .steam_root
            .join("steamapps")
            .join(profile.manifest_name());
        fs::create_dir_all(config.steam_root.join("steamapps"))?;
        let original = "\u{feff}\"AppState\" { \"installdir\" \"Original\" }\r\n";
        fs::write(&path, original)?;
        let source = root.path().join("Endfield.exe");
        fs::write(&source, "fixture")?;
        let mut metadata = Metadata {
            executable: "Endfield.exe".into(),
            build: "101".into(),
            ..Default::default()
        };
        let mut state = new_state(profile, &home, &config, &path, &metadata)?;
        validate(profile, &home, &state)?;
        let mut first = Changes::default();
        prepare(&mut first, &home, &state)?;
        commit(&mut first, profile, &home, &mut state, &source, &metadata)?;
        first.commit();
        let note = state.bridge_directory.join("user-note.txt");
        fs::write(&note, "keep")?;
        let mut refresh = Changes::default();
        metadata.build = "102".into();
        // The original two games can have a zero AppId in older installation records.
        state.app_id = 0;
        commit(&mut refresh, profile, &home, &mut state, &source, &metadata)?;
        refresh.commit();
        assert_eq!(read(&path)?["buildid"], "102");
        assert_eq!(
            fs::read_to_string(&state.original_manifest_backup)?,
            original
        );
        fs::write(&path, r#""AppState" { "installdir" "Changed" }"#)?;
        assert!(restore(profile, &home, &mut state).is_err());
        fs::copy(&state.managed_manifest_backup, &path)?;
        restore(profile, &home, &mut state)?;
        restore(profile, &home, &mut state)?;
        assert_eq!(fs::read_to_string(&path)?, original);
        assert_eq!(fs::read_to_string(&note)?, "keep");
        assert!(!starter(&state).exists());
        Ok(())
    }
}
