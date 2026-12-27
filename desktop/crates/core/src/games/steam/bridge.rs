//! The Steam bridge: asks the external program for the state of a game and lets it install or remove itself.

mod batch;

use std::{
    fs, io,
    os::windows::process::CommandExt as _,
    process::{Command, Stdio},
    sync::{Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant},
};

use windows::Win32::System::Threading::CREATE_NO_WINDOW;

use crate::{
    dialogs::{self, Message, MessageKind},
    games::{
        controllers,
        definitions::{self, ENDFIELD, SILVER_PALACE},
        detection, official_launcher, settings, silver_palace,
    },
    json_store,
    prelude::*,
    support::task::{Solo, Timer},
    system::launch,
};

/// The ID becomes a scheduled-task suffix and one argument in the Steam launch options.
pub fn supports(game_id: &str) -> bool {
    game_id != "mira-spacewar"
        && (1..=80).contains(&game_id.len())
        && game_id.as_bytes()[0].is_ascii_alphanumeric()
        && game_id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
}

fn configured_games() -> Vec<String> {
    config::read(|c| c.games().iter().map(GameConfig::id).filter(|id| supports(id)).collect())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LaunchMethod {
    Official,
    #[default]
    Qaqr,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChannelId {
    #[default]
    Official,
    Bilibili,
}

/// What the user chose. A missing field leaves the choice to the program.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SteamBridgeOptions {
    pub app_id: Option<u32>,
    pub client: Option<String>,
    pub launch_method: Option<LaunchMethod>,
    pub channel_id: Option<ChannelId>,
    pub launcher: Option<String>,
    pub qaqr_steam_managed: Option<bool>,
    pub auto_sync: Option<bool>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SteamCandidate {
    pub app_id: u32,
    pub name: String,
    pub executable: String,
}

/// One game as the program reports it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SteamGameStatus {
    pub game_id: String,
    pub app_id: Option<u32>,
    pub generic: bool,
    pub steam_name: Option<String>,
    pub steam_executable: Option<String>,
    pub candidates: Vec<SteamCandidate>,
    pub choice_required: bool,
    pub store_unavailable: bool,
    pub game_path: Option<String>,
    /// Empty when Steam was not found.
    pub steam_root: Option<String>,
    pub installed: bool,
    /// `enabled` once everything is in place.
    pub phase: Option<String>,
    pub account_known: bool,
    pub owned: bool,
    pub account_error: Option<String>,
    pub client_ready: bool,
    pub client_status: Option<String>,
    pub metadata_ready: bool,
    pub metadata_error: Option<String>,
    pub options: SteamBridgeOptions,
    pub error: Option<String>,
}

impl SteamGameStatus {
    pub fn steam_installed(&self) -> bool {
        self.steam_root.as_deref().is_some_and(|root| !root.trim().is_empty())
    }

    pub fn ready(&self) -> bool {
        self.app_id.is_some_and(|id| id > 0)
            && !self.choice_required
            && self.steam_installed()
            && self.account_known
            && self.owned
            && self.client_ready
            && self.metadata_ready
            && self.error.is_none()
            && (!self.installed || self.phase.as_deref() == Some("enabled"))
    }
}

/// The last automatic synchronisation that had something to say.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SteamAutomation {
    pub success: bool,
    pub changed: bool,
    pub deferred: bool,
    pub message: Option<String>,
    pub warnings: Vec<String>,
    pub error: Option<String>,
    /// Milliseconds since 1970.
    pub checked_at: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteamBridgeStatus {
    pub game: SteamGameStatus,
    pub automation: Option<SteamAutomation>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SteamBridgeChange {
    pub message: Option<String>,
    pub warnings: Vec<String>,
}

/// Steam Input always runs in a Steam session. Otherwise the game can opt into
/// shared timing, or keep its existing independent binding.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SteamTiming {
    pub app_id: u32,
    pub running: bool,
    pub installed: bool,
    pub configured: bool,
    pub saved: bool,
    pub ready: bool,
    pub input_ready: bool,
    pub issue: Option<String>,
    pub record_time: bool,
    pub steam_input: bool,
}

impl SteamTiming {
    pub fn spacewar(&self) -> bool {
        self.app_id == 480
    }
}

fn failure(key: &str) -> Error {
    Error::msg(t!(format!("backend.steamBridge.{key}")))
}

fn check_game(game_id: &str) -> Result<()> {
    ensure!(supports(game_id), failure("unsupportedGame"));
    Ok(())
}

fn game_name(id: &str) -> String {
    definitions::builtin_game(id)
        .map(|g| g.short_name.to_owned())
        .or_else(|| settings::game(id).map(|g| g.text("name")))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| id.to_owned())
}

