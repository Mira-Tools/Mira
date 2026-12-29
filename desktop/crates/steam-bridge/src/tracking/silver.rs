//! Steam counts the publisher's tray and monitor as well as the actual game.
//! The sender is outside that tree. It can finish the launch even after Steam
//! has closed its own copy of the bridge.

use std::{
    fs::{self, File},
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

use crate::{
    detect,
    model::{Profile, SHARED, SPACEWAR, named, same},
    process::{self, Process},
    runtime::log,
};

const CLIENT: &str = "SilverPalaceClient-Win64-Shipping.exe";
const BOOT: &str = "SilverPalaceClient.exe";
const QUIET: Duration = Duration::from_secs(20);
const GRACE: Duration = Duration::from_secs(4);

#[cfg(test)]
mod tests;

#[derive(Debug, Deserialize, Serialize)]
pub(super) struct Receipt {
    pid: u32,
    started: i64,
}

struct Instance {
    id: Receipt,
    path: PathBuf,
}

impl Instance {
    fn read(pid: u32) -> Option<Self> {
        let (path, started) = process::instance(pid)?;
        Some(Self {
            id: Receipt { pid, started },
            path,
        })
    }

    fn alive(&self) -> bool {
        process::alive(self.id.pid, self.id.started, &self.path)
    }

    fn matches(&self, other: &Self) -> bool {
        self.id.pid == other.id.pid
            && self.id.started == other.id.started
            && same(&self.path, &other.path)
    }

    /// True only if the client is still running after a confirmed shutdown.
    fn stalled_at_exit(&self, logs: &Path) -> bool {
        let mut exit = Shutdown::default();
        while self.alive() {
            if exit.stalled(&self.id, logs) {
                return true;
            }
            thread::sleep(Duration::from_secs(1));
        }
        false
    }

    fn close_hidden(&self, app: Profile) {
        if process::has_window(self.id.pid) == Some(false) {
            self.close(app);
        }
    }

    fn close(&self, app: Profile) {
        if !self.alive() {
            return;
        }
        let pid = self.id.pid;
        match process::close(pid, self.id.started, &self.path) {
            Ok(()) if self.alive() => log(app, &format!("白银之城残留进程仍在运行，PID={pid}。")),
            Ok(()) => log(
                app,
                &format!("白银之城已退出，清理本次残留进程 PID={pid}。"),
            ),
            Err(e) => log(app, &format!("白银之城退出清理失败，PID={pid}，{e}")),
        }
    }
}

impl Receipt {
    pub(super) fn new(pid: u32) -> Option<Self> {
        Some(Self {
            pid,
            started: process::start_ticks(pid)?,
        })
    }

    pub(super) fn follow(self, game: &Path, image: &Path, program: &Path, trace: Option<Trace>) {
        let (Some(root), Ok(app)) = (game.parent(), Profile::get(SHARED, SPACEWAR)) else {
            return;
        };
        if !named(game, BOOT) || !named(image, CLIENT) {
            return;
        }
        let first = Instance {
            id: self,
            path: program.into(),
        };
        let deadline = Instant::now() + Duration::from_secs(120);
        let session = loop {
            if let Ok(list) = process::processes()
                && let Some(session) = Session::find(&first, game, image, &list, trace.as_ref())
            {
                break session;
            }
            if Instant::now() >= deadline {
                log(app, "未确认白银之城本次启动的进程关系，跳过退出清理。");
                return;
            }
            thread::sleep(Duration::from_millis(300));
        };

        let logs = root.join(r"SilverPalace\Saved\Logs");
        log(
            app,
            &format!("跟踪白银之城客户端 PID={}。", session.client.id.pid),
        );
        if session.client.stalled_at_exit(&logs) {
            log(
                app,
                "白银之城已关闭窗口、网络和内置浏览器，进程仍停在退出阶段。",
            );
            session.client.close_hidden(app);
            if session.client.alive() {
                return;
            }
        }
        thread::sleep(GRACE);
        session.retire(&first, app);
    }
}

/// A timer has no ownership over the game. Stop counting without closing anything.
pub(super) fn time_only(pid: u32, started: i64, image: &Path) {
    let Some(folder) = image
        .ancestors()
        .nth(3)
        .filter(|f| named(f, "SilverPalace") && named(image, CLIENT))
    else {
        super::follow_client(image);
        return;
    };
    let client = Instance {
        id: Receipt { pid, started },
        path: image.into(),
    };
    client.stalled_at_exit(&folder.join(r"Saved\Logs"));
}

struct Session {
    client: Instance,
    boot: Option<Instance>,
    launcher: Option<Instance>,
    monitors: Vec<Instance>,
}

impl Session {
    fn find(
        first: &Instance,
        game: &Path,
        image: &Path,
        list: &[Process],
        trace: Option<&Trace>,
    ) -> Option<Self> {
        let row = list.iter().find(|p| {
            p.name.eq_ignore_ascii_case(CLIENT)
                && process::image_path(p.pid).is_some_and(|path| same(&path, image))
        })?;
        let client = Instance::read(row.pid)?;
        if !same(&client.path, image) || client.id.started < first.id.started {
            return None;
        }
        let mut owned = Self {
            client,
            boot: None,
            launcher: None,
            monitors: Vec::new(),
        };
        if first.matches(&owned.client) {
            return Some(owned);
        }
        let boot = Instance::read(row.parent)?;
        if !same(&boot.path, game)
            || !(first.id.started..=owned.client.id.started).contains(&boot.id.started)
        {
            return None;
        }
        if !first.matches(&boot) {
            if !named(&first.path, "Aurora.exe") {
                return None;
            }
            let parent = list.iter().find(|p| p.pid == boot.id.pid)?.parent;
            let launcher = Instance::read(parent)?;
            let monitor = monitor_path(game, &launcher.path)?;
            if !(first.id.started..=boot.id.started).contains(&launcher.id.started) {
                return None;
            }
            // The vendor's intermediate Launcher.exe may already have exited.
            // In that case require Steam's record of this exact handoff as well.
            let publisher = list.iter().find(|p| p.pid == parent)?;
            let direct = publisher.parent == first.id.pid
                || list.iter().any(|p| {
                    p.pid == publisher.parent
                        && p.parent == first.id.pid
                        && p.name.eq_ignore_ascii_case("Launcher.exe")
                });
            if !direct
                && !trace.is_some_and(|t| t.tracked([first.id.pid, parent, boot.id.pid, row.pid]))
            {
                return None;
            }
            owned.monitors = list
                .iter()
                .filter(|p| p.parent == parent && named(&monitor, &p.name))
                .filter_map(|p| Instance::read(p.pid))
                .filter(|m| m.id.started >= launcher.id.started && same(&m.path, &monitor))
                .collect();
            owned.launcher = Some(launcher);
        }
        owned.boot = Some(boot);
        Some(owned)
    }

    fn can_retire(&self) -> bool {
        // A new bootstrap or game must never lose its launcher, even if it reused a PID.
        process::processes().is_ok_and(|list| {
            !list.iter().any(|p| {
                p.name.eq_ignore_ascii_case(CLIENT)
                    || (p.name.eq_ignore_ascii_case(BOOT)
                        && !self
                            .boot
                            .as_ref()
                            .is_some_and(|boot| p.pid == boot.id.pid && boot.alive()))
            })
        })
    }

    fn retire(&self, first: &Instance, app: Profile) {
        if !self.can_retire() {
            return;
        }
        if let Some(boot) = &self.boot {
            boot.close_hidden(app);
            if boot.alive() {
                return;
            }
        }
        if let Some(launcher) = &self.launcher {
            // The publisher can show its main window again on return from the game.
            // Closing that window can also just send this launcher back to the tray.
            if process::request_window_close(launcher.id.pid, launcher.id.started, &launcher.path) {
                thread::sleep(Duration::from_secs(2));
                if !self.can_retire() {
                    return;
                }
            }
            launcher.close(app);
            if launcher.alive() {
                return;
            }
            for monitor in &self.monitors {
                monitor.close_hidden(app);
            }
        }
        if named(&first.path, "Aurora.exe") {
            first.close_hidden(app);
        }
    }
}

fn monitor_path(game: &Path, launcher: &Path) -> Option<PathBuf> {
    let mut root = game.parent()?.parent()?;
    if named(root, "Game") {
        root = root.parent()?;
    }
    let folder = launcher.parent()?;
    if !same(folder, root) && !same(folder.parent()?, root) {
        return None;
    }
    let edition = ["CN", "Global", "Bilibili"]
        .into_iter()
        .find(|edition| named(launcher, &format!("SilverPalaceLauncher{edition}.exe")))?;
    Some(folder.join(format!("SilverPalaceMonitor{edition}.exe")))
}

fn tail(file: &Path, from: u64) -> Option<String> {
    let mut f = File::open(file).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(from.max(len.saturating_sub(64 * 1024))))
        .ok()?;
    let mut bytes = Vec::new();
    f.take(64 * 1024).read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

pub(super) struct Trace {
    file: PathBuf,
    offset: u64,
}

impl Trace {
    pub(super) fn begin() -> Option<Self> {
        let file = detect::steam_root().ok()?.join(r"logs\gameprocess_log.txt");
        let offset = file.metadata().ok()?.len();
        Some(Self { file, offset })
    }

    fn tracked(&self, pids: [u32; 4]) -> bool {
        let Some(lines) = tail(&self.file, self.offset) else {
            return false;
        };
        let mut lines = lines.lines();
        pids.into_iter().all(|pid| {
            let marker = format!("] AppID 480 adding PID {pid} ");
            lines.any(|line| line.contains(&marker))
        })
    }
}

#[derive(Default)]
struct Shutdown {
    seen_window: bool,
    quiet: Option<(Instant, (i64, u64, u64))>,
}

impl Shutdown {
    fn stalled(&mut self, id: &Receipt, logs: &Path) -> bool {
        let window = process::has_window(id.pid);
        self.seen_window |= window == Some(true);
        let sample = (self.seen_window && window == Some(false))
            .then(|| process::activity(id.pid, id.started))
            .flatten();
        // Check both logs at the start and end of the quiet period, without
        // scanning a large browser log on every poll in between.
        let starting = self.quiet.is_none_or(|(_, last)| Some(last) != sample);
        let ready = self.observe(Instant::now(), sample);
        if (starting || ready) && sample.is_some() && !shutdown_logged(id, logs) {
            self.quiet = None;
            return false;
        }
        ready
    }

    fn observe(&mut self, now: Instant, sample: Option<(i64, u64, u64)>) -> bool {
        if let Some((since, last)) = self.quiet
            && Some(last) == sample
        {
            return now.duration_since(since) >= QUIET;
        }
        self.quiet = sample.map(|value| (now, value));
        false
    }
}

fn modified(path: &Path) -> Option<i64> {
    let stamp = fs::metadata(path).ok()?.last_write_time();
    i64::try_from(stamp)
        .ok()?
        .checked_add(process::FILETIME_EPOCH)
}

fn shutdown_logged(id: &Receipt, logs: &Path) -> bool {
    let cef = logs.join("cef3.log");
    let Some(time) = modified(&cef).filter(|&t| t >= id.started) else {
        return false;
    };
    let Ok(entries) = fs::read_dir(logs) else {
        return false;
    };
    let network_stopped = entries.flatten().any(|file| {
        let name = file.file_name();
        let name = name.to_string_lossy();
        name.starts_with("netsilver_")
            && name.ends_with(".log")
            && modified(&file.path())
                .is_some_and(|t| t >= id.started && t.abs_diff(time) <= 10 * 10_000_000)
            && tail(&file.path(), 0)
                .is_some_and(|text| text.contains("SilverNet::ShutdownAllWorkers"))
    });
    if !network_stopped {
        return false;
    }
    // CEF may append hundreds of KiB of histograms after the PID-specific
    // shutdown message. Stream up to the matching line, wherever it occurs.
    let Ok(file) = File::open(cef) else {
        return false;
    };
    let pid = format!("[{}:", id.pid);
    let mut reader = BufReader::new(file);
    let mut line = Vec::new();
    while let Ok(1..) = reader.read_until(b'\n', &mut line) {
        if line.starts_with(pid.as_bytes())
            && String::from_utf8_lossy(&line).contains("found at shutdown")
        {
            return true;
        }
        line.clear();
    }
    false
}
