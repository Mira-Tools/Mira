//! Local Steam library, account and launch settings. Each edit is confined to the
//! account and AppID that the player configured.
use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use serde_json::Value;

use crate::model::{Account, Installation, Profile, same};

mod appinfo;
mod config;
pub mod discovery;
mod vdf;

pub use appinfo::{find_metadata, metadata};
pub use vdf::{parse, render};

use config::Config;
use vdf::OptionField;

pub fn libraries(steam: &Path) -> Result<Vec<PathBuf>> {
    let mut paths = vec![steam.to_owned()];
    let file = steam.join(r"steamapps\libraryfolders.vdf");
    if file.try_exists()? {
        let folders = parse(&fs::read_to_string(file)?)?;
        if let Some(entries) = folders["libraryfolders"].as_object() {
            for (key, entry) in entries {
                if key.parse::<u32>().is_err() {
                    continue;
                }
                if let Some(path) = entry["path"]
                    .as_str()
                    .or_else(|| entry.as_str())
                    .map(Path::new)
                    && path.is_absolute()
                    && path.is_dir()
                    && !paths.iter().any(|other| same(other, path))
                {
                    paths.push(path.to_owned());
                }
            }
        }
    }
    Ok(paths)
}

pub fn manifest(steam: &Path, profile: Profile) -> Result<PathBuf> {
    let mut found = None;
    let name = profile.manifest_name();
    for library in libraries(steam)? {
        let file = library.join("steamapps").join(&name);
        if file.try_exists()? {
            ensure!(
                found.is_none(),
                "多个 Steam 库中都有《{}》的安装记录，请先在 Steam 中处理。",
                profile.name
            );
            found = Some(file);
        }
    }
    Ok(found.unwrap_or_else(|| steam.join("steamapps").join(name)))
}

fn recent_user(users: &Value) -> Result<u64> {
    let unknown = "无法确定最近使用的 Steam 账号，请先登录目标账号。";
    let mut marked = None;
    let mut latest = None;
    let mut timestamp = None;
    for (key, user) in users.as_object().context(unknown)? {
        let Ok(id) = key.parse::<u64>() else { continue };
        if id >> 32 != 0x01100001 || id as u32 == 0 {
            continue;
        }
        if user["mostrecent"] == "1" {
            ensure!(marked.is_none(), unknown);
            marked = Some(id);
        }
        let time = user["timestamp"]
            .as_str()
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        if Some(time) > timestamp {
            latest = Some(id);
            timestamp = Some(time);
        } else if Some(time) == timestamp {
            latest = None;
        }
    }
    marked.or(latest).context(unknown)
}

pub fn account(steam: &Path, profile: Profile) -> Result<Account> {
    let login = fs::read_to_string(steam.join(r"config\loginusers.vdf"))
        .context("没有 Steam 本机账号记录，请先登录一次。")?;
    let steam_id = recent_user(&parse(&login)?["users"])?;
    let path = config::path(steam, steam_id);
    ensure!(
        path.is_file(),
        "本机缺少此账号的 Steam 设置，请先打开一次游戏库。"
    );
    let config = Config::open(steam, steam_id, &path)?;
    let store = parse(&config.text)?;
    let app_id = profile.app_id.to_string();
    // appinfo is shared by every account on this machine. It cannot establish ownership.
    let app = &store["userlocalconfigstore"]["software"]["valve"]["steam"]["apps"][&app_id];
    let cache = path
        .with_file_name("librarycache")
        .join(format!("{app_id}.json"));
    let mut owned = app.as_object().is_some_and(|app| !app.is_empty())
        || cache
            .metadata()
            .is_ok_and(|file| file.is_file() && file.len() > 0);
    let manifest = manifest(steam, profile)?;
    let installed = manifest.is_file();
    if installed {
        let state = &parse(&fs::read_to_string(manifest)?)?["appstate"];
        ensure!(state["appid"] == app_id, "Steam 安装记录与游戏不匹配。");
        owned |= state["lastowner"] == steam_id.to_string();
    }
    Ok(Account {
        steam_id,
        owned,
        installed,
    })
}

fn command(state: &Installation, profile: Profile) -> Result<String> {
    let exe = state
        .runtime_executable
        .to_str()
        .context("桥接程序路径无效。")?;
    ensure!(
        state.runtime_executable.is_absolute() && !exe.contains(['"', '\r', '\n', '\0']),
        "桥接程序路径无效。"
    );
    Ok(format!("\"{exe}\" --bridge {} -- %command%", profile.id))
}

pub fn prepare(state: &mut Installation, owner: u64) -> Result<()> {
    let profile = Profile::get(&state.game_id, state.app_id)?;
    let path = config::path(&state.steam_root, owner);
    let config = Config::open(&state.steam_root, owner, &path)?;
    let original = OptionField::locate(&config.text, profile.app_id)?.value;
    ensure!(
        !original
            .as_deref()
            .is_some_and(|v| v.contains(" --bridge ") && v.contains("%command%")),
        "这个 Steam 条目已有桥接，请先在原游戏里恢复 Steam 设置。"
    );
    state.managed_launch_options = command(state, profile)?;
    state.original_launch_options = original;
    state.steam_id = owner;
    state.launch_options_path = path;
    Ok(())
}

/// Restoring accepts the original command. Asking Steam to start it would run a second game.
pub fn points_to_bridge(state: &Installation) -> Result<bool> {
    let profile = Profile::get(&state.game_id, state.app_id)?;
    if state.launch_options_path.as_os_str().is_empty()
        || state.managed_launch_options != command(state, profile)?
    {
        return Ok(false);
    }
    let file = Config::open(
        &state.steam_root,
        state.steam_id,
        &state.launch_options_path,
    )?;
    Ok(OptionField::locate(&file.text, profile.app_id)?
        .value
        .as_ref()
        == Some(&state.managed_launch_options))
}

fn checked(state: &Installation) -> Result<(Config, OptionField)> {
    let profile = Profile::get(&state.game_id, state.app_id)?;
    ensure!(
        state.managed_launch_options == command(state, profile)?,
        "保存的 Steam 启动选项与桥接路径不符。"
    );
    let file = Config::open(
        &state.steam_root,
        state.steam_id,
        &state.launch_options_path,
    )?;
    let field = OptionField::locate(&file.text, profile.app_id)?;
    ensure!(
        field.value == state.original_launch_options
            || field.value.as_ref() == Some(&state.managed_launch_options),
        "Steam 启动选项已被手动更改，已保留。请先在游戏属性中恢复桥接设置的启动选项再重试。"
    );
    Ok((file, field))
}

pub fn validate(state: &Installation) -> Result<()> {
    if !state.launch_options_path.as_os_str().is_empty() {
        checked(state)?;
    }
    Ok(())
}

pub fn apply(state: &Installation) -> Result<()> {
    let (file, field) = checked(state)?;
    if field.value.as_ref() != Some(&state.managed_launch_options) {
        file.replace(&field.edit(&file.text, Some(&state.managed_launch_options)))?;
    }
    Ok(())
}

pub fn restore(state: &Installation) -> Result<()> {
    // Installations before 0.3 did not change localconfig.vdf.
    if state.launch_options_path.as_os_str().is_empty() {
        return Ok(());
    }
    let (file, field) = checked(state)?;
    if field.value != state.original_launch_options {
        file.replace(&field.edit(&file.text, state.original_launch_options.as_deref()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
