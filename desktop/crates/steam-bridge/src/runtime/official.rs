//! Only the publisher-launcher mode owns a process tree. No game launched by Mira uses this path.

use std::{
    collections::HashMap,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, ensure};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

use super::{log, task::Request};
use crate::{
    model::{Profile, RuntimeConfig, named, same},
    process::{self, Process},
};

struct Session<'a> {
    profile: Profile<'a>,
    config: &'a RuntimeConfig,
    launcher_root: &'a Path,
    game_root: PathBuf,
    owned: HashMap<u32, (PathBuf, i64)>,
}

fn under(path: &Path, root: &Path) -> bool {
    path.ancestors().skip(1).any(|parent| same(parent, root))
}

impl<'a> Session<'a> {
    fn new(profile: Profile<'a>, config: &'a RuntimeConfig, pid: u32, ticks: i64) -> Result<Self> {
        let launcher_root = config.launcher.parent().context("官方启动器路径无效。")?;
        let game_root = profile.game_root(&config.game)?;
        ensure!(
            launcher_root.is_absolute() && game_root.is_absolute() && pid != 0 && ticks > 0,
            "启动记录无效。"
        );
        Ok(Self {
            profile,
            config,
            launcher_root,
            game_root,
            owned: HashMap::from([(pid, (config.launcher.clone(), ticks))]),
        })
    }

    fn accepts(&self, path: &Path) -> bool {
        let profile = self.profile;
        if profile.generic() {
            return same(path, &self.config.launcher)
                || same(path, &self.config.game)
                || self
                    .config
                    .client
                    .as_deref()
                    .is_some_and(|client| same(path, client));
        }
        profile
            .launchers
            .iter()
            .chain(profile.games)
            .chain(profile.helpers)
            .any(|name| named(path, name))
            && (under(path, self.launcher_root)
                || under(path, &self.game_root)
                || (profile.id == "wuthering-waves" && named(path, "msedgewebview2.exe")))
    }

    /// A launcher can hand the game off through several processes. Keep exited
    /// parents for that handoff, but never follow a reused PID into another tree.
    fn observe(&mut self, running: &[Process]) {
        loop {
            let before = self.owned.len();
            for child in running {
                let Some((_, parent_started)) = self.owned.get(&child.parent) else {
                    continue;
                };
                if self.owned.contains_key(&child.pid)
                    || process::start_ticks(child.parent)
                        .is_some_and(|time| time != *parent_started)
                {
                    continue;
                }
                if let Some((path, started)) = process::instance(child.pid)
                    && started >= *parent_started
                    && self.accepts(&path)
                {
                    self.owned.insert(child.pid, (path, started));
                }
            }
            if self.owned.len() == before {
                return;
            }
        }
    }

    fn launcher(&self, path: &Path) -> bool {
        if self.profile.generic() {
            return same(path, &self.config.launcher);
        }
        self.profile.launchers.iter().any(|name| named(path, name))
            && under(path, self.launcher_root)
    }

    fn cleanup(&self, launchers_only: bool) {
        for (&pid, (path, started)) in &self.owned {
            if (!launchers_only || self.launcher(path))
                && self.accepts(path)
                && let Err(error) = process::close(pid, *started, path)
            {
                log(self.profile, &format!("启动器收尾失败，PID={pid}，{error}"));
            }
        }
    }

    /// Steam sometimes directs screenshot notifications to the launcher's overlay.
    /// Only retire that duplicate once the game's own overlay has appeared.
    fn keep_game_overlay(&self, running: &[Process], game: &Path, steam: &Path) {
        let ui = steam.join("gameoverlayui64.exe");
        let mut for_game = false;
        let mut duplicates = Vec::new();
        for process in running
            .iter()
            .filter(|p| p.name.eq_ignore_ascii_case("gameoverlayui64.exe"))
        {
            let Some((path, started)) = process::instance(process.pid) else {
                continue;
            };
            if !same(&path, &ui) {
                continue;
            }
            let Some(command) = process::command_line(process.pid) else {
                continue;
            };
            let Some(pid) = overlay_target(&command, self.profile.app_id) else {
                continue;
            };
            let Some((image, created)) = process::instance(pid) else {
                continue;
            };
            if created > started {
                continue;
            }
            if same(&image, game) {
                for_game = true;
            } else if self
                .owned
                .get(&pid)
                .is_some_and(|(_, time)| *time == created)
                && under(&image, self.launcher_root)
            {
                duplicates.push((process.pid, started));
            }
        }
        if for_game {
            for (pid, time) in duplicates {
                let _ = process::close(pid, time, &ui);
            }
        }
    }
}

