//! Update only the bridge entry's local manifest and its copy of the publisher's starter.
use std::{fs, io, path::Path, ptr};

use anyhow::{Result, ensure};
use serde::Serialize;
use serde_json::Value;
use windows_sys::Win32::{
    Foundation::{ERROR_NO_MORE_ITEMS, ERROR_SUCCESS},
    System::Registry::*,
};

use super::{Plan, closed, manifest};
use crate::{detect, model::*, process, steam};

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncResult {
    pub changed: bool,
    pub deferred: bool,
    pub message: Option<String>,
    pub warnings: Vec<String>,
}

fn needs_sync(profile: Profile, state: &Installation, metadata: &Metadata) -> Result<bool> {
    if state.native_folder.is_some()
        || state.phase != "enabled"
        || state.executable != manifest::BRIDGE
    {
        return Ok(false);
    }
    ensure!(
        state
            .steam_executable
            .eq_ignore_ascii_case(&metadata.executable),
        "Steam 的启动路径已变化，请先撤回桥接再设置。"
    );
    if !state.manifest_path.try_exists()? {
        return Ok(true);
    }
    let file = manifest::read(&state.manifest_path)?;
    manifest::managed(profile, &file)?;
    Ok(file["buildid"] != metadata.build
        || metadata
            .depots
            .iter()
            .any(|(key, id)| file["installeddepots"][key]["manifest"] != *id))
}

pub fn pending(profile: Profile, config: &RuntimeConfig) -> Result<bool> {
    if !config.auto_sync || !profile.state_path().try_exists()? {
        return Ok(false);
    }
    let state: Installation = load(&profile.state_path())?;
    let Some(metadata) = steam::find_metadata(&state.steam_root, profile)? else {
        return Ok(false);
    };
    needs_sync(profile, &state, &metadata)
}

fn has_transfer(app: &Value) -> bool {
    let number = |key: &str| {
        app[key]
            .as_str()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0)
    };
    number("bytestodownload") > number("bytesdownloaded")
        || number("bytestostage") > number("bytesstaged")
}

fn downloading(folder: &Path) -> Result<bool> {
    if !folder.is_dir() {
        return Ok(false);
    }
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() || downloading(&entry.path())? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn another_game(own_app: u32) -> Result<bool> {
    const APPS: &str = r"Software\Valve\Steam\Apps";
    let mut key = ptr::null_mut();
    // SAFETY: all buffers are valid for the call, and key is closed once after enumeration.
    let code = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            wide(APPS).as_ptr(),
            0,
            KEY_ENUMERATE_SUB_KEYS,
            &mut key,
        )
    };
    if code != ERROR_SUCCESS {
        return Ok(false);
    }
    let mut index = 0;
    let result = loop {
        let mut name = [0; 256];
        let mut size = name.len() as u32;
        let code = unsafe {
            RegEnumKeyExW(
                key,
                index,
                name.as_mut_ptr(),
                &mut size,
                ptr::null(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        if code == ERROR_NO_MORE_ITEMS {
            break Ok(false);
        }
        if code != ERROR_SUCCESS {
            break Err(io::Error::from_raw_os_error(code as i32).into());
        }
        let id = String::from_utf16_lossy(&name[..size as usize]);
        if id.parse::<u32>().ok() != Some(own_app)
            && reg_dword(&format!(r"{APPS}\{id}"), "Running").unwrap_or(0) != 0
        {
            break Ok(true);
        }
        index += 1;
    };
    unsafe { RegCloseKey(key) };
    result
}

fn busy(plans: &[Plan], own_app: u32, bridge_pid: u32) -> Result<Option<&'static str>> {
    if another_game(own_app)? {
        return Ok(Some("Steam 游戏仍在运行，稍后自动同步。"));
    }
    if process::processes()?.iter().any(|p| {
        p.name.eq_ignore_ascii_case(manifest::BRIDGE)
            && p.pid != bridge_pid
            && p.pid != std::process::id()
    }) {
        return Ok(Some("正在使用 Steam 桥接，稍后自动同步。"));
    }
    for library in steam::libraries(&plans[0].state.steam_root)? {
        let apps = library.join("steamapps");
        if downloading(&apps.join("downloading"))? || downloading(&apps.join("staging"))? {
            return Ok(Some("Steam 有正在下载或等待安装的文件，稍后自动同步。"));
        }
        if !apps.is_dir() {
            continue;
        }
        for entry in fs::read_dir(apps)? {
            let path = entry?.path();
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_ascii_lowercase();
            if name.starts_with("appmanifest_")
                && name.ends_with(".acf")
                && !plans
                    .iter()
                    .any(|plan| plan.profile.manifest_name() == name)
                && has_transfer(&manifest::read(&path)?)
            {
                return Ok(Some("Steam 有其他游戏等待下载，稍后自动同步。"));
            }
        }
    }
    Ok(None)
}

fn candidate<'a>(game: Profile<'a>, user_data: Option<&Path>) -> Result<Option<Plan<'a>>> {
    if !game.state_path().try_exists()? || !game.config_path().try_exists()? {
        return Ok(None);
    }
    let mut config: RuntimeConfig = load(&game.config_path())?;
    config.qaqr_path = resolved_manager(&config.qaqr_path);
    if !config.auto_sync || user_data.is_some_and(|path| !same(&profile_dir(&config), path)) {
        return Ok(None);
    }
    let profile = Profile::get(game.id, config.app_id)?;
    ensure!(config.game_id == profile.id, "游戏与桥接记录不匹配。");
    if !pending(profile, &config)? {
        return Ok(None);
    }
    // Re-check the original Steam account and the saved choices, never the settings page's draft.
    let scan = detect::scan_for(game, &GameRequest::from(&config), &Default::default())?;
    ensure!(
        scan.profile == profile && same(&scan.config.steam_root, &config.steam_root),
        "Steam 安装位置或游戏版本已更改，请检查桥接设置。"
    );
    Ok(Some(Plan::check(&scan)?))
}

