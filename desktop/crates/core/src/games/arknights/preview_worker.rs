//! The long-running `ArknightsTools --serve` that answer previews and make patches for the running
//! game, so that a click does not pay for starting them. Builds of the library run on their own.

use std::{
    collections::VecDeque,
    io::{BufRead as _, BufReader, Write as _},
    os::windows::process::CommandExt as _,
    process::{Child, ChildStdin, Command, Stdio},
    sync::{Condvar, Mutex, MutexGuard, PoisonError, mpsc},
    time::Duration,
};

use windows::Win32::System::Threading::CREATE_NO_WINDOW;

use super::{service, worker::read_answer};
use crate::{prelude::*, system::launch::Tie};

/// Requests run one at a time: what the user asked for first, then what a page prepares ahead,
/// then card pictures.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Priority {
    #[default]
    User,
    Prefetch,
    Background,
}

/// Tools nobody asks anything are stopped after this long.
const IDLE: Duration = Duration::from_secs(90);
/// Those that make patches know the library and the game by then, which is worth more.
const BUILDS_IDLE: Duration = Duration::from_secs(10 * 60);
const TIMEOUT: Duration = Duration::from_secs(180);
const WORK_TIMEOUT: Duration = Duration::from_secs(600);

struct Request {
    payload: Value,
    priority: Priority,
    timeout: Duration,
    answer: mpsc::Sender<Result<Value>>,
}

#[derive(Default)]
struct State {
    queue: VecDeque<Request>,
    /// A thread takes requests from the queue.
    serving: bool,
    /// Includes the gap between dequeuing a request and starting its process.
    active: bool,
    child: Option<Running>,
}

/// The tools, and what ends them and their own processes with the manager.
struct Running(Child, Option<Tie>);

impl Running {
    fn is_alive(&mut self) -> bool {
        matches!(self.0.try_wait(), Ok(None))
    }
}

struct Worker {
    state: Mutex<State>,
    wake: Condvar,
    idle: Duration,
}

/// The pipes of running tools. Lines are read on a thread of their own so that waiting for one
/// can end.
struct Pipes {
    input: ChildStdin,
    lines: mpsc::Receiver<String>,
}

impl Worker {
    const fn new(idle: Duration) -> Self {
        let state = State { queue: VecDeque::new(), serving: false, active: false, child: None };
        Self { state: Mutex::new(state), wake: Condvar::new(), idle }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn enqueue(
        &'static self,
        payload: Value,
        priority: Priority,
        timeout: Duration,
    ) -> Option<mpsc::Receiver<Result<Value>>> {
        let mut state = self.state();
        // Warming is a hint. The first request will start the same worker if a card
        // or a selection is already waiting, and the tools retain their catalogue.
        if payload["action"] == "preview-warm"
            && (state.active || !state.queue.is_empty() || state.child.as_mut().is_some_and(Running::is_alive))
        {
            return None;
        }
        let (answer, answered) = mpsc::channel();
        let place = state.queue.iter().position(|other| other.priority > priority).unwrap_or(state.queue.len());
        state.queue.insert(place, Request { payload, priority, timeout, answer });
        if !state.serving {
            state.serving = true;
            task::detach("arknights-previews", || self.serve());
        }
        drop(state);
        self.wake.notify_one();
        Some(answered)
    }

    fn serve(&self) {
        let mut pipes = None;
        let mut sequence = 0u64;
        loop {
            let state = self.state();
            let (mut state, _) = self
                .wake
                .wait_timeout_while(state, self.idle, |state| state.queue.is_empty() && state.child.is_some())
                .unwrap_or_else(PoisonError::into_inner);
            let Some(request) = state.queue.pop_front() else {
                state.serving = false;
                end(&mut state.child);
                return;
            };
            state.active = true;
            drop(state);
            sequence += 1;
            let answer = self.answer(&mut pipes, sequence, request.payload, request.timeout);
            self.state().active = false;
            // Whoever asked may be gone.
            let _ = request.answer.send(answer);
        }
    }

    /// Sends one request. Tools that fail or hang are stopped, and the next request starts others.
    fn answer(&self, pipes: &mut Option<Pipes>, id: u64, payload: Value, timeout: Duration) -> Result<Value> {
        let running = self.state().child.as_mut().is_some_and(Running::is_alive);
        let open = match pipes.take().filter(|_| running) {
            Some(open) => open,
            None => self.start()?,
        };
        let open = pipes.insert(open);
        let line = format!("{}\n", json!({ "id": id, "request": payload }));
        if open.input.write_all(line.as_bytes()).and_then(|()| open.input.flush()).is_err() {
            *pipes = None;
            return Err(self.ended());
        }
        let deadline = std::time::Instant::now() + timeout;
        loop {
            match open.lines.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now())) {
                Ok(line) if line.trim().is_empty() => {}
                Ok(line) => {
                    let mut message: Value = serde_json::from_str(&line)?;
                    if message["id"] == id {
                        return read_answer(message["result"].take());
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    *pipes = None;
                    end(&mut self.state().child);
                    bail!(t!("arknights.errors.timeout"));
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    *pipes = None;
                    return Err(self.ended());
                }
            }
        }
    }

