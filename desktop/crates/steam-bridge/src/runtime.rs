//! Steam starts the bridge. The scheduled task runs outside its process tree.

mod official;
mod task;

use std::{
    env,
    fmt::Write as _,
    fs::OpenOptions,
    io::Write,
    os::windows::process::CommandExt,
    path::Path,
    process::Command,
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use windows_sys::Win32::{System::Threading::CREATE_NO_WINDOW, UI::Shell::IsUserAnAdmin};

use crate::{
    detect::{client_status, valid_manager},
    model::{Installation, Profile, RuntimeConfig, load, profile_dir, resolved_manager, user_sid},
    process,
};

fn log(profile: Profile, message: &str) {
    if let Ok(mut file) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(profile.home().join("bridge.log"))
    {
        let time = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
        let _ = writeln!(file, "{time} [bridge] {message}");
    }
}

fn configured(profile: Profile) -> Result<(Profile, RuntimeConfig)> {
    let mut config: RuntimeConfig = load(&profile.config_path())?;
    // The first Endfield-only installations predate both settings.
    if config.game_id.is_empty() {
        config.game_id = "endfield".into();
    }
    if config.launch_method.is_empty() {
        config.launch_method = "official".into();
    }
    if config.app_id == 0 && profile.state_path().is_file() {
        config.app_id = load::<Installation>(&profile.state_path())?.app_id;
    }
    let profile = Profile::get(profile.id, config.app_id)?;
    ensure!(
        Profile::get(&config.game_id, config.app_id)?.app_id == profile.app_id
            && config.task_name == profile.task_name()?,
        "桥接配置与游戏或当前用户不匹配，请重新应用此游戏的桥接设置。"
    );
    ensure!(
        matches!(config.launch_method.as_str(), "qaqr" | "official"),
        "不支持的启动方式。"
    );
    config.qaqr_path = resolved_manager(&config.qaqr_path);
    Ok((profile, config))
}

pub fn run(profile: Profile) -> Result<()> {
    let (profile, config) = configured(profile)?;
    let Some(_game) = process::lock(&format!(r"Local\SteamBridge-{}", profile.id))? else {
        return Ok(());
    };
    ensure!(
        env::var("SteamAppId").ok() == Some(profile.app_id.to_string()),
        "请从 Steam 库中的《{}》开始游戏。若 Steam 刚更新，请在 Mira 中重新检测桥接。",
        profile.steam_name
    );
    // This game has already started through Mira. Never start a manager or a launcher in response.
    if crate::tracking::receive(profile, &config)? {
        return Ok(());
    }
    task::repair_if_needed(profile, &config)?;
    if config.launch_method == "qaqr" && !config.qaqr_steam_managed {
        // Once the independent manager has been opened or woken, let Steam go idle.
        task::wake(profile, &config)?;
        log(profile, "已唤醒 Mira，游戏启动后再计时。");
        return Ok(());
    }
    client_status(profile, &config)?;
    let game = profile.game_image(&config.game)?;
    ensure!(
        !process::running(&game),
        "游戏已在运行。请先退出游戏，再从 Steam 启动。"
    );
    // SAFETY: this only tests the effective user token of this process.
    ensure!(
        unsafe { IsUserAnAdmin() } != 0,
        "要使用 Steam 叠加层，请退出 Steam 后以管理员身份重新打开。"
    );
    if config.launch_method == "official" {
        official::launch(profile, &config, &game)
    } else {
        managed(profile, &config, &game)
    }
}

pub fn assist(profile: Profile) -> Result<()> {
    let (profile, config) = configured(profile)?;
    task::handle(profile, &config)
}

fn manager_command(config: &RuntimeConfig, folder: &Path) -> Result<Command> {
    let entry = &config.qaqr_path;
    ensure!(
        valid_manager(entry),
        "未找到 Mira，请重新应用此游戏的桥接设置。"
    );
    ensure!(folder.is_absolute(), "Mira 用户数据路径无效。");
    let mut command = Command::new(entry);
    command
        .current_dir(entry.parent().context("Mira 路径无效。")?)
        .creation_flags(CREATE_NO_WINDOW)
        .env_remove("ELECTRON_RUN_AS_NODE")
        .env("QAQR_USER_DATA", folder);
    if !config.qaqr_steam_managed {
        for key in ["SteamAppId", "SteamGameId", "SteamOverlayGameId"] {
            command.env_remove(key);
        }
    }
    Ok(command)
}

/// Same identity as qaqr_core::runtime::single_instance, including manager copies with random names.
fn manager_lock(folder: &Path) -> Result<String> {
    let normalized = std::path::absolute(folder)?
        .components()
        .collect::<std::path::PathBuf>();
    let digest = Sha256::digest(normalized.to_string_lossy().to_lowercase());
    let mut name = String::from(r"Local\QAQR-");
    for byte in &digest[..16] {
        write!(&mut name, "{byte:02x}")?;
    }
    Ok(name)
}

fn managed(profile: Profile, config: &RuntimeConfig, game: &Path) -> Result<()> {
    let _session = process::lock(&format!(r"Local\SteamBridge-QAQR-{}", user_sid()?))?
        .context("另一个游戏正在使用 Steam 叠加层模式，请先结束该次启动。")?;
    let folder = profile_dir(config);
    let manager = manager_lock(&folder)?;
    ensure!(
        !process::locked(&manager),
        "要使用 Steam 叠加层，请先完全退出 Mira（包括托盘），再从 Steam 开始游戏。"
    );
    let _launched = manager_command(config, &folder)?.spawn()?;
    log(profile, "已从 Steam 打开 Mira，启用叠加层模式。");
    let mut last_active = Instant::now();
    let mut played = false;
    loop {
        let playing = process::running(game);
        played |= playing;
        if playing || process::locked(&manager) {
            last_active = Instant::now();
        }
        // Allow the initial manager to hand over its profile to a random-name copy.
        if last_active.elapsed() >= Duration::from_secs(if played { 2 } else { 30 }) {
            break;
        }
        thread::sleep(Duration::from_millis(500));
    }
    log(profile, "Mira 与游戏已退出，结束 Steam 计时。");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manager_identity_follows_the_profile_across_relaunches() {
        let name = |folder: &str| manager_lock(Path::new(folder)).unwrap();
        let key = name("D:/Profile/");
        assert_eq!(key, r"Local\QAQR-f043c08643dc8331b811d8a2b79f0db3");
        assert_ne!(key, name(r"D:\Other"));
    }

    #[test]
    fn independent_start_drops_game_identity_and_uses_the_selected_profile() -> Result<()> {
        use std::fs;
        let folder = tempfile::tempdir()?;
        let entry = folder.path().join("Mira.exe");
        let mut header = [0_u8; 70];
        header[..2].copy_from_slice(b"MZ");
        header[60] = 64;
        header[64..].copy_from_slice(b"PE\0\0\x64\x86");
        fs::write(&entry, header)?;
        let app = folder.path().join(r"resources\app");
        fs::create_dir_all(app.join(r"out\main"))?;
        fs::write(app.join(r"out\main\index.js"), "")?;
        fs::write(
            app.join("package.json"),
            r#"{"name":"qaq-revival","main":"./out/main/index.js"}"#,
        )?;
        let profile = folder.path().join("用户目录");
        let mut config = RuntimeConfig {
            qaqr_path: entry,
            ..Default::default()
        };
        for with_overlay in [false, true] {
            config.qaqr_steam_managed = with_overlay;
            let command = manager_command(&config, &profile)?;
            assert!(
                command
                    .get_envs()
                    .any(|(key, value)| key == "QAQR_USER_DATA"
                        && value == Some(profile.as_os_str()))
            );
            for name in ["SteamAppId", "SteamGameId", "SteamOverlayGameId"] {
                assert_eq!(
                    command
                        .get_envs()
                        .any(|(key, value)| key == name && value.is_none()),
                    !with_overlay
                );
            }
        }
        Ok(())
    }
}
