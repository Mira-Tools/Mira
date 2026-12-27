//! The process Steam creates must start the loader, before the client creates its graphics device.
//! The installed helper and the Steam copy exchange one launch over a private local pipe. A ticket
//! alone can never start a program. Both ends check the other process before exchanging any data.

use std::{
    env,
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    ptr, thread,
    time::{Duration, Instant, SystemTime},
};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use windows_sys::Win32::{
    Foundation::{ERROR_PIPE_CONNECTED, ERROR_PIPE_LISTENING, INVALID_HANDLE_VALUE},
    Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX, SECURITY_IDENTIFICATION,
        SECURITY_SQOS_PRESENT,
    },
    System::{
        Pipes::*,
        Threading::{CREATE_NEW_PROCESS_GROUP, DETACHED_PROCESS},
    },
};

use super::{Ticket, bundled, follow_client, send, session, silver};
use crate::{
    model::{Profile, RuntimeConfig, SPACEWAR, named, same, wide},
    process,
    runtime::log,
};

const LIMIT: u64 = 256 * 1024;
const CONNECT: Duration = Duration::from_secs(12);

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum Controller {
    #[default]
    Default,
    Steam,
    Direct,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Start {
    game_id: String,
    game: PathBuf,
    user_data: PathBuf,
    program: PathBuf,
    folder: PathBuf,
    arguments: Vec<String>,
    #[serde(default)]
    controller: Controller,
    client: Option<PathBuf>,
    record_time: Option<bool>,
    // Older Mira versions wait for the sender to exit before acknowledging launch.
    #[serde(default)]
    watch_exit: bool,
}

impl Start {
    fn shared_config(&self, p: Profile) -> Result<RuntimeConfig> {
        ensure!(
            self.controller == Controller::Steam
                && self.game_id == p.id
                && self.game.is_absolute()
                && self.game.is_file()
                && self.user_data.is_absolute(),
            "Steam 手柄请求与游戏不符"
        );
        if let Some(client) = &self.client {
            let expected = self.game.parent().map(|root| {
                root.join(r"SilverPalace\Binaries\Win64\SilverPalaceClient-Win64-Shipping.exe")
            });
            ensure!(
                p.id == "silver-palace" && expected.is_some_and(|path| same(client, &path)),
                "白银之城客户端路径不符"
            );
        }
        Ok(RuntimeConfig {
            game_id: self.game_id.clone(),
            game: self.game.clone(),
            client: self.client.clone(),
            qaqr_user_data: self.user_data.clone(),
            ..Default::default()
        })
    }

    fn reports_result(&self) -> bool {
        self.game_id == "arknights"
            && named(&self.program, "ArkLoader.exe")
            && matches!(self.arguments.as_slice(),[launch,manifest,_,..] if launch=="--launch" && manifest=="--manifest")
    }

    fn eligible(&self, p: Profile, c: &RuntimeConfig) -> Result<bool> {
        let program = &self.program;
        let args = &self.arguments;
        if self.game_id != p.id
            || !program.is_absolute()
            || !self.folder.is_absolute()
            || !program.is_file()
            || !self.folder.is_dir()
            || !same(&self.user_data, &crate::model::profile_dir(c))
        {
            return Ok(false);
        }
        let image = c.image(p)?;
        let game_matches = |path: &Path| {
            same(path, &c.game)
                || same(path, &image)
                || (p.id == "wuthering-waves"
                    && p.game_root(&c.game)
                        .is_ok_and(|root| same(path, &root.join("Wuthering Waves.exe"))))
        };
        if !game_matches(&self.game) {
            return Ok(false);
        }
        if game_matches(program) {
            return Ok(true);
        }
        if self.reports_result() {
            return Ok(true);
        }
        // Keep a waiting companion, a manual launch and unrelated helpers outside Steam.
        if named(program, "EFMRLoader.exe")
            || (p.id == "endfield" && named(program, "EFFLoader.exe"))
        {
            return Ok(args.first().is_some_and(|arg| arg == "--game")
                && args.get(1).is_some_and(|arg| game_matches(Path::new(arg)))
                && !args.windows(2).any(|pair| pair == ["--start", "manual"]));
        }
        if p.id == "endfield" && named(program, "BetterEndfieldNext.Injector.exe") {
            return Ok(args
                .windows(2)
                .any(|pair| pair[0] == "--game" && game_matches(Path::new(&pair[1]))));
        }
        Ok((p.id == "neverness-to-everness" || p.generic())
            && named(program, "Aurora.exe")
            && args == &["--quick-start"])
    }

    fn spawn(&self) -> Result<Child> {
        // Use Steam's original process environment, including its app identity and overlay.
        Command::new(&self.program)
            .args(&self.arguments)
            .current_dir(&self.folder)
            .creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP)
            .stdin(Stdio::null())
            .stdout(if self.reports_result() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("无法从 Steam 启动 {}", self.program.display()))
    }
}

