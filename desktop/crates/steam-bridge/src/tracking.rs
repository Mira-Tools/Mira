//! The same Steam entry can wake Mira, start a prepared game, or just follow an elevated game
//! that Steam cannot start. Only the library button has no pending ticket.
mod handoff;
mod silver;
pub mod spacewar;
use crate::{detect, model::*, process, steam};
use anyhow::{Context, Result, ensure};
pub use handoff::start_game;
use serde::{Deserialize, Serialize};
use std::{
    env, fs,
    path::{Path, PathBuf},
    ptr, thread,
    time::{Duration, Instant, SystemTime},
};
use windows_sys::Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL};

const FRESH: Duration = Duration::from_secs(90);
#[derive(Serialize, Deserialize)]
struct Ticket {
    app: u32,
    pid: u32,
    started: i64,
    at: SystemTime,
    /// For an overlay launch this identifies the live sender. No executable or arguments on disk.
    #[serde(default)]
    launch: bool,
}
impl Ticket {
    fn fresh(&self, p: Profile) -> bool {
        self.app == p.app_id && self.at.elapsed().is_ok_and(|age| age < FRESH)
    }
}
fn ticket(p: Profile) -> PathBuf {
    p.home().join("mira-playing.json")
}

fn enabled(p: Profile, c: &RuntimeConfig, s: &Installation, user: &Path) -> Result<bool> {
    Ok(s.phase == "enabled"
        && p.id == s.game_id
        && c.game_id == p.id
        && (c.app_id == 0 || c.app_id == p.app_id)
        && (s.app_id == 0 || s.app_id == p.app_id)
        && same(&s.runtime_executable, &p.runtime_exe())
        && same(&s.steam_root, &c.steam_root)
        && s.task_name == c.task_name
        && c.task_name == p.task_name()?
        && same(user, &profile_dir(c)))
}
fn steam_pid(s: &Installation) -> Option<u32> {
    const KEY: &str = r"Software\Valve\Steam\ActiveProcess";
    if s.steam_id == 0 || reg_dword(KEY, "ActiveUser") != Some(s.steam_id as u32) {
        return None;
    }
    let pid = reg_dword(KEY, "pid")?;
    same(&process::image_path(pid)?, &s.steam_root.join("steam.exe")).then_some(pid)
}
fn active(s: &Installation) -> bool {
    steam_pid(s).is_some()
}

fn routed(p: Profile, s: &Installation) -> Result<bool> {
    let root = detect::steam_root()?;
    if !same(&s.steam_root, &root) || !active(s) || !steam::points_to_bridge(s)? {
        return Ok(false);
    }
    let path = steam::manifest(&root, p)?;
    if !path.is_file() || !same(&path, &s.manifest_path) {
        return Ok(false);
    }
    if s.native_folder.is_some() {
        return Ok(
            steam::discovery::native_folder(&root, p, &s.steam_executable)?
                .is_some_and(|dir| same(&dir, &s.bridge_directory)),
        );
    }
    let manifest = steam::parse(&fs::read_to_string(&path)?)?;
    let dir = path
        .parent()
        .context("Steam 安装位置无效")?
        .join("common")
        .join(p.directory());
    Ok(manifest["appstate"]["appid"] == p.app_id.to_string()
        && manifest["appstate"]["installdir"] == p.directory()
        && same(&dir, &s.bridge_directory)
        && !s.token.is_empty()
        && fs::read_to_string(dir.join(".endfield-steam-bridge"))? == s.token
        && dir
            .join(p.validate_executable(&s.steam_executable)?)
            .is_file())
}

/// A stale installation record alone cannot be used to start a library entry safely.
pub fn route_error(p: Profile, s: &Installation) -> Option<String> {
    if s.phase != "enabled" || !active(s) {
        return None;
    }
    match routed(p, s) {
        Ok(true) => None,
        Ok(false) => Some("Steam 的启动设置已更改。请退出 Steam，重新应用此游戏的设置。".into()),
        Err(error) => Some(format!("无法核对 Steam 启动设置：{error:#}")),
    }
}

// Steam and Task Scheduler both keep the original absolute path. Updating only the bundled
// helper would leave those entries pointing at a host which cannot consume a tracking ticket.
fn upgradable(saved: &str) -> bool {
    let parse = |v: &str| -> Option<[u32; 3]> {
        v.split('.')
            .map(|part| part.parse().ok())
            .collect::<Option<Vec<_>>>()?
            .try_into()
            .ok()
    };
    matches!((parse(saved),parse(VERSION)),(Some(old),Some(new)) if old>=[0,3,0] && old<new)
}

