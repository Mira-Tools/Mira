//! What the runtime inside the game says about itself, and the patches it takes. The manager asks
//! it directly over its pipe; starting the loader for a question costs more than the answer.

use std::{
    fs::File,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    time::{Duration, Instant},
};

use windows::Win32::{
    Foundation::{CloseHandle, ERROR_IO_PENDING, ERROR_MORE_DATA, ERROR_PIPE_BUSY, HANDLE, WAIT_OBJECT_0},
    Storage::FileSystem::{FILE_FLAG_OVERLAPPED, ReadFile, SECURITY_IDENTIFICATION, WriteFile},
    System::{
        IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED},
        Pipes::{GetNamedPipeServerProcessId, PIPE_READMODE_MESSAGE, SetNamedPipeHandleState},
        Threading::{CreateEventW, WaitForSingleObject},
    },
};

use super::{GAME, service};
use crate::{games::running_programs, prelude::*};

/// The code of an error when the game runs but nothing in it answers.
pub const NO_RUNTIME: &str = "NO_RUNTIME";
/// The version of the protocol that takes patches. With 1 bundles are only redirected.
pub const PATCHES: u64 = 2;

const ANSWER: Duration = Duration::from_secs(10);
/// The runtime reads and hashes every new file of a patch before it takes it.
const PATCH: Duration = Duration::from_secs(60);

/// The last patch, as far as the game has come with it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PatchState {
    pub bundles: usize,
    pub loaded: usize,
    pub swapped: usize,
    pub failed: usize,
    /// Still to swap or to bring up to date on screen.
    pub waiting: usize,
    /// What still shows an earlier version.
    pub left: usize,
    /// Milliseconds since 1970.
    pub at: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Loads {
    pub total: u64,
    pub redirected: u64,
    pub failed: u64,
    /// Bundles an update gave another name, which were opened without their Mod.
    pub outdated: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Status {
    pub protocol: u64,
    pub pid: u32,
    /// `active` once bundles are redirected. Older runtimes do not say.
    pub state: Option<String>,
    pub detail: String,
    pub manifest: PathBuf,
    /// The manifest of the last patch it took.
    pub last_patch: PathBuf,
    pub patch: PatchState,
    pub loads: Loads,
    /// The game replaced its list of resources since it started.
    pub game_updated: bool,
}

impl Status {
    pub fn has_taken(&self, patch: &Path) -> bool {
        !self.last_patch.as_os_str().is_empty() && paths::same(&self.last_patch, patch)
    }
}

/// A bundle the game loaded in this session.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LoadedBundle {
    /// The logical path, as parts name it.
    pub bundle: String,
    pub replaced: bool,
    /// The game still holds it, which is close to being on screen.
    pub alive: bool,
    /// Milliseconds since 1970.
    pub first: i64,
    pub last: i64,
    pub loads: u64,
    pub reads: u64,
    /// Asset paths, the latest first.
    pub assets: Vec<String>,
}

/// The process of the configured game. A game elsewhere that runs counts too: it holds the same
/// saved data and its loader would refuse to start another one.
pub fn is_running() -> bool {
    #[cfg(test)]
    if let Some(tools) = super::worker::fake::tools() {
        return tools.process().is_some();
    }
    running_programs::any_running(&["Arknights.exe"])
}

/// The process of the configured game.
pub fn process() -> Result<Option<u32>> {
    #[cfg(test)]
    if let Some(tools) = super::worker::fake::tools() {
        return Ok(tools.process());
    }
    Ok(running_programs::running_game(GAME)?.map(|game| game.pid))
}

fn unavailable() -> Error {
    coded(NO_RUNTIME, t!("arknights.errors.reloadUnavailable"))
}