fn pipe_name(ticket: &Ticket) -> String {
    format!(
        r"\\.\pipe\Mira-Steam-{}-{}-{}",
        ticket.app, ticket.pid, ticket.started
    )
}

fn listen(ticket: &Ticket) -> Result<File> {
    let name = wide(pipe_name(ticket));
    // SAFETY: the pipe name is terminated and the returned handle has one owner.
    unsafe {
        let handle = CreateNamedPipeW(
            name.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_NOWAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            LIMIT as u32,
            4096,
            0,
            ptr::null(),
        );
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error().into());
        }
        Ok(File::from_raw_handle(handle))
    }
}

fn accept(pipe: &File, timeout: Duration) -> Result<u32> {
    let start = Instant::now();
    let handle = pipe.as_raw_handle();
    // SAFETY: the file keeps the handle open. Poll until connected, then use blocking reads.
    unsafe {
        loop {
            if ConnectNamedPipe(handle, ptr::null_mut()) != 0 {
                break;
            }
            let error = io::Error::last_os_error();
            match error.raw_os_error().map(|n| n as u32) {
                Some(ERROR_PIPE_CONNECTED) => break,
                Some(ERROR_PIPE_LISTENING) => {
                    ensure!(start.elapsed() < timeout, "Steam 没有及时响应");
                    thread::sleep(Duration::from_millis(30));
                }
                _ => return Err(error.into()),
            }
        }
        let mut pid = 0;
        if GetNamedPipeClientProcessId(handle, &mut pid) == 0
            || SetNamedPipeHandleState(handle, &PIPE_WAIT, ptr::null(), ptr::null()) == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        Ok(pid)
    }
}

fn connect(ticket: &Ticket) -> Result<File> {
    let pipe = OpenOptions::new()
        .read(true)
        .write(true)
        .security_qos_flags(SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION)
        .open(pipe_name(ticket))?;
    let mut pid = 0;
    // SAFETY: the file owns the handle and pid is a writable DWORD.
    let ok = unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut pid) };
    ensure!(ok != 0 && pid == ticket.pid, "启动请求来源不匹配");
    Ok(pipe)
}

fn write_message(pipe: &mut File, bytes: &[u8]) -> Result<()> {
    ensure!(bytes.len() <= LIMIT as usize, "启动请求过长");
    pipe.write_all(&(bytes.len() as u32).to_le_bytes())?;
    pipe.write_all(bytes)?;
    Ok(())
}

fn read_message(pipe: &mut File) -> Result<Vec<u8>> {
    let mut len = [0; 4];
    pipe.read_exact(&mut len)?;
    let size = u32::from_le_bytes(len);
    ensure!(size <= LIMIT as u32, "启动请求过长");
    let mut bytes = vec![0; size as usize];
    pipe.read_exact(&mut bytes)?;
    Ok(bytes)
}

enum Route {
    Local,
    Track,
    Steam(File),
}