fn overlay_target(command: &str, app: u32) -> Option<u32> {
    let number = |arg: &str| {
        let mut words = command.split_whitespace();
        words.find(|word| *word == arg)?;
        words.next()?.parse::<u32>().ok()
    };
    if number("-gameid")? == app {
        number("-pid")
    } else {
        None
    }
}

fn launcher_running(profile: Profile, root: &Path, list: &[Process]) -> bool {
    list.iter().any(|p| {
        profile
            .launchers
            .iter()
            .any(|name| p.name.eq_ignore_ascii_case(name))
            && process::image_path(p.pid).is_some_and(|path| under(&path, root))
    })
}

pub(super) fn launch(profile: Profile, config: &RuntimeConfig, game: &Path) -> Result<()> {
    let launcher = &config.launcher;
    let folder = launcher.parent().context("请设置官方启动器。")?;
    ensure!(
        !process::running(launcher) && !launcher_running(profile, folder, &process::processes()?),
        "请先完全退出官方启动器（包括托盘），再从 Steam 开始游戏。"
    );
    let mut request = Request::new(config)?;
    let mut command = Command::new(launcher);
    command.current_dir(folder).creation_flags(CREATE_NO_WINDOW);
    if profile.id == "endfield" {
        command.arg("--game=endfield");
    }
    let child = command.spawn()?;
    request.launcher_pid = child.id();
    request.launcher_start_ticks =
        process::start_ticks(child.id()).context("无法确认启动器进程。")?;
    let mut session = Session::new(profile, config, child.id(), request.launcher_start_ticks)?;
    log(profile, "已打开官方启动器，请在启动器中开始游戏。");
    let result = request
        .dispatch(profile)
        .and_then(|()| wait(&mut session, game, &config.steam_root));
    session.cleanup(true);
    result
}

fn wait(session: &mut Session, game: &Path, steam: &Path) -> Result<()> {
    let launched = Instant::now();
    let mut playing = false;
    let mut next_overlay = launched;
    loop {
        let list = process::processes()?;
        session.observe(&list);
        let running = list.iter().any(|p| {
            named(game, &p.name) && process::image_path(p.pid).is_some_and(|path| same(&path, game))
        });
        if running {
            playing = true;
            if Instant::now() >= next_overlay {
                session.keep_game_overlay(&list, game, steam);
                next_overlay = Instant::now() + Duration::from_secs(5);
            }
        } else if playing
            || (launched.elapsed() >= Duration::from_secs(15)
                && !launcher_running(session.profile, session.launcher_root, &list))
        {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(if playing { 1000 } else { 500 }));
    }
}

/// The scheduled task survives Steam's Stop button. It only cleans up descendants
/// recorded for the launcher started in this session.
pub(super) fn watch(
    profile: Profile,
    config: &RuntimeConfig,
    pid: u32,
    ticks: i64,
    alive: impl Fn() -> bool,
) -> Result<()> {
    let mut session = Session::new(profile, config, pid, ticks)?;
    if !alive() {
        return Ok(());
    }
    loop {
        if let Ok(list) = process::processes() {
            session.observe(&list);
        }
        if !alive() {
            break;
        }
        thread::sleep(Duration::from_millis(500));
    }
    session.cleanup(false);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn official_session_excludes_other_clients_and_unrelated_files() {
        let config = RuntimeConfig {
            launcher: r"D:\Launcher\launcher.exe".into(),
            game: r"D:\Game\Endfield.exe".into(),
            ..Default::default()
        };
        let session = Session::new(Profile::get("endfield", 0).unwrap(), &config, 1, 1).unwrap();
        assert!(session.accepts(Path::new(r"d:\launcher\2.0\Games.exe")));
        assert!(session.accepts(&config.game));
        assert!(!session.accepts(Path::new(r"D:\Game2\Endfield.exe")));
        assert!(!session.accepts(Path::new(r"D:\Launcher\other.exe")));
        assert!(!session.accepts(Path::new(r"D:\Other\Games.exe")));
    }

    #[test]
    fn overlay_matches_this_app_and_target_only() {
        assert_eq!(
            overlay_target("ui -pid 132 -gameid 4732690", 4732690),
            Some(132)
        );
        assert_eq!(overlay_target("ui -gameid 47326900 -pid 33", 4732690), None);
        assert_eq!(overlay_target("ui -gameid 4732690 -pid 33x", 4732690), None);
    }
}