fn ask<T: for<'a> Deserialize<'a>>(pid: u32, request: &str, timeout: Duration) -> Result<T> {
    #[cfg(test)]
    if let Some(tools) = super::worker::fake::tools() {
        return Ok(T::deserialize(tools.runtime(request)?)?);
    }
    let answer = exchange(pid, request, timeout).map_err(|error| {
        debug!("Arknights runtime: {error:#}");
        unavailable()
    })?;
    let answer: Value = serde_json::from_slice(&answer)?;
    if answer["success"] == true {
        return Ok(T::deserialize(answer)?);
    }
    let message = answer["error"].as_str().filter(|text| !text.is_empty()).map(str::to_owned);
    bail!(message.unwrap_or_else(|| t!("arknights.errors.reloadUnavailable")))
}

pub fn status(pid: u32) -> Result<Status> {
    ask(pid, "", ANSWER)
}

/// Hands over a patch. The answer comes before the game has shown anything of it.
pub fn reload(pid: u32, manifest: &Path) -> Result<Status> {
    ask(pid, &manifest.to_string_lossy(), PATCH)
}

/// Drops every patch: all bundles are again those the game was started with.
pub fn restore(pid: u32) -> Result<Status> {
    ask(pid, "?launch", ANSWER)
}

pub fn loaded(pid: u32) -> Result<Vec<LoadedBundle>> {
    #[derive(Deserialize)]
    struct Answer {
        bundles: Vec<LoadedBundle>,
    }
    Ok(ask::<Answer>(pid, "?loaded assets", ANSWER)?.bundles)
}

/// The state the runtime wrote down itself, also of a game that has ended.
pub fn written() -> Option<Status> {
    let bytes = std::fs::read(service::paths().root.join("runtime-status.json")).ok()?;
    serde_json::from_slice(&bytes).ok()
}

struct Event(HANDLE);

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: the handle came from CreateEventW and is closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

struct Pipe {
    file: File,
    event: Event,
}

impl Pipe {
    fn open(pid: u32) -> Result<Self> {
        let name = format!(r"\\.\pipe\QAQR-Arknights-Reload-{pid}");
        let deadline = Instant::now() + Duration::from_secs(5);
        let file = loop {
            let opened = File::options()
                .read(true)
                .write(true)
                .share_mode(0)
                .custom_flags(FILE_FLAG_OVERLAPPED.0)
                .security_qos_flags(SECURITY_IDENTIFICATION.0)
                .open(&name);
            match opened {
                Ok(file) => break file,
                // One client at a time: another question is being answered.
                Err(error) if error.raw_os_error() == Some(ERROR_PIPE_BUSY.0 as i32) && Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(error) => return Err(error.into()),
            }
        };
        let pipe = HANDLE(file.as_raw_handle());
        let mut server = 0;
        // SAFETY: the pipe is open and the values outlive the calls.
        let event = unsafe {
            GetNamedPipeServerProcessId(pipe, &mut server)?;
            ensure!(server == pid, "another process answers for the game");
            SetNamedPipeHandleState(pipe, Some(&PIPE_READMODE_MESSAGE), None, None)?;
            CreateEventW(None, true, false, None)?
        };
        Ok(Self { file, event: Event(event) })
    }

    /// Runs one transfer. True beside the length when the message goes on.
    fn transfer(
        &self,
        timeout: Duration,
        start: impl FnOnce(HANDLE, *mut OVERLAPPED) -> windows::core::Result<()>,
    ) -> Result<(usize, bool)> {
        let pipe = HANDLE(self.file.as_raw_handle());
        let mut overlapped = OVERLAPPED { hEvent: self.event.0, ..Default::default() };
        let more = |error: &windows::core::Error| error.code() == ERROR_MORE_DATA.to_hresult();
        match start(pipe, &mut overlapped) {
            Err(error) if error.code() != ERROR_IO_PENDING.to_hresult() && !more(&error) => return Err(error.into()),
            _ => {}
        }
        let mut length = 0;
        // SAFETY: `overlapped` and the caller's buffer live until the transfer ended, which the last
        // call waits for also after a cancellation.
        let ended = unsafe {
            let in_time = WaitForSingleObject(self.event.0, timeout.as_millis() as u32) == WAIT_OBJECT_0;
            if !in_time {
                let _ = CancelIoEx(pipe, Some(&overlapped));
            }
            let ended = GetOverlappedResult(pipe, &overlapped, &mut length, true);
            ensure!(in_time, "the game does not answer");
            ended
        };
        match ended {
            Ok(()) => Ok((length as usize, false)),
            Err(error) if more(&error) => Ok((length as usize, true)),
            Err(error) => Err(error.into()),
        }
    }
}

