//! The task runs as the same Windows user, outside Steam's process tree.
//! The sender and the task can be at different versions while a bridge is updated.

use std::{
    env,
    os::windows::process::CommandExt,
    path::PathBuf,
    process::Command,
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

use super::{manager_command, official};
use crate::{
    install,
    model::{Profile, RuntimeConfig, load, profile_dir, same, save, system_program},
    process,
};

const READY: &str = "repair-ready.json";
const OPENED: &str = "qaqr-launch.json";

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub(super) struct Request {
    launch_method: String,
    qaqr_user_data: Option<PathBuf>,
    pid: u32,
    start_ticks: i64,
    id: String,
    pub launcher_pid: u32,
    pub launcher_start_ticks: i64,
    repair: bool,
    created_utc_ticks: i64,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Response {
    id: String,
    success: bool,
    error: Option<String>,
}

fn utc_ticks() -> i64 {
    chrono::Utc::now().timestamp_micros() * 10 + 621_355_968_000_000_000
}

impl Request {
    pub fn new(config: &RuntimeConfig) -> Result<Self> {
        let pid = std::process::id();
        Ok(Self {
            launch_method: config.launch_method.clone(),
            pid,
            start_ticks: process::start_ticks(pid).context("无法确认 Steam 桥接进程。")?,
            id: Uuid::new_v4().simple().to_string(),
            created_utc_ticks: utc_ticks(),
            ..Self::default()
        })
    }

    fn fresh(&self, now: i64) -> bool {
        self.pid != 0
            && self.start_ticks > 0
            && self.id.len() == 32
            && Uuid::try_parse(&self.id).is_ok()
            && self.created_utc_ticks > now - 1_200_000_000
            && self.created_utc_ticks <= now + 50_000_000
    }

    fn alive(&self, profile: Profile) -> bool {
        process::alive(self.pid, self.start_ticks, &profile.runtime_exe())
    }

    pub fn dispatch(&self, profile: Profile) -> Result<()> {
        save(&profile.home().join("request.json"), self)?;
        let status = Command::new(system_program("schtasks.exe"))
            .args(["/run", "/tn", &profile.task_name()?])
            .creation_flags(CREATE_NO_WINDOW)
            .status()?;
        ensure!(
            status.success(),
            "无法运行桥接任务，请在 Mira 中重新应用此游戏的桥接设置。"
        );
        Ok(())
    }

    fn wait(&self, profile: Profile, file: &str, timeout: Duration) -> Result<()> {
        let path = profile.home().join(file);
        let started = Instant::now();
        while started.elapsed() < timeout {
            if let Ok(answer) = load::<Response>(&path)
                && answer.id == self.id
            {
                ensure!(
                    answer.success,
                    "{}",
                    answer.error.as_deref().unwrap_or("桥接任务失败。")
                );
                return Ok(());
            }
            thread::sleep(Duration::from_millis(100));
        }
        bail!("桥接任务未响应，请在 Mira 中重新应用此游戏的桥接设置。")
    }
}

pub(super) fn repair_if_needed(profile: Profile, config: &RuntimeConfig) -> Result<()> {
    if !same(&env::current_exe()?, &profile.runtime_exe()) || !install::pending(profile, config)? {
        return Ok(());
    }
    let request = Request {
        repair: true,
        ..Request::new(config)?
    };
    request.dispatch(profile)?;
    request.wait(profile, READY, Duration::from_secs(60))
}

pub(super) fn wake(profile: Profile, config: &RuntimeConfig) -> Result<()> {
    let request = Request {
        qaqr_user_data: Some(profile_dir(config)),
        ..Request::new(config)?
    };
    request.dispatch(profile)?;
    request.wait(profile, OPENED, Duration::from_secs(20))
}

fn repair(profile: Profile, config: &RuntimeConfig, bridge_pid: u32) -> Result<()> {
    let _guard = process::lock(r"Local\EndfieldSteamBridgeManager")?
        .context("正在更改 Steam 桥接设置，请稍后重试。")?;
    let result = install::auto_sync(&[profile], None, profile.app_id, bridge_pid)?;
    save(&profile.home().join("auto-sync-status.json"), &result)?;
    if result.deferred
        || !result.warnings.is_empty()
        || (!result.changed && install::pending(profile, config)?)
    {
        if !result.warnings.is_empty() {
            bail!("{}", result.warnings.join("\n"));
        }
        bail!(
            "{}",
            result
                .message
                .as_deref()
                .unwrap_or("Steam 版本尚未同步，请在 Mira 中重新检测。")
        );
    }
    Ok(())
}

fn open(config: &RuntimeConfig, request: &Request) -> Result<()> {
    ensure!(!config.qaqr_steam_managed, "请从 Steam 启动叠加层模式。");
    let folder = profile_dir(config);
    ensure!(
        request
            .qaqr_user_data
            .as_ref()
            .is_some_and(|path| same(path, &folder)),
        "Mira 用户目录与桥接设置不匹配。"
    );
    // A second start hands over to the instance already holding this profile.
    manager_command(config, &folder)?.spawn()?;
    Ok(())
}

pub(super) fn handle(profile: Profile, config: &RuntimeConfig) -> Result<()> {
    let request: Request = load(&profile.home().join("request.json"))?;
    ensure!(
        request.launch_method == config.launch_method && request.fresh(utc_ticks()),
        "启动请求已过期。"
    );
    if !request.repair && config.launch_method == "official" {
        return official::watch(
            profile,
            config,
            request.launcher_pid,
            request.launcher_start_ticks,
            || request.alive(profile),
        );
    }
    ensure!(request.alive(profile), "本次启动已取消。");
    let (file, result) = if request.repair {
        (READY, repair(profile, config, request.pid))
    } else {
        (OPENED, open(config, &request))
    };
    let answer = Response {
        id: request.id,
        success: result.is_ok(),
        error: result.err().map(|error| format!("{error:#}")),
    };
    // The waiting bridge displays any error in the Steam session.
    save(&profile.home().join(file), &answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_expire_and_are_bound_to_their_process() {
        let mut request = Request::new(&RuntimeConfig::default()).unwrap();
        let now = utc_ticks();
        assert!(request.fresh(now));
        assert!(!request.fresh(now + 1_200_000_000));
        assert!(!request.fresh(now - 60_000_000));
        request.id = "stale".into();
        assert!(!request.fresh(now));
    }
}