pub fn auto_sync(
    profiles: &[Profile],
    user_data: Option<&Path>,
    own_app: u32,
    bridge_pid: u32,
) -> Result<SyncResult> {
    let mut result = SyncResult::default();
    let mut plans = Vec::new();
    for &profile in profiles {
        match candidate(profile, user_data) {
            Ok(Some(plan)) => plans.push(plan),
            Ok(None) => {}
            Err(error) => result.warnings.push(format!("{}：{error:#}", profile.name)),
        }
    }
    if plans.is_empty() {
        return Ok(result);
    }
    if let Some(reason) = busy(&plans, own_app, bridge_pid)? {
        result.message = Some(reason.into());
        result.deferred = true;
        return Ok(result);
    }
    let mut names = Vec::new();
    for plan in plans {
        let profile = plan.profile;
        if closed(profile, &plan.state.launch_method, bridge_pid).is_err() {
            result.deferred = true;
            result
                .warnings
                .push(format!("《{}》还在运行，退出后再自动同步。", profile.name));
            continue;
        }
        plan.refresh()?;
        names.push(profile.name);
    }
    if !names.is_empty() {
        result.changed = true;
        result.message = Some(format!("已自动同步{}的 Steam 版本。", names.join("、")));
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn detects_depot_updates_and_rejects_changed_paths() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let profile = PROFILES[0];
        let path = dir.path().join(profile.manifest_name());
        let state = Installation {
            phase: "enabled".into(),
            executable: manifest::BRIDGE.into(),
            steam_executable: "Endfield.exe".into(),
            manifest_path: path.clone(),
            ..Default::default()
        };
        let mut metadata = Metadata {
            build: "2".into(),
            executable: "Endfield.exe".into(),
            ..Default::default()
        };
        assert!(needs_sync(profile, &state, &metadata)?);
        fs::write(
            &path,
            steam::render(&json!({"AppState": {
                "appid":profile.app_id.to_string(), "installdir":profile.bridge_folder, "buildid":"2",
                "InstalledDepots":{"1":{"manifest":"old"}}
            }})),
        )?;
        metadata.depots.insert("1".into(), "old".into());
        assert!(!needs_sync(profile, &state, &metadata)?);
        metadata.depots.insert("1".into(), "new".into());
        assert!(needs_sync(profile, &state, &metadata)?);
        fs::write(&path, r#""AppState" { "installdir" "External game" }"#)?;
        assert!(needs_sync(profile, &state, &metadata).is_err());
        assert!(has_transfer(&json!({"bytestostage":"9","bytesstaged":"4"})));
        assert!(!has_transfer(
            &json!({"bytestodownload":"9","bytesdownloaded":"9"})
        ));
        Ok(())
    }
}