fn exchange(pid: u32, request: &str, timeout: Duration) -> Result<Vec<u8>> {
    let pipe = Pipe::open(pid)?;
    let message: Vec<u8> = request.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    // SAFETY: the buffers outlive their transfers.
    pipe.transfer(ANSWER, |handle, overlapped| unsafe { WriteFile(handle, Some(&message), None, Some(overlapped)) })?;
    let mut answer = Vec::new();
    let mut buffer = vec![0; 1 << 16];
    loop {
        let (length, more) = pipe.transfer(timeout, |handle, overlapped| unsafe {
            ReadFile(handle, Some(&mut buffer), None, Some(overlapped))
        })?;
        answer.extend(&buffer[..length]);
        if !more {
            break;
        }
    }
    // The runtime closes its end once it knows that the answer arrived.
    let _ =
        pipe.transfer(ANSWER, |handle, overlapped| unsafe { WriteFile(handle, Some(&[1]), None, Some(overlapped)) });
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::{
        Win32::{
            Storage::FileSystem::PIPE_ACCESS_DUPLEX,
            System::Pipes::{ConnectNamedPipe, CreateNamedPipeW, PIPE_TYPE_MESSAGE},
        },
        core::HSTRING,
    };

    /// The game's side of the pipe, in this process.
    #[test]
    fn an_answer_longer_than_one_read_arrives_whole() {
        let name = HSTRING::from(format!(r"\\.\pipe\QAQR-Arknights-Reload-{}", std::process::id()));
        // SAFETY: the handle is used by the server thread alone, which closes it.
        let server = unsafe {
            CreateNamedPipeW(
                &name,
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_MESSAGE | PIPE_READMODE_MESSAGE,
                1,
                1 << 16,
                1 << 16,
                0,
                None,
            )
        };
        assert!(!server.is_invalid());
        let server = server.0 as usize;
        let game = std::thread::spawn(move || {
            let pipe = HANDLE(server as *mut _);
            let mut request = [0u8; 256];
            let mut length = 0;
            // SAFETY: the buffers outlive the calls, which are synchronous on this handle.
            unsafe {
                let _ = ConnectNamedPipe(pipe, None);
                ReadFile(pipe, Some(&mut request), Some(&mut length), None).unwrap();
                let assets: Vec<_> = (0..9000).map(|number| format!("dyn/asset-{number}.prefab")).collect();
                let bundles = json!([{ "bundle": "chararts/char_x.ab", "replaced": true, "alive": true, "last": 5, "assets": assets }]);
                let answer = json!({ "success": true, "pid": 1, "bundles": bundles }).to_string();
                WriteFile(pipe, Some(answer.as_bytes()), None, None).unwrap();
                let mut received = [0u8; 1];
                ReadFile(pipe, Some(&mut received), None, None).unwrap();
                CloseHandle(pipe).unwrap();
            }
            String::from_utf16_lossy(
                &request[..length as usize]
                    .chunks(2)
                    .map(|two| u16::from_le_bytes([two[0], two[1]]))
                    .collect::<Vec<_>>(),
            )
        });
        let answer = exchange(std::process::id(), "?loaded assets", ANSWER).unwrap();
        let answer: Value = serde_json::from_slice(&answer).unwrap();
        let found = Vec::<LoadedBundle>::deserialize(&answer["bundles"]).unwrap();
        assert_eq!(
            (found[0].bundle.as_str(), found[0].assets.len(), found[0].alive),
            ("chararts/char_x.ab", 9000, true)
        );
        assert_eq!(game.join().unwrap(), "?loaded assets\0");
    }
}