    fn start(&self) -> Result<Pipes> {
        let mut command = command()?;
        let mut child = command
            .creation_flags(CREATE_NO_WINDOW.0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| command.get_program().to_string_lossy().into_owned())?;
        // Before the first request: with it they start processes of their own.
        let tie = Tie::new(&child);
        let mut state = self.state();
        // stop() may have arrived during process creation. Never leave that process running.
        if !state.active {
            end(&mut Some(Running(child, tie)));
            return Err(crate::error::canceled());
        }
        let (input, output) =
            child.stdin.take().zip(child.stdout.take()).context(t!("arknights.errors.workerFailed"))?;
        if let Some(errors) = child.stderr.take() {
            // Reading them keeps the tools from waiting. They only matter when the tools broke off.
            task::detach("arknights-preview-errors", move || {
                for line in BufReader::new(errors).lines().map_while(std::result::Result::ok) {
                    if !line.starts_with("QAQR-PROGRESS") {
                        debug!("Arknights tools: {line}");
                    }
                }
            });
        }
        let (sender, lines) = mpsc::channel();
        task::detach("arknights-preview-answers", move || {
            for line in BufReader::new(output).lines() {
                let Ok(line) = line else { return };
                if sender.send(line).is_err() {
                    return;
                }
            }
        });
        end(&mut state.child);
        state.child = Some(Running(child, tie));
        Ok(Pipes { input, lines })
    }

    /// The error of a request whose tools are gone.
    fn ended(&self) -> Error {
        let code = self.state().child.take().and_then(|Running(mut child, _tie)| {
            let _ = child.kill();
            child.wait().ok()?.code()
        });
        let code = code.map_or_else(|| "?".to_owned(), |code| code.to_string());
        crate::error::anyhow!(t!("arknights.errors.workerExited", code = code))
    }

    fn stop(&self) {
        let mut state = self.state();
        state.queue.clear();
        state.active = false;
        end(&mut state.child);
        self.wake.notify_one();
    }
}

fn command() -> Result<Command> {
    #[cfg(test)]
    if let Some(command) = super::worker::fake::tools().and_then(|tools| tools.serve()) {
        return Ok(command);
    }
    let program = service::worker_path()?;
    let mut command = Command::new(&program);
    command.arg("--serve").current_dir(program.parent().unwrap_or(Path::new("")));
    Ok(command)
}

fn end(child: &mut Option<Running>) {
    if let Some(Running(mut child, _tie)) = child.take() {
        let _ = child.kill();
        let _ = child.wait();
    }
}

static MODS: Worker = Worker::new(IDLE);
/// An operator's original bundles can take seconds to list. Their tools keep the listing for
/// unpacking and do not hold up the Mods beside them.
static ORIGINALS: Worker = Worker::new(IDLE);
/// Imports, comparisons and exports take their time and hold up no picture.
static WORK: Worker = Worker::new(IDLE);
/// Patches for the running game never wait for a preview.
static BUILDS: Worker = Worker::new(BUILDS_IDLE);
/// Has the graphics card while it runs, and keeps its engine loaded between pages.
static ENHANCER: Worker = Worker::new(IDLE);

fn originals(payload: &Value) -> bool {
    payload["action"] == "operator-parts" || !payload["gameCharacters"].is_null()
}

fn is_work(payload: &Value) -> bool {
    // Without an action it is the analysis or the repaired copy of a package.
    let action = payload["action"].as_str().unwrap_or("convert");
    matches!(action, "convert" | "review-import" | "compare-parts" | "group-previews" | "export" | "check-skeletons")
}