pub fn upgrade(p: Profile, c: &RuntimeConfig, s: &mut Installation, user: &Path) -> Result<()> {
    if !upgradable(&s.version) || !enabled(p, c, s, user)? || process::running(&p.runtime_exe()) {
        return Ok(());
    }
    let exe = p.runtime_exe();
    let source = env::current_exe()?;
    if !same(&source, &bundled(c)?) || !exe.is_file() {
        return Ok(());
    }
    for dir in [p.home(), p.home().join("app"), exe.clone()] {
        use std::os::windows::fs::MetadataExt;
        ensure!(
            fs::symlink_metadata(&dir)?.file_attributes() & 0x400 == 0,
            "桥接路径不能包含目录链接"
        );
    }
    let backup = exe.with_file_name(format!("steam-bridge-{}.bak", uuid::Uuid::new_v4()));
    let temp = backup.with_extension("tmp");
    fs::copy(&source, &temp)?;
    fs::copy(&exe, &backup)?;
    if let Err(e) = fs::rename(&temp, &exe) {
        let _ = fs::remove_file(temp);
        return Err(e.into());
    }
    s.version = VERSION.to_owned();
    if let Err(e) = save(&p.state_path(), s) {
        fs::rename(backup, exe)?;
        return Err(e);
    }
    Ok(())
}

fn bundled(c: &RuntimeConfig) -> Result<PathBuf> {
    Ok(resolved_manager(&c.qaqr_path)
        .parent()
        .context("Mira 安装路径无效")?
        .join(r"resources\app\resources\steam-bridge\steam-bridge.exe"))
}

fn client(image: &Path) -> Option<(u32, i64)> {
    let name = image.file_name()?;
    process::processes().ok()?.into_iter().find_map(|pr| {
        if !name.eq_ignore_ascii_case(&pr.name) {
            return None;
        }
        let (file, started) = process::instance(pr.pid)?;
        same(&file, image).then_some((pr.pid, started))
    })
}
struct Session<'a> {
    profile: Profile<'a>,
    config: RuntimeConfig,
    image: PathBuf,
    steam: u32,
}

fn session<'a>(game_id: &'a str, game: &Path, user: &Path) -> Result<Option<Session<'a>>> {
    let base = Profile::get(game_id, 0)?;
    if !base.config_path().is_file() || !base.state_path().is_file() {
        return Ok(None);
    }
    let c: RuntimeConfig = load(&base.config_path())?;
    let s: Installation = load(&base.state_path())?;
    let p = Profile::get(game_id, if c.app_id == 0 { s.app_id } else { c.app_id })?;
    let Some(steam) = steam_pid(&s) else {
        return Ok(None);
    };
    if !enabled(p, &c, &s, user)? || env::var("SteamAppId").ok() == Some(p.app_id.to_string()) {
        return Ok(None);
    }
    let image = c.image(p)?;
    if !same(game, &c.game) && !same(&image, &p.game_image(game)?) {
        return Ok(None);
    }
    Ok(Some(Session {
        profile: p,
        config: c,
        image,
        steam,
    }))
}

pub fn notify(req: &GameRequest) -> Result<bool> {
    let (Some(game), Some(user)) = (&req.game, &req.qaqr_user_data) else {
        return Ok(false);
    };
    if req.record_time == Some(false) {
        return Ok(false);
    }
    let Some(session) = session(&req.game_id, game, user)? else {
        return if req.record_time == Some(true) {
            spacewar::track(req, game)
        } else {
            Ok(false)
        };
    };
    let p = session.profile;
    let Some(_watch) = process::lock(&format!(r"Local\Mira-Steam-Notify-{}", p.app_id))? else {
        return Ok(false);
    };
    let start = Instant::now();
    let (pid, started) = loop {
        if let Some(found) = client(&session.image) {
            break found;
        }
        if start.elapsed() >= Duration::from_secs(120) {
            return Ok(false);
        }
        thread::sleep(Duration::from_millis(500));
    };
    send(
        &session,
        user,
        Ticket {
            app: p.app_id,
            pid,
            started,
            at: SystemTime::now(),
            launch: false,
        },
    )
}

