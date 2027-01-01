//! Switches the loader applies when the manager starts the game. Each one is stored on the
//! Arknights entry of the configuration and needs a capability of the tools.

use super::{GAME, component, cursor, enhance, files, runtime};
use crate::{games::settings, prelude::*};

/// How many pictures a second the game draws while another window is in front.
const BACKGROUND_FPS: &str = "arknightsBackgroundFps";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LaunchOption {
    OriginalHd,
    Window,
    Mouse,
    /// The system's cursor in place of the game's.
    Cursor,
    /// What is on the screen follows a switch at once. Still to be proven in the game.
    ScreenRefresh,
}

impl LaunchOption {
    pub const ALL: [Self; 5] = [Self::OriginalHd, Self::Window, Self::Mouse, Self::Cursor, Self::ScreenRefresh];

    /// The field of the game's configuration.
    pub const fn field(self) -> &'static str {
        match self {
            Self::OriginalHd => "arknightsOriginalHD",
            Self::Window => "arknightsResizableWindow",
            Self::Mouse => "arknightsCoalesceMouse",
            Self::Cursor => "arknightsSystemCursor",
            Self::ScreenRefresh => "arknightsScreenRefresh",
        }
    }

    pub const fn capability(self) -> &'static str {
        match self {
            Self::OriginalHd => "texture-hd-v1",
            Self::Window => "aspect-window-resize-v1",
            Self::Mouse => "raw-mouse-coalesce-v1",
            Self::Cursor => "runtime-cursor-v1",
            Self::ScreenRefresh => "screen-refresh-v1",
        }
    }

    /// Where its texts are, `arknights.<name>`.
    const fn name(self) -> &'static str {
        match self {
            Self::OriginalHd => "originalHD",
            Self::Window => "window",
            Self::Mouse => "mouse",
            Self::Cursor => "cursor",
            Self::ScreenRefresh => "screenRefresh",
        }
    }

    const fn argument(self) -> Option<&'static str> {
        match self {
            Self::OriginalHd => None,
            Self::Window => Some("--resizable-window"),
            Self::Mouse => Some("--coalesce-mouse"),
            Self::Cursor => Some("--system-cursor"),
            Self::ScreenRefresh => Some("--screen-refresh"),
        }
    }

    pub fn is_enabled(self) -> bool {
        settings::game(GAME).is_some_and(|game| game.flag(self.field(), false))
            || (self == Self::Cursor && cursor::was_replaced())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchOptionStatus {
    pub game_path: PathBuf,
    pub enabled: bool,
    pub supported: bool,
    pub game_running: bool,
}

/// `Arknights.exe` as configured, when it is there and no link leads to it.
pub(super) fn configured_game() -> Result<PathBuf> {
    let text = settings::game(GAME).map(|game| game.text("gamePath")).unwrap_or_default();
    let path = PathBuf::from(text.trim());
    let named = path.file_name().is_some_and(|name| name.eq_ignore_ascii_case("Arknights.exe"));
    ensure!(path.is_absolute() && named && path.exists(), t!("arknights.errors.gameMissing"));
    files::assert_no_links(&path)?;
    Ok(paths::resolve(path))
}

pub fn status(option: LaunchOption) -> Result<LaunchOptionStatus> {
    let game_path = configured_game()?;
    let supported = component::package()?.has(option.capability());
    Ok(LaunchOptionStatus { game_path, enabled: option.is_enabled(), supported, game_running: runtime::is_running() })
}

/// `game_path` is the one the page showed; the change is refused when it is another by now.
pub fn set_enabled(option: LaunchOption, enabled: bool, game_path: &Path) -> Result<LaunchOptionStatus> {
    let before = status(option)?;
    let same = paths::same(game_path, &before.game_path) && paths::same(configured_game()?, &before.game_path);
    ensure!(game_path.is_absolute() && same, t!("arknights.errors.changed"));
    let text = |name: &str| t!(format!("arknights.{}.{name}", option.name()));
    ensure!(!before.game_running, text("gameRunning"));
    ensure!(!enabled || before.supported, text("unsupported"));
    if option == LaunchOption::Cursor {
        cursor::settle()?;
    }
    settings::update_game(GAME, |game| game.set(option.field(), enabled))?;
    if option == LaunchOption::OriginalHd {
        enhance::choice_changed(enabled)?;
    }
    Ok(LaunchOptionStatus { enabled, ..before })
}

/// Nothing for the game's own rate.
pub fn background_fps() -> Option<u32> {
    let game = settings::game(GAME)?;
    let rate = u32::try_from(game.value(BACKGROUND_FPS).as_u64()?).ok()?;
    (5..=120).contains(&rate).then_some(rate)
}

/// From the next start on.
pub fn set_background_fps(rate: Option<u32>) -> Result<()> {
    ensure!(rate.is_none() || component::supports("background-fps-v1"), t!("arknights.backgroundFps.unsupported"));
    settings::update_game(GAME, |game| game.set(BACKGROUND_FPS, rate)).map(drop)
}

/// Everything the loader is told at a start.
pub(super) fn arguments() -> Result<Vec<String>> {
    let mut arguments = Vec::new();
    for option in LaunchOption::ALL {
        arguments.extend(argument(option)?.map(str::to_owned));
    }
    if let Some(rate) = background_fps().filter(|_| component::supports("background-fps-v1")) {
        arguments.extend(["--background-fps".to_owned(), rate.to_string()]);
    }
    Ok(arguments)
}

/// The loader's argument for an option that is on. Fails when the tools cannot do it.
fn argument(option: LaunchOption) -> Result<Option<&'static str>> {
    if !option.is_enabled() {
        return Ok(None);
    }
    // An experiment that the tools no longer have is no reason to keep the game from starting.
    let supported = component::package()?.has(option.capability());
    ensure!(supported || option == LaunchOption::ScreenRefresh, t!(format!("arknights.{}.unsupported", option.name())));
    Ok(option.argument().filter(|_| supported))
}