fn check_launcher(launcher: &str) -> Result<()> {
    let program = Path::new(launcher);
    let named = program.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("exe"));
    let plain = launcher.len() <= 4096 && !launcher.contains(['\0', '\r', '\n']);
    ensure!(launcher.is_empty() || plain && named && program.is_absolute(), failure("launcherPathRequired"));
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
enum Action {
    Status,
    Apply,
    Restore,
    AutoSync,
    Notify,
    Timing,
    SetupSpacewar,
    RestoreSpacewar,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "PascalCase")]
struct GameRequest<'a> {
    game_id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    record_time: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    app_id: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    client: Option<PathBuf>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    names: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    executables: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    game: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    suggested_launcher: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    qaqr_path: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    qaqr_user_data: Option<&'a Path>,
    launch_method: Option<LaunchMethod>,
    channel_id: Option<ChannelId>,
    launcher: Option<&'a str>,
    qaqr_steam_managed: Option<bool>,
    auto_sync: Option<bool>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "PascalCase")]
struct Request<'a> {
    action: Action,
    games: Vec<GameRequest<'a>>,
}

/// What the program answers, for every action.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Answer {
    success: bool,
    error: Option<String>,
    progress: Option<String>,
    message: Option<String>,
    warnings: Option<Vec<String>>,
    changed: bool,
    deferred: bool,
    games: Vec<SteamGameStatus>,
    timing: Option<SteamTiming>,
}

impl Answer {
    /// The answer of an action that has to succeed.
    fn accepted(self) -> Result<Self> {
        ensure!(self.success, self.error.unwrap_or_else(|| t!("backend.steamBridge.operationIncomplete")));
        Ok(self)
    }
}

fn request<'a>(game_id: &'a str, options: &'a SteamBridgeOptions) -> Result<GameRequest<'a>> {
    let launcher = options.launcher.as_deref().unwrap_or_default();
    check_launcher(launcher)?;
    let config = settings::settings_game(Some(game_id))?;
    let game = settings::game_paths(game_id).game.or_else(|| {
        let mut found = detection::game_path_candidates(game_id)?.into_iter().filter(|p| p.is_file());
        let first = found.next()?;
        found.all(|p| paths::same(&p, &first)).then_some(first)
    });
    let suggested_launcher = official_launcher::official_launcher(&config, game.as_deref());
    let mut names = vec![config.text("name"), config.text("shortName")];
    let mut executables = Vec::new();
    if let Some(def) = definitions::builtin_game(game_id) {
        names.extend([def.name.to_owned(), def.short_name.to_owned(), def.id.replace('-', " ")]);
        executables.extend(def.executable_hint.split('/').map(|e| e.trim().to_owned()));
    }
    names.retain(|n| !n.trim().is_empty());
    names.sort();
    names.dedup();
    let mut client = options.client.as_ref().map(PathBuf::from);
    if let Some(s) = &options.client {
        check_launcher(s)?;
    }
    client = client.or_else(|| client_image(game_id, game.as_deref()));
    Ok(GameRequest {
        game_id,
        app_id: options.app_id,
        names,
        record_time: None,
        executables,
        client,
        game,
        suggested_launcher,
        // The name shortcuts know, not a random copy this process may run as.
        qaqr_path: Some(crate::runtime::manager_path(paths::install_dir())),
        qaqr_user_data: Some(paths::profile_dir()),
        launch_method: options.launch_method,
        channel_id: if game_id == ENDFIELD { options.channel_id } else { Some(ChannelId::Official) },
        launcher: Some(launcher).filter(|launcher| !launcher.is_empty()),
        qaqr_steam_managed: options.qaqr_steam_managed,
        auto_sync: options.auto_sync,
    })
}

