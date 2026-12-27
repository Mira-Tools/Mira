//! One Steam process per account. The first ticket wakes it and later tickets
//! join it, including tickets arriving while Steam is still starting the process.

use std::{
    collections::HashMap,
    fs,
    os::windows::io::OwnedHandle,
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

use anyhow::{Result, ensure};
use serde::Deserialize;

use super::{Pending, shared};
use crate::{
    model::{load, save},
    process,
    runtime::log,
};

const WAIT: Duration = Duration::from_secs(5);

pub(super) fn acquire(name: &str) -> Result<OwnedHandle> {
    let deadline = Instant::now() + WAIT;
    loop {
        match process::lock(name) {
            Ok(Some(guard)) => return Ok(guard),
            // An unelevated timer can see an elevated writer's mutex but not open it for all access.
            Err(error) if !process::locked(name) => return Err(error),
            _ => {}
        }
        ensure!(
            Instant::now() < deadline,
            "Steam 正在处理另一项操作，请稍后重试。"
        );
        thread::sleep(Duration::from_millis(25));
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Requests {
    Batch(Vec<Pending>),
    Single(Pending),
}

impl Pending {
    fn live(&self) -> bool {
        shared().is_ok_and(|app| self.ticket.fresh(app))
            && process::start_ticks(self.ticket.pid) == Some(self.ticket.started)
    }
}

pub(super) struct Inbox {
    path: PathBuf,
    gate: String,
    active: String,
}

impl Inbox {
    pub fn for_account(owner: u64) -> Result<Self> {
        Ok(Self {
            path: shared()?.home().join(format!("playing-{owner}.json")),
            gate: format!(r"Local\Mira-Spacewar-Queue-{owner}"),
            active: format!(r"Local\Mira-Spacewar-Session-{owner}"),
        })
    }

    fn read(&self) -> Result<Vec<Pending>> {
        if !self.path.try_exists()? {
            return Ok(Vec::new());
        }
        let mut requests = match load(&self.path)? {
            Requests::Batch(batch) => batch,
            Requests::Single(item) => vec![item],
        };
        requests.retain(Pending::live);
        Ok(requests)
    }

    pub fn send(
        &self,
        next: Pending,
        steam_running_app: impl Fn() -> bool,
        wake: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let deadline = Instant::now() + WAIT;
        loop {
            let guard = acquire(&self.gate)?;
            let mut requests = self.read()?;
            let start = !process::locked(&self.active) && requests.is_empty();
            if start && steam_running_app() {
                // Steam may still be retiring the previous session. An independently
                // started copy of Valve's example is never replaced or closed.
                drop(guard);
                ensure!(
                    Instant::now() < deadline,
                    "Spacewar 正在独立运行，请先退出后再从 Mira 启动游戏。"
                );
                thread::sleep(Duration::from_millis(100));
                continue;
            }
            ensure!(next.live(), "本次启动已结束。");
            requests.push(next);
            save(&self.path, &requests)?;
            if start && let Err(error) = wake() {
                let _ = fs::remove_file(&self.path);
                return Err(error);
            }
            return Ok(());
        }
    }

    /// False means a manual library click. The last worker and a new sender
    /// decide who owns the Steam process under the same lock, so no ticket is stranded.
    pub fn serve(&self, follow: impl Fn(Pending) -> Result<()> + Sync) -> Result<bool> {
        let guard = acquire(&self.gate)?;
        if process::locked(&self.active) {
            return Ok(true);
        }
        if !self.path.try_exists()? {
            return Ok(false);
        }
        let Some(active) = process::lock(&self.active)? else {
            return Ok(true);
        };
        drop(guard);

        thread::scope(|scope| -> Result<bool> {
            let mut workers = HashMap::new();
            let follow = &follow;
            loop {
                workers.retain(|_, job: &mut thread::ScopedJoinHandle<'_, ()>| !job.is_finished());
                if workers.is_empty() || self.path.try_exists()? {
                    let _guard = acquire(&self.gate)?;
                    if self.path.try_exists()? {
                        let batch = self.read();
                        fs::remove_file(&self.path)?;
                        for request in batch? {
                            let key = (
                                request.ticket.pid,
                                request.ticket.started,
                                request.ticket.launch,
                            );
                            if workers.contains_key(&key) {
                                continue;
                            }
                            // A loader can wait for the actual client or return a report.
                            // Keep accepting other games while this one is starting.
                            let job = scope.spawn(move || {
                                if let Err(error) = follow(request)
                                    && let Ok(app) = shared()
                                {
                                    log(app, &format!("Spacewar 启动请求已结束：{error:#}"));
                                }
                            });
                            workers.insert(key, job);
                        }
                    }
                    if workers.is_empty() {
                        drop(active);
                        return Ok(true);
                    }
                }
                thread::sleep(Duration::from_millis(150));
            }
        })
    }
}

#[cfg(test)]
mod tests;
