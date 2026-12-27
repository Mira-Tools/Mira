//! One real Steam installation of Spacewar (480) can serve games without a binding.
//! Only its per-account launch option changes. The original game stays playable.

mod session;

use std::{
    env,
    ffi::OsString,
    fs,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant, SystemTime},
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

use super::{Ticket, client, enabled, follow_client, handoff, open_entry, route_error, steam_pid};
use crate::{detect, model::*, process, steam};

const PROGRAM: &str = "SteamWorksExample.exe";
const MANAGER: &str = r"Local\EndfieldSteamBridgeManager";

fn shared() -> Result<Profile<'static>> {
    Profile::get(SHARED, SPACEWAR)
}

fn original(root: &Path) -> Result<Option<PathBuf>> {
    let folder = steam::discovery::native_folder(root, shared()?, PROGRAM)?;
    Ok(folder.map(|dir| dir.join(PROGRAM)))
}

fn running() -> Result<bool> {
    Ok(process::processes()?
        .iter()
        .any(|p| p.name.eq_ignore_ascii_case("steam.exe")))
}

fn record(owner: u64) -> Result<PathBuf> {
    Ok(shared()?.home().join(format!("spacewar-{owner}.json")))
}

fn read_record(root: &Path, owner: u64) -> Result<Option<Installation>> {
    let path = record(owner)?;
    if !path.try_exists()? {
        return Ok(None);
    }
    let state: Installation = load(&path)?;
    ensure!(
        state.app_id == SPACEWAR
            && state.game_id == SHARED
            && state.steam_id == owner
            && same(root, &state.steam_root),
        "Spacewar 的账号或安装目录已更改，请先核对原设置。"
    );
    Ok(Some(state))
}

#[derive(Serialize, Default, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Timing {
    app_id: u32,
    running: bool,
    installed: bool,
    configured: bool,
    saved: bool,
    ready: bool,
    input_ready: bool,
    issue: Option<String>,
}

pub fn status(req: &GameRequest) -> Result<Timing> {
    let p = Profile::get(&req.game_id, 0)?;
    let root = detect::steam_root()?;
    let mut status = Timing {
        running: running()?,
        ..Default::default()
    };
    let state = if p.state_path().try_exists()? {
        // Even a broken or signed-out binding must not silently move hours to the shared entry.
        let s: Installation = load(&p.state_path())?;
        let c: RuntimeConfig = load(&p.config_path())?;
        let p = Profile::get(p.id, if c.app_id == 0 { s.app_id } else { c.app_id })?;
        let user = req
            .qaqr_user_data
            .as_deref()
            .context("缺少 Mira 配置目录")?;
        status.app_id = p.app_id;
        status.installed = true;
        let matches = req.game.as_ref().is_some_and(|game| {
            same(game, &c.game)
                || p.game_image(game)
                    .is_ok_and(|path| c.image(p).is_ok_and(|image| same(&path, &image)))
        });
        status.configured = enabled(p, &c, &s, user)? && same(&s.steam_root, &root) && matches;
        status.issue = if status.configured {
            route_error(p, &s)
        } else {
            Some("请核对这款游戏的 Steam 绑定和游戏路径。".into())
        };
        s
    } else {
        status.app_id = SPACEWAR;
        let account = steam::account(&root, shared()?)?;
        status.installed = account.installed && original(&root)?.is_some();
        let Some(s) = read_record(&root, account.steam_id)? else {
            return Ok(status);
        };
        let same_helper = same(&env::current_exe()?, &s.runtime_executable);
        status.configured = same_helper && steam::points_to_bridge(&s)?;
        // Setup saves the original option first. If the write never landed, offer
        // setup again. A manually changed option must still go through recovery.
        if same_helper && !status.configured && steam::validate(&s).is_ok() {
            return Ok(status);
        }
        status.saved = true;
        if !status.configured {
            status.issue =
                Some("Spacewar 的启动选项或 Mira 所在目录已更改，请核对后恢复原设置。".into());
        }
        s
    };
    if status.installed && status.configured && status.issue.is_none() {
        if let Some(pid) = steam_pid(&state) {
            status.ready = true;
            status.input_ready = process::elevated(pid);
        } else if status.running {
            status.issue = Some("请登录设置这款游戏时使用的 Steam 账号。".into());
        }
    }
    Ok(status)
}

/// Saved before editing, so a stopped setup can always be retried or restored.
fn change(
    root: &Path,
    owner: u64,
    exe: &Path,
    path: &Path,
    saved: Option<Installation>,
    setup: bool,
) -> Result<()> {
    if !setup {
        if let Some(s) = saved {
            steam::restore(&s)?;
            fs::remove_file(path)?;
        }
        return Ok(());
    }
    let state = if let Some(s) = saved {
        ensure!(
            same(exe, &s.runtime_executable),
            "请先恢复旧的 Spacewar 启动设置。"
        );
        s
    } else {
        let mut s = Installation {
            game_id: SHARED.into(),
            app_id: SPACEWAR,
            steam_root: root.into(),
            runtime_executable: exe.into(),
            ..Default::default()
        };
        steam::prepare(&mut s, owner)?;
        save(path, &s)?;
        s
    };
    steam::apply(&state)?;
    ensure!(
        steam::points_to_bridge(&state)?,
        "未能核对 Spacewar 启动设置。"
    );
    Ok(())
}