fn client_image(id: &str, game: Option<&Path>) -> Option<PathBuf> {
    if id != SILVER_PALACE {
        return None;
    }
    let path = silver_palace::paths::describe(game?)?;
    let image = path.root.join(r"SilverPalace\Binaries\Win64").join(silver_palace::paths::PROCESS);
    image.is_file().then_some(image)
}

const RECORD_TIME: &str = "steamRecordTime";

fn record_time(id: &str) -> Option<bool> {
    settings::game(id)?.value(RECORD_TIME).as_bool()
}

fn timing_request(action: Action, id: &str) -> Result<SteamTiming> {
    check_game(id)?;
    let game = settings::settings_game(Some(id))?;
    let request = GameRequest {
        game_id: id,
        game: settings::game_paths(id).game,
        qaqr_user_data: Some(paths::profile_dir()),
        ..Default::default()
    };
    let mut timing = run(&program(), &Request { action, games: vec![request] })?
        .accepted()?.timing.ok_or_else(|| failure("resultMissing"))?;
    timing.record_time = game.flag(RECORD_TIME, !timing.spacewar());
    timing.steam_input = controllers::routing(id) == controllers::Routing::Steam;
    Ok(timing)
}

pub(crate) fn timing(id: &str) -> Result<SteamTiming> {
    timing_request(Action::Timing, id)
}

pub(crate) fn set_timing(id: &str, enabled: bool) -> Result<()> {
    check_game(id)?;
    settings::update_game(id, |game| game.set(RECORD_TIME, enabled))?;
    Ok(())
}

// Game launches are serialized by games::launch. Report the actual handoff when
// available, even if Steam looks ready again by the time the game has started.
static INPUT_HANDOFF: Mutex<Option<bool>> = Mutex::new(None);

pub(crate) fn launch_client(
    game: &GameConfig,
    start: impl FnOnce() -> Result<Option<String>>,
) -> Result<(Option<String>, Option<String>)> {
    let handoff = || INPUT_HANDOFF.lock().unwrap_or_else(PoisonError::into_inner);
    *handoff() = None;
    let notice = start()?;
    let result = handoff().take();
    let id = game.id();
    let input = controllers::routing(&id) == controllers::Routing::Steam;
    let steam = if input {
        // The Wuthering Waves DX12 helper can handle the launch in its own process.
        let started = result.unwrap_or_else(|| timing(&id).is_ok_and(|s| s.input_ready));
        (!started).then(|| t!("desktop.controllers.noHandoff"))
    } else if game.flag(RECORD_TIME, false) && !timing(&id).is_ok_and(|s| s.ready) {
        Some(t!("desktop.steamTimer.notRecording"))
    } else {
        None
    };
    Ok((notice, steam))
}

pub(crate) fn spacewar(id: &str, setup: bool) -> Result<Option<SteamTiming>> {
    check_game(id)?;
    let label = if setup { "setup" } else { "restore" };
    let answer = dialogs::show(Message {
        kind: MessageKind::Question,
        title: t!("desktop.steamTimer.shared"),
        message: t!(format!("desktop.steamTimer.{label}Question")),
        detail: t!(format!("desktop.steamTimer.{label}Detail")),
        buttons: vec![t!("common.actions.cancel"), t!(format!("desktop.steamTimer.{label}"))],
        default_id: 0,
        cancel_id: 0,
    });
    if answer != 1 {
        return Ok(None);
    }
    let _changing = CHANGING.begin().ok_or_else(|| failure("operationInProgress"))?;
    let action = if setup { Action::SetupSpacewar } else { Action::RestoreSpacewar };
    timing_request(action, id).map(Some)
}

