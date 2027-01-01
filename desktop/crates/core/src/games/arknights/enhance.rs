//! Enlarges pictures in the background. Whoever needs a picture now uses the plain one; what is
//! missing waits here. One process at a time has the graphics card.
//!
//! What the user looks at comes first, then the pages of the Mods in use, then the game's own
//! when those are wanted. While a game runs only the first is done, unless the user asks for all.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs,
    sync::{Condvar, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use super::{
    GAME, catalogue_cache,
    causes::{self, Cause, GAME_FILE_DAMAGED},
    layout::write_new,
    preview_worker,
    quality::{self, HdMode},
    reload, runtime,
    service::{self, supports_capability},
    worker::{ENGINE_UNAVAILABLE, GAME_CHANGED, INPUT_CHANGED},
};
use crate::{games::settings, prelude::*, support::js, system::cache_buckets::is_game_running};

/// The state after it changed, at most a few times a second.
pub static ENHANCE_CHANGED: Topic<EnhanceStatus> = Topic::new();
/// One event for each page that was asked for or waited, finished or failed.
pub static ENHANCED: Topic<EnhancedPage> = Topic::new();

const SAVED: &str = "enhance-queue.json";
const PAUSED: &str = "arknightsHdPaused";
const LIMIT: &str = "arknightsHdCacheGb";
const DEFAULT_LIMIT: u64 = 8;
/// Bundles that got pages before the library's build takes them in.
const REBUILD_AT: usize = 48;
/// Pages handed to the tools at once. What the user opens meanwhile goes before the next ones.
const AT_ONCE: usize = 4;
/// How long to wait before looking again whether the game has ended.
const LOOK: Duration = Duration::from_secs(15);

/// A page as the tools list it in `missingTextures`. Fields that are not named here travel along.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct EnhancePage {
    pub key: String,
    pub bundle: String,
    pub target: String,
    pub width: u32,
    pub height: u32,
    pub to_width: u32,
    pub to_height: u32,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

impl EnhancePage {
    fn pixels(&self) -> u64 {
        u64::from(self.to_width) * u64::from(self.to_height)
    }

    /// Of a Mod, not of the game itself.
    fn is_of_mod(&self) -> bool {
        self.rest.contains_key("mod")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnhancedPage {
    pub key: String,
    pub bundle: String,
    pub mode: HdMode,
    pub error: Option<String>,
}

/// Why nothing is done although pages wait.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Waiting {
    /// The user stopped it, or the tools failed as a whole. See [`EnhanceStatus::error`].
    Paused,
    GameRuns,
    /// The tools found no graphics card or driver they can use.
    NoEngine,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct EnhanceStatus {
    /// The tools can enlarge pictures.
    pub supported: bool,
    pub mode: HdMode,
    pub running: bool,
    pub waiting: Option<Waiting>,
    /// Pages of the library that are still to be done, and those finished since they were listed.
    pub left: usize,
    pub done: usize,
    pub failed: usize,
    pub pages_per_minute: Option<f64>,
    pub seconds_left: Option<u64>,
    /// Finished pages that the library's build does not have yet.
    pub ready: usize,
    /// Of these, the ones a running game can be given now.
    pub applicable: usize,
    /// How much the pages that are left will take, roughly.
    pub needed_bytes: u64,
    /// Why it stopped by itself. It goes on when the user wants it to, or at the next start.
    pub error: Option<String>,
}

/// What survives a restart.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Saved {
    mode: HdMode,
    pages: Vec<EnhancePage>,
    done: usize,
    /// Bundles with finished pages that no build has taken in.
    fresh: Vec<String>,
    /// Pages that failed are not tried again until the tools or the page change.
    failed: HashMap<String, String>,
    /// Grows whenever pages for the library were finished.
    revision: u64,
}

#[derive(Default)]
struct State {
    saved: Option<Saved>,
    urgent: VecDeque<(HdMode, EnhancePage)>,
    /// A thread works through the queue.
    serving: bool,
    /// Pages are being made, for the library unless it is said otherwise.
    running: Option<Running>,
    /// The tools were ended on purpose, for a game that starts or because the manager closes.
    yielded: bool,
    closing: bool,
    /// The user wants it to go on while the game runs. Until the game or the manager closes.
    in_game: bool,
    no_engine: bool,
    error: Option<String>,
    /// Bundles the running game was given with their finished pages.
    applied: HashSet<String>,
    /// The mode was changed. The user may still be choosing.
    chosen: Option<Instant>,
    written: Option<Instant>,
    told: Option<Instant>,
    speed: Speed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Running {
    Library,
    Urgent,
}

/// Pages per second while the library's pages are made, without what the engine needs to begin.
#[derive(Default)]
struct Speed {
    time: Duration,
    pages: usize,
}

impl Speed {
    fn per_second(&self) -> Option<f64> {
        (self.pages > 0).then(|| self.pages as f64 / self.time.as_secs_f64().max(0.001))
    }
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
static WAKE: Condvar = Condvar::new();

fn lock() -> MutexGuard<'static, Option<State>> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn file() -> PathBuf {
    service::paths().root.join(SAVED)
}

impl State {
    fn saved(&mut self) -> &mut Saved {
        self.saved.get_or_insert_with(|| {
            fs::read(file()).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
        })
    }

    /// Writes the queue down. A crash costs a few pages that are found finished again.
    fn write(&mut self, at_once: bool) {
        if !at_once && self.written.is_some_and(|time| time.elapsed() < Duration::from_secs(20)) {
            return;
        }
        self.written = Some(Instant::now());
        let text = js::stringify(self.saved());
        if let Err(error) = write_new(&file(), &text) {
            warn!("Arknights pictures: {error:#}");
        }
    }

    fn waiting(&mut self) -> Option<Waiting> {
        if self.saved().pages.is_empty() || self.running.is_some() {
            None
        } else if self.no_engine {
            Some(Waiting::NoEngine)
        } else if self.error.is_some() || is_paused() {
            Some(Waiting::Paused)
        } else {
            (!self.in_game && is_any_game_running()).then_some(Waiting::GameRuns)
        }
    }

    fn status(&mut self) -> EnhanceStatus {
        let waiting = self.waiting();
        let running = self.running == Some(Running::Library);
        let per_second = self.speed.per_second().filter(|_| running);
        let applied = if runtime::is_running() { Some(self.applied.clone()) } else { None };
        let error = self.error.clone();
        let saved = self.saved();
        let left = saved.pages.len();
        EnhanceStatus {
            supported: is_supported(),
            mode: quality::read().mode,
            running,
            waiting,
            left,
            done: saved.done,
            failed: saved.failed.len(),
            pages_per_minute: per_second.map(|speed| speed * 60.),
            seconds_left: per_second.map(|speed| (left as f64 / speed) as u64),
            ready: saved.fresh.len(),
            // One byte a pixel with the smaller copies, and what LZ4 leaves of it.
            needed_bytes: saved.pages.iter().map(EnhancePage::pixels).sum::<u64>() * 9 / 10,
            applicable: applied
                .map_or(0, |applied| saved.fresh.iter().filter(|bundle| !applied.contains(*bundle)).count()),
            error,
        }
    }
}

fn with<R>(action: impl FnOnce(&mut State) -> R) -> R {
    action(lock().get_or_insert_default())
}

/// Any game needs the graphics card, not only this one.
fn is_any_game_running() -> bool {
    #[cfg(test)]
    if super::worker::fake::tools().is_some() {
        return runtime::is_running();
    }
    runtime::is_running() || is_game_running() == Some(true)
}

pub fn is_supported() -> bool {
    supports_capability("enhance-v1") && supports_capability("texture-store-v1")
}

fn is_paused() -> bool {
    settings::game(GAME).is_some_and(|game| game.flag(PAUSED, false))
}

pub fn status() -> EnhanceStatus {
    with(State::status)
}

fn tell(at_once: bool) {
    let status = with(|state| {
        let due = at_once || state.told.is_none_or(|time| time.elapsed() > Duration::from_millis(400));
        due.then(|| {
            state.told = Some(Instant::now());
            state.status()
        })
    });
    if let Some(status) = status {
        ENHANCE_CHANGED.emit(status);
    }
}

/// Grows with the pages that were finished for the library. A build made at an earlier one can
/// take some in.
pub(super) fn revision() -> u64 {
    with(|state| state.saved().revision)
}

/// How much finished pages and spare bundles may take, for the tools.
pub(super) fn limits() -> Value {
    json!({ "textures": cache_limit() << 30, "variants": 6u64 << 30 })
}

/// In GB.
pub fn cache_limit() -> u64 {
    let chosen = settings::game(GAME).and_then(|game| game.value(LIMIT).as_u64());
    chosen.filter(|limit| (1..=1024).contains(limit)).unwrap_or(DEFAULT_LIMIT)
}

pub fn set_cache_limit(gigabytes: u64) -> Result<()> {
    settings::update_game(GAME, |game| game.set(LIMIT, gigabytes.clamp(1, 1024)))?;
    tell(true);
    Ok(())
}

fn store_folder() -> PathBuf {
    service::paths().root.join("Textures")
}

/// What the finished pages take now.
pub fn cache_bytes() -> u64 {
    let files = walkdir::WalkDir::new(store_folder()).into_iter().flatten().filter(|entry| entry.file_type().is_file());
    files.filter_map(|entry| entry.metadata().ok()).map(|metadata| metadata.len()).sum()
}

/// Removes the finished pages. Bundles that hold some keep them, so nothing changes in the game.
pub fn clear_cache() -> Result<()> {
    set_paused(true)?;
    let folder = store_folder();
    super::files::assert_no_links(&folder)?;
    match super::files::retry_locked(|| fs::remove_dir_all(&folder)) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error.into()),
        _ => {}
    }
    tell(true);
    Ok(())
}

/// Stops after the pages that are being made, or goes on. The choice stays.
pub fn set_paused(paused: bool) -> Result<()> {
    settings::update_game(GAME, |game| game.set(PAUSED, paused))?;
    with(|state| {
        state.no_engine = false;
        state.error = None;
    });
    serve();
    tell(true);
    Ok(())
}

/// Goes on although a game runs, until it is closed.
pub fn continue_in_game() -> Result<()> {
    with(|state| state.in_game = true);
    set_paused(false)
}

/// Another mode was chosen. The library's build is made for it while nobody waits, which also lists
/// the pages to enlarge.
pub(super) fn mode_changed() {
    with(|state| {
        state.chosen = Some(Instant::now());
        state.no_engine = false;
    });
    if is_supported() {
        serve();
    }
    tell(true);
}

/// The missing pages of a library build. It lists all of them, whether or not it made their bundle.
pub(super) fn receive(built: &Value) {
    if !built["missingTextures"].is_array() {
        return;
    }
    let mut pages: Vec<EnhancePage> = Deserialize::deserialize(&built["missingTextures"]).unwrap_or_default();
    // The Mods in use come before the game's own pictures.
    pages.sort_by_key(|page| !page.is_of_mod());
    with(|state| {
        let failed = state.saved().failed.clone();
        pages.retain(|page| !failed.contains_key(&page.key));
        let saved = state.saved();
        saved.mode = quality::read().mode;
        saved.pages = pages;
        saved.done = 0;
        saved.fresh.clear();
        state.applied.clear();
        state.chosen = None;
        state.write(true);
    });
    serve();
    tell(true);
}

/// Pages the user looks at. They go before everything else, also while a game runs.
pub fn first(pages: Vec<EnhancePage>, mode: HdMode) -> Result<()> {
    let available = is_supported() && mode != HdMode::Off && !with(|state| state.no_engine);
    if !available {
        return Err(coded(ENGINE_UNAVAILABLE, t!("desktop.arknights.errors.engineUnavailable")));
    }
    with(|state| {
        for page in pages.into_iter().rev() {
            state.urgent.retain(|(_, other)| other.key != page.key);
            state.urgent.push_front((mode, page));
        }
    });
    serve();
    Ok(())
}

/// Takes back what was asked for with [`first`] and did not begin.
pub fn forget(keys: &[String]) {
    with(|state| state.urgent.retain(|(_, page)| !keys.contains(&page.key)));
}

/// The game gets the card for itself.
pub(super) fn yield_to_game() {
    let running = with(|state| {
        state.in_game = false;
        // The next session has none of what the last one was given.
        state.applied.clear();
        state.yielded = state.running.is_some();
        state.yielded
    });
    if running {
        preview_worker::stop_enhancing();
    }
}

/// Goes on where the last session or the last game stopped it.
pub fn resume() {
    if is_supported() {
        serve();
    }
}

pub(super) fn stop() {
    with(|state| {
        state.urgent.clear();
        state.closing = true;
        if state.saved.is_some() {
            state.write(true);
        }
    });
}

/// What to do next.
enum Next {
    Pages(HdMode, Vec<EnhancePage>, bool),
    /// The library's build takes in what is finished.
    Rebuild,
    /// Something waits for a game to end.
    Later,
    Nothing,
}

fn next(state: &mut State) -> Next {
    if let Some((mode, _)) = state.urgent.front() {
        let mode = *mode;
        let mut pages = Vec::new();
        while pages.len() < AT_ONCE && state.urgent.front().is_some_and(|(other, _)| *other == mode) {
            pages.extend(state.urgent.pop_front().map(|(_, page)| page));
        }
        return Next::Pages(mode, pages, true);
    }
    let mode = quality::read().mode;
    let runs = is_any_game_running();
    let saved = state.saved();
    let is_current = saved.mode == mode && mode != HdMode::Off;
    let is_listed = mode == HdMode::Off || saved.mode == mode;
    let ready = saved.fresh.len();
    if ready > 0 && !runs && (ready >= REBUILD_AT || saved.pages.is_empty() || !is_current || is_paused()) {
        return Next::Rebuild;
    }
    if !is_listed && let Some(chosen) = state.chosen {
        const CHOOSING: Duration = Duration::from_secs(20);
        let has_build = service::paths().bundle_root.join("manifest.tsv").exists();
        if has_build && !is_paused() {
            return if runs || chosen.elapsed() < CHOOSING { Next::Later } else { Next::Rebuild };
        }
    }
    let saved = state.saved();
    if saved.pages.is_empty() || !is_current {
        return if ready > 0 { Next::Later } else { Next::Nothing };
    }
    let pages = saved.pages.iter().take(AT_ONCE).cloned().collect();
    match state.waiting() {
        None => Next::Pages(mode, pages, false),
        Some(Waiting::GameRuns) => Next::Later,
        Some(_) => Next::Nothing,
    }
}

fn serve() {
    let start = with(|state| {
        WAKE.notify_all();
        !std::mem::replace(&mut state.serving, true)
    });
    if start {
        task::detach("arknights-enhance", || {
            /// The next request starts another thread when this one broke off.
            struct Serving;
            impl Drop for Serving {
                fn drop(&mut self) {
                    if std::thread::panicking() {
                        with(|state| {
                            state.serving = false;
                            state.running = None;
                        });
                    }
                }
            }
            let _serving = Serving;
            work();
            tell(true);
        });
    }
}

fn work() {
    let mut job = None;
    loop {
        // Builds use every core and the disk. Both are done sooner one after the other.
        while service::is_busy() && with(|state| state.urgent.is_empty()) {
            std::thread::sleep(Duration::from_millis(500));
        }
        let mut guard = lock();
        let state = guard.get_or_insert_default();
        if state.closing {
            state.serving = false;
            return;
        }
        let next = next(state);
        if !matches!(next, Next::Pages(..))
            && let Some(job) = job.take()
        {
            drop(guard);
            end(&job);
            continue;
        }
        // The state stays locked until the decision is carried out, so that no request is missed.
        let wait = |guard| drop(WAKE.wait_timeout(guard, LOOK).unwrap_or_else(PoisonError::into_inner));
        let (mode, pages, urgent) = match next {
            Next::Pages(mode, pages, urgent) => (mode, pages, urgent),
            Next::Nothing => {
                state.serving = false;
                return;
            }
            Next::Later => {
                wait(guard);
                continue;
            }
            Next::Rebuild => {
                drop(guard);
                if !rebuild() {
                    // A switch or a start went before.
                    wait(lock());
                }
                continue;
            }
        };
        state.running = Some(if urgent { Running::Urgent } else { Running::Library });
        drop(guard);
        if !urgent {
            report(job.get_or_insert_with(begin));
        }
        let result = ask(mode, &pages, urgent);
        let (yielded, closing) = with(|state| {
            state.running = None;
            (std::mem::take(&mut state.yielded), state.closing)
        });
        match result {
            Ok(()) => {}
            Err(_) if closing => {
                with(|state| state.serving = false);
                return;
            }
            Err(_) if yielded && urgent => with(|state| {
                // The user still looks at them.
                pages.into_iter().rev().for_each(|page| state.urgent.push_front((mode, page)));
            }),
            Err(error) if yielded || is_canceled(&error) => {}
            Err(error) => {
                warn!("Arknights pictures: {error:#}");
                fail(mode, &pages, &error, urgent);
            }
        }
        tell(!urgent && with(|state| state.saved().pages.is_empty()));
    }
}

/// One entry of the task list for all pages of the library. Stopping it there pauses the work.
fn begin() -> JobHandle {
    with(|state| state.speed = Speed::default());
    jobs::start(JobSpec::new("arknights-enhance", "desktop.arknights.hd.job").on_cancel(|| {
        if let Err(error) = set_paused(true) {
            warn!("Arknights pictures: {error:#}");
        }
    }))
}

fn report(job: &JobHandle) {
    let (left, done, speed) = with(|state| {
        let speed = state.speed.per_second();
        (state.saved().pages.len() as u64, state.saved().done as u64, speed)
    });
    let phase = if speed.is_some() { "desktop.arknights.hd.progress" } else { "desktop.arknights.hd.starting" };
    let mut progress = JobProgress::phase(phase).of(done, done + left);
    if let Some(speed) = speed {
        progress = progress
            .value("speed", format!("{:.0}", speed * 60.))
            .value("left", duration((left as f64 / speed) as u64));
    }
    job.progress(progress);
}

fn end(job: &JobHandle) {
    let (is_done, error) = with(|state| (state.saved().pages.is_empty(), state.error.clone()));
    match error {
        Some(error) => job.fail(error),
        None if is_done => job.succeed(),
        None => job.canceled(),
    }
}

/// Tools that broke off as a whole would do so again and again.
fn fail(mode: HdMode, pages: &[EnhancePage], error: &Error, urgent: bool) {
    let hopeless = error_code(error) == Some(ENGINE_UNAVAILABLE);
    with(|state| {
        state.no_engine |= hopeless;
        if !urgent && !hopeless {
            state.error = Some(format!("{error:#}"));
        }
    });
    if urgent {
        for page in pages {
            let error = Some(format!("{error:#}"));
            ENHANCED.emit(EnhancedPage { key: page.key.clone(), bundle: page.bundle.clone(), mode, error });
        }
    }
}

fn ask(mode: HdMode, pages: &[EnhancePage], urgent: bool) -> Result<()> {
    let places = service::paths();
    let version = places.game.as_deref().map(catalogue_cache::key);
    let request = json!({
        "action": "enhance", "runtime": places.root, "gamePath": places.game, "gameVersion": version,
        "library": places.library, "mode": mode, "queue": pages, "limits": limits(),
    });
    let first = with(|state| state.speed.time.is_zero());
    let began = Instant::now();
    let answer = call(request)?;
    if !urgent {
        with(|state| {
            // The engine is loaded with the first pages.
            state.speed.time = if first { Duration::from_millis(1) } else { state.speed.time + began.elapsed() };
            state.speed.pages += if first { 0 } else { pages.len() };
        });
    }
    let find = |key: &str| pages.iter().find(|page| page.key == key);
    let mut answered = HashSet::new();
    for key in answer["done"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        if let Some(page) = find(key) {
            answered.insert(key);
            finish(page, mode, Outcome::Done, urgent);
        }
    }
    for row in answer["failed"].as_array().into_iter().flatten() {
        let key = row["key"].as_str().unwrap_or_default();
        let Some(page) = find(key) else { continue };
        answered.insert(key);
        causes::log(row);
        let cause = Cause::of_value(row);
        let outcome = match cause.code {
            // The next build lists the page anew.
            INPUT_CHANGED | GAME_CHANGED | GAME_FILE_DAMAGED => Outcome::Outdated(cause.sentence()),
            ENGINE_UNAVAILABLE => {
                with(|state| state.no_engine = true);
                // The library's pages wait for a card that can do it.
                if !urgent {
                    continue;
                }
                Outcome::Outdated(cause.sentence())
            }
            _ => Outcome::Failed(cause.sentence()),
        };
        finish(page, mode, outcome, urgent);
    }
    for page in pages.iter().filter(|page| !answered.contains(page.key.as_str())) {
        finish(page, mode, Outcome::Outdated(t!("arknights.errors.workerFailed")), urgent);
    }
    Ok(())
}

fn call(request: Value) -> Result<Value> {
    #[cfg(test)]
    if let Some(tools) = super::worker::fake::answering() {
        return super::worker::read_answer(tools.worker(&request)?);
    }
    preview_worker::enhance(request)
}

enum Outcome {
    Done,
    /// It is not tried again until the page is another one.
    Failed(String),
    Outdated(String),
}

fn finish(page: &EnhancePage, mode: HdMode, outcome: Outcome, urgent: bool) {
    with(|state| {
        let saved = state.saved();
        let before = saved.pages.len();
        // The same page may be wanted for a preview and for the library.
        saved.pages.retain(|other| other.key != page.key);
        let of_library = saved.pages.len() < before;
        match &outcome {
            Outcome::Failed(error) => {
                saved.failed.insert(page.key.clone(), error.clone());
            }
            Outcome::Done if of_library => {
                saved.done += 1;
                saved.revision += 1;
                if !saved.fresh.contains(&page.bundle) {
                    saved.fresh.push(page.bundle.clone());
                }
                state.applied.remove(&page.bundle);
            }
            Outcome::Done | Outcome::Outdated(_) => {}
        }
        state.write(false);
    });
    let error = match outcome {
        Outcome::Done => None,
        Outcome::Failed(error) | Outcome::Outdated(error) => Some(error),
    };
    if urgent || error.is_some() {
        ENHANCED.emit(EnhancedPage { key: page.key.clone(), bundle: page.bundle.clone(), mode, error });
    }
    tell(false);
}

fn duration(seconds: u64) -> String {
    match seconds {
        0..90 => t!("desktop.arknights.hd.seconds", count = seconds),
        90..5400 => t!("desktop.arknights.hd.minutes", count = seconds.div_ceil(60)),
        _ => t!("desktop.arknights.hd.hours", count = format!("{:.1}", seconds as f64 / 3600.)),
    }
}

/// How long the rest takes, in words.
pub fn time_left(status: &EnhanceStatus) -> Option<String> {
    status.seconds_left.map(duration)
}

/// Builds the bundles whose pages are finished, while no game reads them. False when it had to
/// give way.
fn rebuild() -> bool {
    // The answer of the build lists what is missing after it and empties the list of finished ones.
    let Err(error) = service::refresh_build() else { return true };
    // Another operation or the game came first, or the manager closes. It is tried again later.
    if is_canceled(&error) || with(|state| state.closing) || service::is_busy() || runtime::is_running() {
        return false;
    }
    warn!("Arknights pictures: {error:#}");
    with(|state| {
        // The next build takes them in.
        state.saved().fresh.clear();
        state.chosen = None;
        state.write(true);
    });
    true
}

/// Gives the running game what was finished and it does not have yet, as many bundles as it takes
/// at once. Those of Mods were finished first, and the rest can follow with the next call.
pub fn apply_now() -> Result<service::ReloadResult> {
    let bundles: Vec<String> = with(|state| {
        let applied = state.applied.clone();
        let fresh = state.saved().fresh.iter().filter(|bundle| !applied.contains(*bundle));
        fresh.take(reload::MOST).cloned().collect()
    });
    ensure!(!bundles.is_empty(), t!("desktop.arknights.hd.nothingReady"));
    let done = service::reload_bundles(bundles.clone())?;
    if done.auto_reloaded {
        with(|state| state.applied.extend(bundles));
    }
    tell(true);
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(key: &str, of_mod: bool) -> Value {
        let mut page = json!({
            "key": key, "bundle": format!("skinpack/{key}.ab"), "target": "a.png", "role": "chibi",
            "width": 1024, "height": 1024, "toWidth": 2048, "toHeight": 2048, "source": { "file": "a.png" },
        });
        if of_mod {
            page["mod"] = "one".into();
        }
        page
    }

    #[test]
    fn a_page_travels_as_the_tools_wrote_it() {
        let row = page("k", true);
        let read: EnhancePage = serde_json::from_value(row.clone()).unwrap();
        assert_eq!((read.to_width, read.is_of_mod()), (2048, true));
        assert_eq!(serde_json::to_value(&read).unwrap(), row);
    }

    #[test]
    fn what_the_user_looks_at_goes_first_and_one_mode_at_a_time() {
        let read = |key: &str| serde_json::from_value::<EnhancePage>(page(key, false)).unwrap();
        let mut state = State::default();
        state.saved = Some(Saved { mode: HdMode::Quality, pages: vec![read("library")], ..Saved::default() });
        state.urgent = [(HdMode::Fast, read("a")), (HdMode::Fast, read("c")), (HdMode::Quality, read("b"))].into();
        let Next::Pages(mode, pages, true) = next(&mut state) else { panic!("nothing urgent") };
        assert_eq!(
            (mode, pages.iter().map(|page| page.key.as_str()).collect::<Vec<_>>()),
            (HdMode::Fast, vec!["a", "c"])
        );
        assert_eq!(state.urgent.len(), 1);
    }
}