pub fn manage(req: &GameRequest, setup: bool) -> Result<()> {
    let p = Profile::get(&req.game_id, 0)?;
    ensure!(!p.state_path().try_exists()?, "这款游戏已单独绑定 Steam。");
    ensure!(!running()?, "请先完全退出 Steam，再更改 Spacewar 设置。");
    let root = detect::steam_root()?;
    let account = steam::account(&root, shared()?)?;
    if setup {
        ensure!(
            account.installed && original(&root)?.is_some(),
            "请先在 Steam 安装 Spacewar。"
        );
    }
    let owner = account.steam_id;
    let saved = read_record(&root, owner)?;
    ensure!(!running()?, "Steam 已启动，请退出 Steam 后重试。");
    change(
        &root,
        owner,
        &env::current_exe()?,
        &record(owner)?,
        saved,
        setup,
    )
}

#[derive(Serialize, Deserialize)]
struct Pending {
    game_id: String,
    ticket: Ticket,
}

/// Only the first game wakes Steam. Further starts go to the same account's active session.
pub(super) fn send(p: Profile, ticket: Ticket) -> Result<()> {
    let lock = session::acquire(MANAGER)?;
    ensure!(!p.state_path().try_exists()?, "这款游戏已单独绑定 Steam。");
    let root = detect::steam_root()?;
    let owner = steam::account(&root, shared()?)?.steam_id;
    let state = read_record(&root, owner)?.context("请先在 Steam 页设置 Spacewar。")?;
    let steam = steam_pid(&state).context("请先登录 Steam。")?;
    ensure!(
        !ticket.launch || (process::elevated(steam) && process::elevated(ticket.pid)),
        "Steam Input 需要以管理员身份运行 Steam。"
    );
    ensure!(
        original(&root)?.is_some()
            && same(&env::current_exe()?, &state.runtime_executable)
            && steam::points_to_bridge(&state)?,
        "请核对 Spacewar 的启动设置。"
    );
    drop(lock);
    let request = Pending {
        game_id: p.id.into(),
        ticket,
    };
    session::Inbox::for_account(owner)?.send(
        request,
        || reg_dword(r"Software\Valve\Steam\Apps\480", "Running") == Some(1),
        || open_entry(&format!("steam://run/{SPACEWAR}")),
    )
}

/// Timer only. Start counting once the actual client exists, never just for the launcher.
pub(super) fn track(req: &GameRequest, game: &Path) -> Result<bool> {
    let p = Profile::get(&req.game_id, 0)?;
    if p.state_path().try_exists()? || !status(req)?.ready {
        return Ok(false);
    }
    let Some(_watch) = process::lock(&format!(r"Local\Mira-Spacewar-Wait-{}", p.id))? else {
        return Ok(false);
    };
    let c = RuntimeConfig {
        game: game.into(),
        client: req.client.clone(),
        ..Default::default()
    };
    let image = c.image(p)?;
    let deadline = Instant::now() + Duration::from_secs(120);
    while Instant::now() < deadline {
        if let Some((pid, started)) = client(&image) {
            send(
                p,
                Ticket {
                    app: SPACEWAR,
                    pid,
                    started,
                    at: SystemTime::now(),
                    launch: false,
                },
            )?;
            return Ok(true);
        }
        thread::sleep(Duration::from_millis(500));
    }
    Ok(false)
}

pub fn receive(arguments: &[OsString]) -> Result<()> {
    ensure!(
        env::var("SteamAppId").as_deref() == Ok("480"),
        "请从 Steam 启动 Spacewar。"
    );
    let root = detect::steam_root()?;
    let owner = steam::account(&root, shared()?)?.steam_id;
    if !session::Inbox::for_account(owner)?.serve(follow)? {
        // A normal library click, with no live Mira request, still starts Valve's example.
        let program = original(&root)?.context("Spacewar 尚未安装。")?;
        let [separator, exe, args @ ..] = arguments else {
            anyhow::bail!("缺少 Spacewar 启动命令。")
        };
        ensure!(
            separator == "--" && same(Path::new(exe), &program),
            "Spacewar 启动文件不匹配。"
        );
        Command::new(&program)
            .args(args)
            .current_dir(program.parent().context("缺少游戏目录")?)
            .creation_flags(CREATE_NO_WINDOW)
            .status()?;
    }
    Ok(())
}

fn follow(Pending { game_id, ticket }: Pending) -> Result<()> {
    let p = Profile::get(&game_id, 0)?;
    if p.id == SHARED || !ticket.fresh(shared()?) || p.state_path().try_exists()? {
        return Ok(());
    }
    if ticket.launch {
        // A timed-out sender might already have launched locally. No retries or manual fallback.
        handoff::receive_shared(p, &ticket)?;
    } else if let Some((image, start)) = process::instance(ticket.pid)
        && start == ticket.started
    {
        if p.id == "silver-palace" {
            super::silver::time_only(ticket.pid, start, &image);
        } else {
            follow_client(&image);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