fn send(session: &Session, user: &Path, order: Ticket) -> Result<bool> {
    let p = session.profile;
    let c = &session.config;
    // A click in the library may still be concluding the brief wake-up of an independent Mira.
    let key = format!(r"Software\Valve\Steam\Apps\{}", p.app_id);
    let idle = Instant::now();
    while reg_dword(&key, "Running") == Some(1)
        || process::locked(&format!(r"Local\SteamBridge-{}", p.id))
    {
        if idle.elapsed() >= Duration::from_secs(8) {
            return Ok(false);
        }
        thread::sleep(Duration::from_millis(250));
    }
    // The periodic version check can be finishing as a game starts.
    let wait = Instant::now();
    let _lock = loop {
        if let Some(lock) = process::lock(r"Local\EndfieldSteamBridgeManager")? {
            break lock;
        }
        ensure!(wait.elapsed() < Duration::from_secs(5), "桥接设置正在更新");
        thread::sleep(Duration::from_millis(100));
    };
    let mut s: Installation = load(&p.state_path())?;
    if !enabled(p, c, &s, user)? || !routed(p, &s)? || reg_dword(&key, "Installed") != Some(1) {
        return Ok(false);
    }
    upgrade(p, c, &mut s, user)?;
    ensure!(
        s.version == VERSION && p.runtime_exe().is_file(),
        "请在 Mira 中重新应用这款游戏的 Steam 设置"
    );
    let path = ticket(p);
    if load::<Ticket>(&path)
        .is_ok_and(|t| t.fresh(p) && t.pid == order.pid && t.started == order.started)
    {
        return Ok(false);
    }
    if process::start_ticks(order.pid) != Some(order.started)
        || steam_pid(&s) != Some(session.steam)
    {
        return Ok(false);
    }
    save(&path, &order)?;
    if let Err(error) = open_entry(&format!("steam://run/{}", p.app_id)) {
        let _ = fs::remove_file(path);
        return Err(error);
    }
    Ok(true)
}

fn open_entry(link: &str) -> Result<()> {
    let uri = wide(link);
    let rc = unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            wide("open").as_ptr(),
            uri.as_ptr(),
            ptr::null(),
            ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    if rc as isize <= 32 {
        anyhow::bail!("无法通知 Steam，请检查 Steam 是否已启动")
    }
    Ok(())
}

pub fn receive(p: Profile, c: &RuntimeConfig) -> Result<bool> {
    follow(p, c, &ticket(p))
}

fn follow(p: Profile, c: &RuntimeConfig, path: &Path) -> Result<bool> {
    if !path.try_exists()? {
        return Ok(false);
    }
    let t = load::<Ticket>(path);
    fs::remove_file(path)?;
    let t = t?;
    if !t.fresh(p) {
        return Ok(false);
    }
    if t.launch {
        // Even an expired sender is a game request, never another click on the library button.
        if let Err(error) = handoff::receive(p, c, &t) {
            crate::runtime::log(p, &format!("本次游戏启动请求已结束：{error:#}"));
        }
        return Ok(true);
    }
    let image = c.image(p)?;
    if !process::instance(t.pid)
        .is_some_and(|(f, started)| started == t.started && same(&f, &image))
    {
        return Ok(true);
    }
    follow_client(&image);
    Ok(true)
}

fn follow_client(image: &Path) {
    let mut last = Instant::now();
    loop {
        thread::sleep(Duration::from_millis(500));
        if process::running(image) {
            last = Instant::now()
        } else if last.elapsed() >= Duration::from_secs(2) {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ticket_is_for_one_edition_and_one_launch() {
        let mut t = Ticket {
            app: NTE_TW.app_id,
            pid: 12,
            started: 34,
            launch: false,
            at: SystemTime::now(),
        };
        assert!(t.fresh(NTE_TW));
        assert!(!t.fresh(PROFILES[3]));
        t.at -= FRESH;
        assert!(!t.fresh(NTE_TW));
    }

    #[test]
    fn steam_follows_only_the_client_and_consumes_even_an_early_exit() -> Result<()> {
        use std::{
            os::windows::process::CommandExt,
            process::{Command, Stdio},
        };
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
        let folder = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR"))?;
        let path = folder.path().join("playing.json");
        let game = folder.path().join("MiraSteamFixture.exe");
        fs::copy(system_program("sort.exe"), &game)?;
        let mut child = Command::new(&game)
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()?;
        let p = PROFILES[0];
        let (pid, started) = client(&game).context("fixture not found")?;
        let c = RuntimeConfig {
            game,
            qaqr_steam_managed: true,
            ..Default::default()
        };
        assert_eq!(child.id(), pid);
        let request = Ticket {
            app: p.app_id,
            pid,
            started,
            launch: false,
            at: SystemTime::now(),
        };
        save(&path, &request)?;
        let client_exit = thread::spawn(move || {
            thread::sleep(Duration::from_millis(650));
            child.wait()
        });
        let start = Instant::now();
        assert!(follow(p, &c, &path)?);
        assert!(client_exit.join().unwrap()?.success());
        assert!(start.elapsed() >= Duration::from_secs(2));
        assert!(!follow(p, &c, &path)?);
        save(&path, &request)?;
        assert!(follow(p, &c, &path)?);
        assert!(!path.exists());
        Ok(())
    }
}
