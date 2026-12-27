//! Install, refresh and remove one Steam entry at a time. The saved task name,
//! account, directory marker and original launch options belong to that entry.
mod files;
mod manifest;
mod sync;
mod task;

use std::{collections::HashSet, env, path::PathBuf};

use anyhow::{Context, Result, bail, ensure};

use self::files::{Changes, remove_file};
use crate::{model::*, process, steam};

pub use sync::{auto_sync, pending};

fn closed(profile: Profile, method: &str, bridge_pid: u32) -> Result<()> {
    for item in process::processes()? {
        if item.name.eq_ignore_ascii_case(manifest::BRIDGE)
            && item.pid != bridge_pid
            && item.pid != std::process::id()
            && process::image_path(item.pid).is_some_and(|p| same(&p, &profile.runtime_exe()))
        {
            bail!("请先在 Steam 中停止《{}》，再更改桥接。", profile.name);
        }
        let running = |name: &&str| name.eq_ignore_ascii_case(&item.name);
        if profile.games.iter().any(running)
            || (method != "qaqr"
                && !item.name.eq_ignore_ascii_case("msedgewebview2.exe")
                && profile.launchers.iter().any(running))
        {
            bail!("请先退出《{}》和它的启动器。", profile.name);
        }
    }
    Ok(())
}

struct Plan<'a> {
    profile: Profile<'a>,
    state: Installation,
    source: PathBuf,
    metadata: Metadata,
}

impl<'a> Plan<'a> {
    fn check(scan: &Scan<'a>) -> Result<Self> {
        let profile = scan.profile;
        let config = &scan.config;
        let steam = &config.steam_root;
        ensure!(
            profile.app_id != 0 && !scan.choice_required,
            "请先选择对应的 Steam 游戏"
        );
        let account = steam::account(steam, profile)?;
        ensure!(
            account.owned,
            "请先把《{}》加入 Steam 游戏库，并打开一次游戏库页面。",
            profile.steam_name
        );
        ensure!(
            scan.account
                .as_ref()
                .is_some_and(|a| a.steam_id == account.steam_id),
            "Steam 账号已变化，请重新检测。"
        );
        ensure!(scan.client_ready, "{}", scan.game_status);
        let metadata = scan.metadata.clone().with_context(|| {
            scan.metadata_error
                .clone()
                .unwrap_or_else(|| "请先打开一次 Steam 游戏库，再重新检测。".into())
        })?;
        let native = steam::discovery::native_folder(steam, profile, &metadata.executable)?;
        let source = if let Some(folder) = &native {
            folder.join(&metadata.executable)
        } else {
            config.source(profile, &metadata.executable)?
        };
        ensure!(
            source.is_file(),
            "找不到 Steam 要使用的启动文件，请检查官方启动器和游戏路径。"
        );
        let path = steam::manifest(steam, profile)?;
        let home = profile.home();
        let task = profile.task_name()?;
        let state = if profile.state_path().try_exists()? {
            let state: Installation = load(&profile.state_path())?;
            ensure!(
                state.native_folder.is_some() == native.is_some()
                    && (state.app_id == 0 || state.app_id == profile.app_id),
                "已绑定的 Steam 版本或安装位置有变化，请先恢复原设置"
            );
            ensure!(
                state.task_name == task
                    && same(steam, &state.steam_root)
                    && (!path.is_file() || same(&path, &state.manifest_path)),
                "游戏、Steam 安装位置或 Windows 账号已变化。"
            );
            ensure!(
                state.phase == "enabled"
                    && state.executable == manifest::BRIDGE
                    && state.steam_id == account.steam_id
                    && (state.channel_id == config.channel_id
                        || state.channel_id.is_empty() && config.channel_id == "official")
                    && same(&state.runtime_executable, &profile.runtime_exe())
                    && !state.launch_options_path.as_os_str().is_empty()
                    && named(&state.managed_manifest_backup, "managed.acf")
                    && !same(
                        &state.managed_manifest_backup,
                        &state.original_manifest_backup
                    )
                    && !same(
                        &state.managed_manifest_backup,
                        &state.previous_manifest_backup
                    ),
                "桥接尚未完成，或服务器、账号已更改。请先撤回桥接。"
            );
            ensure!(
                profile
                    .validate_executable(&metadata.executable)?
                    .eq_ignore_ascii_case(&state.steam_executable),
                "Steam 的游戏启动路径已变化，请先撤回桥接再设置。"
            );
            if state.native_folder.is_none() && state.manifest_path.is_file() {
                manifest::managed(profile, &manifest::read(&state.manifest_path)?)?;
            }
            steam::validate(&state)?;
            state
        } else {
            let mut state = manifest::new_state(profile, &home, config, &path, &metadata)?;
            state.task_name = task;
            steam::prepare(&mut state, account.steam_id)?;
            state
        };
        manifest::validate(profile, &home, &state)?;
        Ok(Self {
            profile,
            state,
            source,
            metadata,
        })
    }

