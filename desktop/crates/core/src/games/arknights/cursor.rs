//! Earlier versions replaced the game's cursor by renaming a file in the game's folder. The
//! runtime does it now without touching a file. What was renamed is put back once.

use std::time::Duration;

use super::{
    GAME, component, files,
    launch_option::{LaunchOption, configured_game},
    runtime, service,
    worker::{self, Run},
};
use crate::{games::settings, prelude::*};

const PROGRAM: &str = "cursor/ArknightsSystemCursor.Cli.exe";
/// Set once nothing is left to put back.
const SETTLED: &str = "arknightsCursorSettled";

/// What the program answers.
#[derive(Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct Answer {
    success: bool,
    error: Option<String>,
    status: Option<Report>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Report {
    mode: String,
    game_directory: String,
}

/// Where the program keeps the game's own files.
fn state_folder() -> PathBuf {
    service::paths().root.join("SystemCursor")
}

/// Whether an earlier version may have renamed the game's file and it was not put back yet.
pub(super) fn was_replaced() -> bool {
    state_folder().is_dir() && settings::game(GAME).is_some_and(|game| !game.flag(SETTLED, false))
}

fn command(action: &str, game: &Path) -> Result<Report> {
    let resolve = |name: &str| {
        component::resolve_file(name).map_err(|_| crate::error::anyhow!(t!("arknights.cursor.componentInvalid")))
    };
    resolve(&format!("{PROGRAM}.config"))?;
    let program = resolve(PROGRAM)?;
    let state = state_folder();
    files::assert_outside_game(&state, Some(game))?;
    let folder = game.parent().unwrap_or(game);
    let (directory, state) = (folder.to_string_lossy(), state.to_string_lossy());
    let answer = worker::run(Run {
        measure: None,
        program: &program,
        arguments: &[action, "--game-dir", &directory, "--state-dir", &state, "--json"],
        input: String::new(),
        timeout: Duration::from_secs(120),
        reporting: false,
        max_output: 1 << 20,
        cancel: None,
        on_line: None,
    })?;
    let failed = || t!("arknights.cursor.operationFailed");
    let text = String::from_utf8_lossy(&answer.output);
    let found: Answer =
        serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|_| crate::error::anyhow!(failed()))?;
    if answer.code != Some(0) || !found.success {
        bail!(found.error.filter(|error| !error.is_empty()).unwrap_or_else(failed));
    }
    let report = found.status.filter(|status| paths::same(&status.game_directory, folder));
    report.with_context(|| t!("arknights.cursor.componentInvalid"))
}

/// Puts the game's file back while the game is closed. The system's cursor stays on as an option
/// of the start.
pub(super) fn settle() -> Result<()> {
    if !was_replaced() || !component::supports(LaunchOption::Cursor.capability()) {
        return Ok(());
    }
    ensure!(!runtime::is_running(), t!("arknights.cursor.gameRunning"));
    let game = configured_game()?;
    let replaced = matches!(command("status", &game)?.mode.to_lowercase().as_str(), "system" | "missing");
    if replaced {
        command("restore", &game)?;
    }
    settings::update_game(GAME, |game| {
        if replaced {
            game.set(LaunchOption::Cursor.field(), true);
        }
        game.set(SETTLED, true);
    })
    .map(drop)
}