fn prepare_shared(start: &Start) -> Result<Route> {
    let p = Profile::get(&start.game_id, 0)?;
    if p.state_path().is_file() || !start.eligible(p, &start.shared_config(p)?)? {
        return Ok(Route::Local);
    }
    let pid = std::process::id();
    let ticket = Ticket {
        app: SPACEWAR,
        pid,
        started: process::start_ticks(pid).context("无法确认启动请求")?,
        at: SystemTime::now(),
        launch: true,
    };
    let pipe = listen(&ticket)?;
    super::spacewar::send(p, ticket)?;
    let peer = accept(&pipe, CONNECT)?;
    let exe = env::current_exe()?;
    ensure!(
        process::elevated(peer) && process::image_path(peer).is_some_and(|path| same(&path, &exe)),
        "Spacewar 启动进程不匹配"
    );
    Ok(Route::Steam(pipe))
}

pub(super) fn receive_shared(p: Profile, ticket: &Ticket) -> Result<()> {
    ensure!(
        process::elevated(std::process::id())
            && process::elevated(ticket.pid)
            && process::alive(ticket.pid, ticket.started, &env::current_exe()?),
        "本次 Spacewar 启动请求已失效"
    );
    run_request(connect(ticket)?, p, None)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Plan {
    Local,
    Track,
    Spacewar,
    Dedicated,
}

// A Steam Input session counts automatically. Direct mapping keeps Steam out of
// the game process so it cannot introduce another emulated Xbox pad.
fn plan(dedicated: bool, controller: Controller, record_time: Option<bool>) -> Plan {
    match (dedicated, controller, record_time.unwrap_or(dedicated)) {
        (true, Controller::Steam, _) => Plan::Dedicated,
        (false, Controller::Steam, _) => Plan::Spacewar,
        (_, _, false) => Plan::Local,
        (true, Controller::Default, true) => Plan::Dedicated,
        _ => Plan::Track,
    }
}

fn prepare(start: &Start) -> Result<Route> {
    let dedicated = Profile::get(&start.game_id, 0)?.state_path().is_file();
    match plan(dedicated, start.controller, start.record_time) {
        Plan::Local => return Ok(Route::Local),
        Plan::Track => return Ok(Route::Track),
        Plan::Spacewar => return prepare_shared(start),
        Plan::Dedicated => {}
    }
    let Some(session) = session(&start.game_id, &start.game, &start.user_data)? else {
        return Ok(Route::Local);
    };
    let p = session.profile;
    if !process::elevated(session.steam) || !process::elevated(std::process::id()) {
        eprintln!("Steam 与游戏权限不同，本次只记录游玩时长。");
        return Ok(Route::Track);
    }
    if !same(&env::current_exe()?, &bundled(&session.config)?)
        || !start.eligible(p, &session.config)?
    {
        return Ok(Route::Track);
    }
    let pid = std::process::id();
    let order = Ticket {
        app: p.app_id,
        pid,
        started: process::start_ticks(pid).context("无法确认桥接进程")?,
        at: SystemTime::now(),
        launch: true,
    };
    let pipe = listen(&order)?;
    if !send(&session, &start.user_data, order)? {
        return Ok(Route::Local);
    }
    let peer = accept(&pipe, CONNECT)?;
    ensure!(
        process::elevated(peer)
            && process::image_path(peer).is_some_and(|path| same(&path, &p.runtime_exe())),
        "Steam 桥接进程不匹配"
    );
    Ok(Route::Steam(pipe))
}

pub fn start_game() -> Result<()> {
    let mut payload = Vec::new();
    io::stdin().take(LIMIT + 1).read_to_end(&mut payload)?;
    ensure!(payload.len() <= LIMIT as usize, "启动请求过长");
    let request: Start = serde_json::from_slice(&payload)?;
    let mut pipe = match prepare(&request) {
        Ok(Route::Local) => return reply("local"),
        Ok(Route::Track) => return reply("track"),
        Ok(Route::Steam(pipe)) => pipe,
        Err(e) => {
            // No command was sent. Dropping the pipe also cancels any late Steam callback.
            eprintln!("Steam 未接手，本次由 Mira 启动：{e:#}");
            return reply("local");
        }
    };
    // Once sent, a missing response cannot be distinguished from an already running game.
    let trace = request.watch_exit.then(silver::Trace::begin).flatten();
    write_message(&mut pipe, &payload)?;
    let response =
        read_message(&mut pipe).context("未收到 Steam 桥接的启动结果，请检查游戏是否已在运行")?;
    if !response.is_empty() {
        if request.watch_exit
            && request.game_id == "silver-palace"
            && let Some(image) = &request.client
            && let Ok(receipt) = serde_json::from_slice::<silver::Receipt>(&response)
        {
            drop(pipe);
            // Even if the manager closed during the handoff, the launcher is
            // running. Keep following it independently of the Steam host.
            let _ = reply("started");
            receipt.follow(&request.game, image, &request.program, trace);
            return Ok(());
        }
        bail!("{}", String::from_utf8_lossy(&response))
    }
    if request.reports_result() {
        return reply(&format!(
            "report:{}",
            String::from_utf8(read_message(&mut pipe)?)?
        ));
    }
    reply("started")
}

fn reply(text: &str) -> Result<()> {
    let mut out = io::stdout().lock();
    writeln!(out, "{text}")?;
    Ok(out.flush()?)
}

fn start_from_pipe(
    pipe: &mut File,
    p: Profile,
    config: Option<&RuntimeConfig>,
) -> Result<(Child, PathBuf, Option<silver::Receipt>)> {
    let request: Start = serde_json::from_slice(&read_message(pipe)?)?;
    let shared;
    let c = match config {
        Some(c) => c,
        None => {
            shared = request.shared_config(p)?;
            &shared
        }
    };
    ensure!(request.eligible(p, c)?, "游戏路径与 Steam 桥接设置不符");
    let image = c.image(p)?;
    ensure!(!process::running(&image), "游戏已在运行");
    let child = request.spawn()?;
    let receipt = if config.is_none()
        && request.watch_exit
        && p.id == "silver-palace"
        && request.client.is_some()
    {
        silver::Receipt::new(child.id())
    } else {
        None
    };
    Ok((child, image, receipt))
}

pub(super) fn receive(p: Profile, c: &RuntimeConfig, ticket: &Ticket) -> Result<()> {
    ensure!(
        process::elevated(std::process::id())
            && process::elevated(ticket.pid)
            && process::alive(ticket.pid, ticket.started, &bundled(c)?),
        "Mira 的启动请求已失效"
    );
    run_request(connect(ticket)?, p, Some(c))
}

fn run_request(mut pipe: File, p: Profile, config: Option<&RuntimeConfig>) -> Result<()> {
    let (mut child, image, receipt) = match start_from_pipe(&mut pipe, p, config) {
        Ok(started) => started,
        Err(error) => {
            write_message(&mut pipe, format!("{error:#}").as_bytes())?;
            return Err(error);
        }
    };
    let ack = receipt
        .as_ref()
        .map(serde_json::to_vec)
        .transpose()?
        .unwrap_or_default();
    write_message(&mut pipe, &ack)?;
    if let Some(output) = child.stdout.take() {
        let mut bytes = Vec::new();
        output.take(LIMIT + 1).read_to_end(&mut bytes)?;
        write_message(&mut pipe, &bytes)?;
    }
    drop(pipe);
    log(
        p,
        &format!("Steam 已启动本次游戏程序，PID={}。", child.id()),
    );
    let start = Instant::now();
    while !process::running(&image) {
        if start.elapsed() >= Duration::from_secs(120)
            || child
                .try_wait()?
                .is_some_and(|s| !s.success() || start.elapsed() >= Duration::from_secs(10))
        {
            log(p, "未检测到游戏客户端，结束等待。");
            return Ok(());
        }
        thread::sleep(Duration::from_millis(300));
    }
    log(p, "已检测到游戏客户端，正在跟踪游玩时长。");
    follow_client(&image);
    log(p, "游戏已退出，结束本次 Steam 计时。");
    Ok(())
}