    fn install(mut self, config: &RuntimeConfig) -> Result<()> {
        let profile = self.profile;
        let home = profile.home();
        let mut changes = Changes::default();
        self.state.launch_method.clone_from(&config.launch_method);
        self.state.version = VERSION.into();
        if self.state.phase == "prepared" {
            manifest::prepare(&mut changes, &home, &self.state)?;
        }
        let exe = env::current_exe()?;
        if !same(&exe, &profile.runtime_exe()) {
            changes.copy(&exe, &profile.runtime_exe())?;
        }
        changes.write(&profile.config_path(), &serde_json::to_vec(config)?)?;
        manifest::commit(
            &mut changes,
            profile,
            &home,
            &mut self.state,
            &self.source,
            &self.metadata,
        )?;

        let already_applied = steam::points_to_bridge(&self.state)?;
        steam::apply(&self.state)?;
        if let Err(error) = task::register(profile) {
            if !already_applied {
                steam::restore(&self.state).context("还原 Steam 启动选项失败。")?;
            }
            return Err(error);
        }
        changes.commit();
        Ok(())
    }

    fn refresh(mut self) -> Result<()> {
        // A repair may be running from the very copy Steam launches.
        // Keep the runtime, its version, the task and options as they are.
        ensure!(
            self.state.phase == "enabled",
            "桥接设置有变，已停止自动同步。"
        );
        let mut changes = Changes::default();
        manifest::commit(
            &mut changes,
            self.profile,
            &self.profile.home(),
            &mut self.state,
            &self.source,
            &self.metadata,
        )?;
        changes.commit();
        Ok(())
    }
}

pub fn apply(scans: &[Scan]) -> Result<()> {
    let mut ids = HashSet::new();
    let mut apps = HashSet::new();
    let mut plans = Vec::new();
    let mut owner = None;
    // Check the whole selection before changing any entry.
    for scan in scans {
        ensure!(
            apps.insert(scan.profile.app_id),
            "多款游戏匹配到相同的 Steam 条目，请逐一确认。"
        );
        ensure!(
            ids.insert(scan.profile.id)
                && same(&scans[0].config.steam_root, &scan.config.steam_root),
            "请检查所选游戏和 Steam 安装位置。"
        );
        let plan = Plan::check(scan)
            .with_context(|| format!("无法设置《{}》的 Steam 桥接", scan.profile.name))?;
        ensure!(
            owner.get_or_insert(plan.state.steam_id) == &plan.state.steam_id,
            "Steam 账号已变化，请重新检测。"
        );
        closed(scan.profile, &scan.config.launch_method, 0)?;
        if scan.profile.generic() {
            ensure!(
                !process::running(&scan.config.image(scan.profile)?)
                    && !process::running(&scan.config.game),
                "请先退出这款游戏再应用设置。"
            );
        }
        plans.push(plan);
    }
    let mut completed = Vec::new();
    for (plan, scan) in plans.into_iter().zip(scans) {
        if let Err(error) = plan.install(&scan.config) {
            if completed.is_empty() {
                return Err(error);
            }
            bail!(
                "已设置{}。《{}》设置失败：{error:#}",
                completed.join("、"),
                scan.profile.name
            );
        }
        completed.push(scan.profile.name);
    }
    Ok(())
}

pub fn restore(profile: Profile) -> Result<()> {
    let mut state: Installation = load(&profile.state_path())?;
    let profile = Profile::get(profile.id, state.app_id)?;
    ensure!(
        state.task_name == profile.task_name()?,
        "请使用原来的 Windows 账号撤回桥接。"
    );
    closed(profile, &state.launch_method, 0)?;
    steam::validate(&state)?;
    manifest::restore(profile, &profile.home(), &mut state)?;
    steam::restore(&state)?;
    task::delete(&state.task_name)?;
    remove_file(&profile.config_path())?;
    remove_file(&profile.state_path())?;
    Ok(())
}