fn warm_originals(payload: &Value) -> Option<Value> {
    if payload["action"] != "preview-warm" {
        return None;
    }
    let game = Path::new(payload["gamePath"].as_str()?);
    if !game.file_name()?.eq_ignore_ascii_case("Arknights.exe") || !game.is_file() {
        return None;
    }
    let mut warm = payload.clone();
    warm["originals"] = true.into();
    Some(warm)
}

/// Sends a request and waits for its answer.
pub fn request(payload: Value, priority: Priority) -> Result<Value> {
    // Start both processes before waiting for either. A queue with real work skips its own hint.
    let warming = warm_originals(&payload).and_then(|warm| ORIGINALS.enqueue(warm, priority, TIMEOUT));
    let work = is_work(&payload);
    let worker = match originals(&payload) {
        _ if work => &WORK,
        true => &ORIGINALS,
        false => &MODS,
    };
    let pending = worker.enqueue(payload, priority, if work { WORK_TIMEOUT } else { TIMEOUT });
    if let Some(answer) = warming {
        let _ = answer.recv();
    }
    match pending {
        Some(answer) => answer.recv().unwrap_or_else(|_| Err(crate::error::canceled())),
        None => Ok(json!({ "success": true })),
    }
}

/// Whether the tools for Mods run and wait for a request.
pub fn is_running() -> bool {
    let mut state = MODS.state();
    !state.active && state.queue.is_empty() && state.child.as_mut().is_some_and(Running::is_alive)
}

/// Makes a patch or prepares one. `timeout` counts from when the tools begin with it.
pub(super) fn build(request: Value, priority: Priority, timeout: Duration) -> Result<Value> {
    match BUILDS.enqueue(request, priority, timeout) {
        Some(answer) => answer.recv().unwrap_or_else(|_| Err(crate::error::canceled())),
        None => Err(crate::error::canceled()),
    }
}

/// Enlarges a few pages. A slow card may take any time for them; the user can stop it.
pub(super) fn enhance(request: Value) -> Result<Value> {
    const WEEK: Duration = Duration::from_secs(7 * 24 * 60 * 60);
    match ENHANCER.enqueue(request, Priority::User, WEEK) {
        Some(answer) => answer.recv().unwrap_or_else(|_| Err(crate::error::canceled())),
        None => Err(crate::error::canceled()),
    }
}

/// Gives the graphics card back at once. Finished pages stay.
pub(super) fn stop_enhancing() {
    ENHANCER.stop();
}

/// Stops the tools when the manager closes.
pub fn stop() {
    MODS.stop();
    ORIGINALS.stop();
    WORK.stop();
    BUILDS.stop();
    ENHANCER.stop();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_configured_game_warms_the_worker_shared_by_the_catalogue_and_originals() {
        let folder = tempfile::tempdir().unwrap();
        let game = folder.path().join("Arknights.exe");
        let warm = json!({ "action": "preview-warm", "gamePath": game, "gameVersion": "a" });
        assert!(warm_originals(&warm).is_none());
        std::fs::write(&game, "").unwrap();
        let other = warm_originals(&warm).unwrap();
        assert!(warm["originals"].is_null());
        assert_eq!(other["originals"], true);
        assert_eq!(other["gameVersion"], "a");
        assert!(originals(&json!({ "action": "operator-parts" })));
        assert!(originals(&json!({ "action": "preview-index", "gameCharacters": ["char_002_amiya"] })));
        assert!(!originals(&json!({ "action": "preview-index", "source": "Mod" })));
    }

    #[test]
    fn a_busy_queue_does_not_accept_warmups() {
        static TEST: Worker = Worker::new(IDLE);
        // Hold the queue here rather than running a real worker.
        TEST.state().serving = true;
        let warm = || TEST.enqueue(json!({ "action": "preview-warm" }), Priority::Prefetch, TIMEOUT);
        assert!(warm().is_some());
        assert!(warm().is_none());
        assert!(TEST.enqueue(json!({ "action": "preview-index" }), Priority::User, TIMEOUT).is_some());
        let mut state = TEST.state();
        assert_eq!(state.queue.pop_front().unwrap().priority, Priority::User);
        state.queue.clear();
        state.active = true;
        drop(state);
        assert!(warm().is_none());
        TEST.stop();
        assert!(warm().is_some());
    }
}