fn program() -> PathBuf {
    match paths::repository() {
        Some(_) => paths::install_dir().join("steam-bridge.exe"),
        None => paths::helper_program(r"steam-bridge\steam-bridge.exe"),
    }
}

/// Hands the program a request in a file and reads its answer from another one.
fn run(program: &Path, request: &Request) -> Result<Answer> {
    const LIMIT: u64 = 1024 * 1024;
    ensure!(program.exists(), failure("componentMissing"));
    let folder = paths::profile_dir().join("steam-bridge-requests").join(format!("request-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&folder)?;
    let (input, output) = (folder.join("request.json"), folder.join("result.json"));
    let result = (|| {
        json_store::write(&input, request)?;
        let mut child = Command::new(program)
            .arg("--api")
            .args([&input, &output])
            .env("QAQR_USER_DATA", paths::profile_dir())
            .creation_flags(CREATE_NO_WINDOW.0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        // An installation is never ended while it commits or puts its backup back.
        let deadline = (request.action == Action::Status).then(|| Instant::now() + Duration::from_secs(45));
        let ended = loop {
            if let Some(status) = child.try_wait()? {
                break status.success();
            }
            if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
            thread::sleep(Duration::from_millis(50));
        };
        ensure!(fs::metadata(&output).is_ok_and(|data| data.len() <= LIMIT), failure("resultMissing"));
        let answer: Answer = json_store::read(&output)?;
        if !answer.success && answer.error.is_none() {
            // It ended between two steps; the last one it reported is all there is to say.
            bail!(answer.progress.unwrap_or_else(|| t!("backend.steamBridge.operationIncomplete")));
        }
        ensure!(ended || !answer.success, failure("processFailed"));
        Ok(answer)
    })();
    let _ = fs::remove_dir_all(&folder);
    result
}

/// The program changes something. Everything else is refused then.
static CHANGING: Solo = Solo::new();
static AUTOMATION: Mutex<Option<SteamAutomation>> = Mutex::new(None);

fn automation() -> MutexGuard<'static, Option<SteamAutomation>> {
    AUTOMATION.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The state of a game. `options` are choices not applied yet.
pub fn status(game_id: &str, options: &SteamBridgeOptions) -> Result<SteamBridgeStatus> {
    check_game(game_id)?;
    ensure!(!CHANGING.is_busy(), failure("checkInProgress"));
    let request = Request { action: Action::Status, games: vec![request(game_id, options)?] };
    let answer = run(&program(), &request)?.accepted()?;
    let mut game = answer.games.into_iter().next().ok_or_else(|| failure("resultMissing"))?;
    if game.generic && !game.installed && game.error.is_none() {
        super::store::suggest(&mut game, options != &SteamBridgeOptions::default());
    }
    Ok(SteamBridgeStatus { game, automation: automation().clone() })
}

fn change(action: Action, mut games: Vec<GameRequest>, all: bool) -> Result<Option<SteamBridgeChange>> {
    let _changing = CHANGING.begin().ok_or_else(|| failure("operationInProgress"))?;
    let mut entries = Vec::new();
    let mut detected = Vec::new();
    if action == Action::Apply {
        let check = Request { action: Action::Status, games };
        let statuses = run(&program(), &check)?.accepted()?.games;
        games = check.games;
        if all {
            return batch::apply(games, &statuses);
        }
        if let Some(status) = statuses.first()
            && !status.ready()
        {
            bail!(
                status
                    .error
                    .clone()
                    .or_else(|| status.account_error.clone())
                    .or_else(|| status.metadata_error.clone())
                    .or_else(|| status.client_status.clone().filter(|s| !s.is_empty()))
                    .unwrap_or_else(|| t!("backend.steamBridge.noneReady"))
            );
        }
        games.retain_mut(|game| {
            let Some(state) = statuses.iter().find(|s| s.game_id == game.game_id && s.ready()) else { return false };
            game.app_id = state.app_id;
            game.game = state.game_path.as_ref().map(PathBuf::from);
            entries.push(format!(
                "{} → {} ({})",
                game_name(game.game_id),
                state.steam_name.as_deref().unwrap_or(game.game_id),
                state.app_id.unwrap_or_default()
            ));
            if let Some(path) = &state.game_path
                && !path.is_empty()
                && settings::game_paths(game.game_id).game.is_none()
            {
                entries.push(t!("settings.steam.saveDetected", path = path));
                detected.push((game.game_id.to_owned(), path.clone()));
            }
            true
        });
        ensure!(!games.is_empty(), failure("noneReady"));
    }
    let names: Vec<_> = games.iter().map(|game| game_name(game.game_id)).collect();
    let mut detail = t!("backend.steamBridge.confirmationDetail");
    if !entries.is_empty() {
        detail = format!("{}\n\n{detail}", entries.join("\n"));
    }
    let label = if action == Action::Restore { "restoreAction" } else { "applyAction" };
    let answer = dialogs::show(Message {
        kind: MessageKind::Question,
        title: t!("backend.steamBridge.title"),
        message: t!(
            "backend.steamBridge.confirmOperation",
            label = t!(format!("backend.steamBridge.{label}")),
            path = names.join("、")
        ),
        detail,
        buttons: vec![t!("common.actions.cancel"), t!("backend.steamBridge.continue")],
        default_id: 0,
        cancel_id: 0,
    });
    if answer != 1 {
        return Ok(None);
    }
    let answer = run(&program(), &Request { action, games })?.accepted()?;
    let mut warnings = answer.warnings.unwrap_or_default();
    for (id, path) in detected {
        if let Err(error) = settings::update_game(&id, |game| {
            if game.text("gamePath").trim().is_empty() {
                game.set("gamePath", path);
            }
        }) {
            warnings.push(format!("{error:#}"))
        }
    }
    Ok(Some(SteamBridgeChange { message: answer.message, warnings }))
}

/// Asks, then sets the bridge up for a game, or for all of them with what is known of the others.
pub fn apply(game_id: &str, options: &SteamBridgeOptions, all: bool) -> Result<Option<SteamBridgeChange>> {
    check_game(game_id)?;
    let unchosen = SteamBridgeOptions::default();
    let ids = configured_games();
    let mut games = vec![request(game_id, options)?];
    if all {
        for id in &ids {
            if id != game_id {
                games.push(request(id, &unchosen)?);
            }
        }
    }
    change(Action::Apply, games, all)
}

/// Asks, then removes the bridge of a game.
pub fn restore(game_id: &str) -> Result<Option<SteamBridgeChange>> {
    check_game(game_id)?;
    change(Action::Restore, vec![GameRequest { game_id, ..Default::default() }], false)
}

/// Lets the user pick the publisher's launcher. Nothing when canceled.
pub fn select_launcher(game_id: &str) -> Result<Option<String>> {
    select_executable(game_id, t!("backend.steamBridge.chooseOfficialLauncher"))
}

pub fn select_client(game_id: &str) -> Result<Option<String>> {
    select_executable(game_id, t!("settings.steam.clientPath"))
}

fn select_executable(game_id: &str, title: String) -> Result<Option<String>> {
    check_game(game_id)?;
    let picked = dialogs::pick_file(&dialogs::PickOptions {
        title,
        filters: vec![dialogs::FileFilter {
            name: t!("backend.steamBridge.launcherFilter"),
            extensions: vec!["exe".into()],
        }],
        ..Default::default()
    });
    let Some(picked) = picked.map(|file| file.to_string_lossy().into_owned()) else {
        return Ok(None);
    };
    check_launcher(&picked)?;
    Ok(Some(picked))
}

/// The page of a game in the Steam library.
pub fn library_url(game_id: &str, detected: Option<u32>) -> Result<String> {
    check_game(game_id)?;
    let app = detected.filter(|id| *id > 0).ok_or_else(|| failure("unsupportedGame"))?;
    Ok(format!("steam://nav/games/details/{app}"))
}

/// The last step of starting a game. Preparations and the loader's result check stay in Mira.
/// Only the executable that actually starts the client belongs in Steam's process tree.
pub(crate) fn start_elevated(game_id: &str, exe: &Path, folder: &Path, args: &[String]) -> Result<()> {
    let direct = || launch::start_elevated(exe, folder, args);
    if supports(game_id)
        && let Some(game) = settings::game_paths(game_id).game
    {
        return start(game_id, &game, exe, folder, args, direct);
    }
    direct()
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Start<'a> {
    game_id: &'a str,
    game: &'a Path,
    user_data: &'a Path,
    program: &'a Path,
    folder: &'a Path,
    arguments: &'a [String],
    controller: controllers::Routing,
    client: Option<PathBuf>,
    record_time: Option<bool>,
    watch_exit: bool,
}

/// A local start is safe only before the Steam copy received the order. If the acknowledgement
/// is lost, starting the same loader again could open a duplicate or overwrite its status file.
pub(crate) fn start(
    game_id: &str,
    game: &Path,
    exe: &Path,
    folder: &Path,
    args: &[String],
    direct: impl FnOnce() -> Result<()>,
) -> Result<()> {
    match dispatch(game_id, game, exe, folder, args, Duration::from_secs(35))? {
        Route::Started => Ok(()),
        Route::Local => direct(),
        Route::Track => {
            direct()?;
            notify_launch(game_id, game);
            Ok(())
        }
        Route::Report(_) => Err(failure("resultMissing")),
    }
}

pub(crate) enum Route {
    Local,
    Track,
    Started,
    /// A launcher such as ArkLoader sends a structured result on stdout.
    Report(Vec<u8>),
}

pub(crate) fn dispatch(
    game_id: &str,
    game: &Path,
    exe: &Path,
    folder: &Path,
    args: &[String],
    timeout: Duration,
) -> Result<Route> {
    let helper = program();
    if !supports(game_id) || !helper.is_file() {
        return Ok(Route::Local);
    }
    let controller = controllers::routing(game_id);
    let client = (controller == controllers::Routing::Steam).then(|| client_image(game_id, Some(game))).flatten();
    let watch_exit = game_id == SILVER_PALACE && client.is_some();
    let start = Start {
        game_id, game, user_data: paths::profile_dir(), program: exe, folder, arguments: args, controller, client, record_time: record_time(game_id),
        watch_exit,
    };
    // Keep program arguments off disk. Only the Silver Palace sender can stay
    // alive outside Steam's process tree to supervise the end of this launch.
    let program = launch::Program::new(helper)
        .arg("--start-game")
        .input(serde_json::to_vec(&start)?)
        .timeout(timeout)
        .outlives_manager();
    let reply = if watch_exit {
        launch_reply(&program)?
    } else {
        let result = program.run()?;
        if !result.error_text().trim().is_empty() {
            warn!("Steam ({game_id}): {}", result.error_text().trim());
        }
        result.checked()?.text()
    };
    let reply = reply.trim();
    if controller == controllers::Routing::Steam {
        *INPUT_HANDOFF.lock().unwrap_or_else(PoisonError::into_inner) =
            Some(reply == "started" || reply.starts_with("report:"));
    }
    match reply {
        "started" => {
            info!("Steam started the game program for {game_id}");
            Ok(Route::Started)
        }
        "track" => Ok(Route::Track),
        "local" => Ok(Route::Local),
        report if report.starts_with("report:") => Ok(Route::Report(report["report:".len()..].as_bytes().to_vec())),
        _ => Err(failure("resultMissing")),
    }
}

/// One complete line acknowledges launch. The helper can then follow the game
/// without holding up Mira or depending on either Mira or Steam staying open.
fn launch_reply(program: &launch::Program) -> Result<String> {
    let worker = program.start()?;
    let mut error = None;
    while let Some((stream, line)) = worker.next()? {
        match stream {
            launch::Stream::Out => return Ok(line),
            launch::Stream::Error => {
                warn!("Steam ({SILVER_PALACE}): {line}");
                error = Some(line);
            }
        }
    }
    Err(error.map(Error::msg).unwrap_or_else(|| failure("resultMissing")))
}

/// A non-elevated Steam client can still track play time for an elevated game.
pub(crate) fn notify_launch(game_id: &str, game: &Path) {
    if !supports(game_id) {
        return;
    }
    let (id, game) = (game_id.to_owned(), game.to_owned());
    crate::support::task::detach("steam-notify", move || {
        let launch = GameRequest {
            game_id: &id,
            record_time: record_time(&id),
            client: client_image(&id, Some(&game)),
            game: Some(game),
            qaqr_user_data: Some(paths::profile_dir()),
            ..Default::default()
        };
        let request = Request { action: Action::Notify, games: vec![launch] };
        match run(&program(), &request).and_then(Answer::accepted) {
            Ok(answer) if answer.changed => info!("Steam: requested game tracking for {id}"),
            Ok(_) => {}
            Err(error) => warn!("Steam: could not notify for {id}: {error:#}"),
        }
    });
}

/// Brings installed bridges up to date. Returns how long to leave the program alone afterwards.
fn auto_sync() -> Option<Duration> {
    const LATER: Duration = Duration::from_secs(300);
    let _changing = CHANGING.begin()?;
    let ids = configured_games();
    if ids.is_empty() {
        return None;
    }
    let games = ids.iter().map(|game| GameRequest {
        game_id: game,
        qaqr_user_data: Some(paths::profile_dir()),
        ..Default::default()
    });
    let now = chrono::Utc::now().timestamp_millis();
    let answer = match run(&program(), &Request { action: Action::AutoSync, games: games.collect() }) {
        Ok(answer) => answer,
        Err(error) => {
            let error = Some(format!("{error:#}"));
            *automation() = Some(SteamAutomation { error, checked_at: now, ..Default::default() });
            return Some(LATER);
        }
    };
    let warnings = answer.warnings.unwrap_or_default();
    let mut last = automation();
    if !answer.success || answer.changed || answer.deferred || !warnings.is_empty() {
        *last = Some(SteamAutomation {
            success: answer.success,
            changed: answer.changed,
            deferred: answer.deferred,
            message: answer.message,
            warnings,
            error: answer.error,
            checked_at: now,
        });
    } else if !last.as_ref().is_some_and(|last| last.changed) {
        *last = None;
    }
    (!answer.success || answer.changed).then_some(LATER)
}

/// Looks every minute whether an installed bridge has to be brought up to date. It stops with the program.
pub fn initialize() {
    let mut next = Instant::now() + Duration::from_secs(20);
    Timer::every("steam-bridge", Duration::from_secs(20), move || {
        if Instant::now() >= next {
            next = Instant::now() + auto_sync().unwrap_or(Duration::from_secs(60));
        }
    })
    .forget();
    // Requests of a manager that was ended in the middle of one.
    let left = paths::profile_dir().join("steam-bridge-requests");
    if let Err(error) = fs::remove_dir_all(&left)
        && error.kind() != io::ErrorKind::NotFound
    {
        warn!("{}: {error}", left.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supervised_launch_accepts_the_first_reply_and_preserves_errors() {
        let helper = |command| launch::Program::system("cmd.exe")
            .args(["/d", "/c", command]).timeout(Duration::from_secs(3)).outlives_manager();
        assert_eq!(launch_reply(&helper("echo started&echo extra")).unwrap(), "started");
        assert_eq!(launch_reply(&helper("echo rejected 1>&2&exit 1")).unwrap_err().to_string().trim(), "rejected");
    }

    #[test]
    fn library_links_follow_the_detected_edition_of_the_game() {
        for game in &definitions::BUILTIN_GAMES {
            assert!(supports(game.id));
        }
        assert_eq!(library_url("new-game", Some(123)).unwrap(), "steam://nav/games/details/123");
        assert_eq!(library_url("neverness-to-everness", Some(4706890)).unwrap(), "steam://nav/games/details/4706890");
        assert!(library_url("../invalid", Some(1)).is_err());
        assert!(library_url("arknights", None).is_err());
    }

    #[test]
    fn batch_requires_a_real_steam_root_and_a_ready_game() {
        let mut status = SteamGameStatus {
            app_id: Some(123),
            steam_root: Some(String::new()),
            account_known: true,
            owned: true,
            client_ready: true,
            metadata_ready: true,
            ..Default::default()
        };
        assert!(!status.ready());
        status.steam_root = Some(r"D:\Steam".into());
        assert!(status.ready());
        status.owned = false;
        assert!(!status.ready());
    }

    #[test]
    fn requests_have_the_names_the_program_reads() {
        let options = SteamBridgeOptions {
            launch_method: Some(LaunchMethod::Qaqr),
            auto_sync: Some(false),
            launcher: Some(r"C:\L\Launcher.exe".into()),
            ..Default::default()
        };
        let request = Request {
            action: Action::AutoSync,
            games: vec![GameRequest {
                game_id: ENDFIELD,
                launch_method: options.launch_method,
                launcher: options.launcher.as_deref(),
                auto_sync: options.auto_sync,
                qaqr_user_data: Some(Path::new("U")),
                ..Default::default()
            }],
        };
        assert_eq!(
            serde_json::to_value(&request).unwrap(),
            json!({ "Action": "auto-sync", "Games": [{ "GameId": "endfield", "QaqrUserData": "U", "LaunchMethod": "qaqr",
                "ChannelId": null, "Launcher": r"C:\L\Launcher.exe", "QaqrSteamManaged": null, "AutoSync": false }] })
        );
        for refused in ["launcher.exe", r"C:\a.bat", "C:\\a\n.exe"] {
            assert!(check_launcher(refused).is_err());
        }
        assert!(check_launcher("").is_ok() && check_launcher(r"C:\a b\L.EXE").is_ok());
    }

    #[test]
    fn the_answer_is_read_and_the_request_removed() {
        let folder = tempfile::tempdir().unwrap();
        let script = |name: &str, answer: &str| {
            let file = folder.path().join(name);
            // `%3` is the file for the answer.
            fs::write(&file, format!("@echo off\r\n>\"%~3\" echo {answer}\r\n")).unwrap();
            file
        };
        let request = || Request { action: Action::Status, games: Vec::new() };
        let answer = r#"{"success":true,"games":[{"gameId":"endfield","phase":null,"steamRoot":"","options":{"launchMethod":"qaqr","channelId":"bilibili","launcher":"","qaqrSteamManaged":true,"autoSync":true}}]}"#;
        let answer = run(&script("ok.cmd", answer), &request()).unwrap().accepted().unwrap();
        assert_eq!(answer.games[0].options.channel_id, Some(ChannelId::Bilibili));
        let stopped = run(&script("stopped.cmd", r#"{"success":false,"progress":"halfway"}"#), &request());
        assert_eq!(stopped.unwrap_err().to_string(), "halfway");
        let refused = run(&script("no.cmd", r#"{"success":false,"error":"no"}"#), &request()).unwrap();
        assert_eq!(refused.accepted().unwrap_err().to_string(), "no");
        let requests = paths::profile_dir().join("steam-bridge-requests");
        assert_eq!(fs::read_dir(requests).unwrap().count(), 0);
    }
}
