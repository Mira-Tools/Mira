//! Which programs run, asked of the kernel. Unlike a process list of another program this also names the file of
//! one that runs as administrator while the manager does not.

use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, WPARAM},
        UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE},
    },
    core::BOOL,
};

use super::{definitions::*, neverness, promilia, settings, silver_palace, wuwa};
use crate::{
    prelude::*,
    system::windows::{process_file, process_instance, processes, terminate_instance},
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunningProgram {
    pub name: String,
    pub pid: u32,
    /// Nothing when Windows does not tell, as for some protected processes.
    pub file: Option<PathBuf>,
}

/// The running programs with one of `names`, whatever their case.
pub fn running_programs(names: &[&str]) -> Result<Vec<RunningProgram>> {
    let wanted: Vec<String> = names.iter().map(|name| name.to_lowercase()).collect();
    let found = processes()?.into_iter().filter(|process| wanted.contains(&process.name.to_lowercase()));
    Ok(found.map(|process| RunningProgram { file: process_file(process.pid), pid: process.pid, name: process.name }).collect())
}

/// Whether a program with one of these names runs. A listing that fails counts as not running.
pub fn any_running(names: &[&str]) -> bool {
    running_programs(names).is_ok_and(|programs| !programs.is_empty())
}

/// The instance the user saw when asking to close the game.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunningGame {
    pub(crate) game_id: String,
    pub(crate) pid: u32,
    started: u64,
}

fn client_names(game_id: &str) -> &'static [&'static str] {
    match game_id {
        ARKNIGHTS => &["Arknights.exe"],
        GENSHIN_IMPACT => &["YuanShen.exe", "GenshinImpact.exe"],
        ENDFIELD => &["Endfield.exe"],
        ZENLESS_ZONE_ZERO => &["ZenlessZoneZero.exe"],
        WUTHERING_WAVES => &[wuwa::CLIENT],
        NEVERNESS => &[neverness::paths::PROCESS],
        STAR_RAIL => &["StarRail.exe"],
        SILVER_PALACE => &[silver_palace::paths::PROCESS],
        AZUR_PROMILIA => &promilia::paths::EXECUTABLES,
        _ => &[],
    }
}

/// Some settings name a launcher. Only the client in its installation counts.
fn belongs_to(game_id: &str, configured: Option<&Path>, file: &Path) -> bool {
    let Some(program) = configured else {
        // Other Unreal games also use Client-Win64-Shipping.exe.
        return game_id != WUTHERING_WAVES || wuwa::game_root(file).is_some();
    };
    let root = match game_id {
        WUTHERING_WAVES | SILVER_PALACE => program.parent(),
        NEVERNESS => program.parent().and_then(|folder| {
            // A regional launcher can be in a subfolder of its own name.
            let nested = folder.file_name().zip(program.file_stem()).is_some_and(|(a, b)| a.eq_ignore_ascii_case(b));
            if nested { folder.parent() } else { Some(folder) }
        }),
        _ => None,
    };
    let matches = |file: &Path, target: &Path| {
        if root.is_some() { paths::is_inside(file, target) } else { paths::same(file, target) }
    };
    let target = root.unwrap_or(program);
    // Windows reports the resolved path when the installation is reached through a junction.
    matches(file, target) || std::fs::canonicalize(target).is_ok_and(|real| {
        std::fs::canonicalize(file).is_ok_and(|image| matches(&image, &real))
    })
}

/// A running client, whoever started it. A protected process can be shown but cannot be closed without its identity.
pub fn running_game(game_id: &str) -> Result<Option<RunningGame>> {
    running_client(game_id, settings::game_paths(game_id).game.as_deref())
}

/// A helper follows the installation chosen at launch, even after a change of game or profile.
pub(super) fn running_client(game_id: &str, configured: Option<&Path>) -> Result<Option<RunningGame>> {
    let names = client_names(game_id);
    let matches = |name: &str| {
        if names.is_empty() {
            configured.and_then(Path::file_name).is_some_and(|own| own.eq_ignore_ascii_case(name))
        } else {
            names.iter().any(|own| own.eq_ignore_ascii_case(name))
        }
    };
    for process in processes()? {
        if process.pid == std::process::id() || !matches(&process.name) {
            continue;
        }
        let started = match process_instance(process.pid) {
            Some((file, started)) => {
                if !file.file_name().is_some_and(|name| name.eq_ignore_ascii_case(&process.name))
                    || !belongs_to(game_id, configured, &file)
                {
                    continue;
                }
                started
            }
            None => 0,
        };
        return Ok(Some(RunningGame { game_id: game_id.into(), pid: process.pid, started }));
    }
    Ok(None)
}

/// Asks the windows of a running game to close, as their X does.
pub(crate) fn close_windows(game_id: &str) -> Result<()> {
    unsafe extern "system" fn ask(window: HWND, process: LPARAM) -> BOOL {
        let mut pid = 0;
        // SAFETY: the output is live for the call, and a window that is gone fails these checks.
        unsafe {
            GetWindowThreadProcessId(window, Some(&mut pid));
            if pid as isize == process.0 && IsWindowVisible(window).as_bool() {
                let _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        true.into()
    }
    let Some(game) = running_game(game_id)? else { return Ok(()) };
    // SAFETY: the callback gets a number and is done when the call returns.
    unsafe { EnumWindows(Some(ask), LPARAM(game.pid as isize)) }.with_context(|| t!("desktop.bar.closeFailed"))
}

pub(crate) fn force_close(game: &RunningGame) -> Result<()> {
    ensure!(settings::active_game_id() == game.game_id, t!("backend.games.launch.gameChanged"));
    let Some(current) = running_game(&game.game_id)? else { return Ok(()) };
    ensure!(&current == game, t!("desktop.bar.gameChanged"));
    ensure!(game.started != 0, t!("desktop.bar.closeDenied"));
    terminate_instance(game.pid, game.started).with_context(|| t!("desktop.bar.closeFailed"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_program_is_listed_with_its_file() {
        let file = std::env::current_exe().unwrap();
        let name = file.file_name().unwrap().to_string_lossy().to_uppercase();
        let found = running_programs(&[&name, "no-such-program.exe"]).unwrap();
        let this = found.iter().find(|program| program.pid == std::process::id()).unwrap();
        assert!(paths::same(this.file.as_ref().unwrap(), &file));
    }

    #[test]
    fn the_launcher_and_another_games_client_are_not_the_game() {
        let launcher = Path::new("D:/Waves/Wuthering Waves.exe");
        let client = Path::new("D:/Waves/Client/Binaries/Win64/Client-Win64-Shipping.exe");
        assert!(!client_names(WUTHERING_WAVES).contains(&wuwa::LAUNCHER));
        assert!(belongs_to(WUTHERING_WAVES, Some(launcher), client));
        assert!(!belongs_to(WUTHERING_WAVES, Some(launcher), Path::new("D:/Waves2/Client-Win64-Shipping.exe")));
    }

    #[test]
    fn only_the_confirmed_instance_of_the_configured_program_is_closed() {
        use crate::{api::games::{LaunchRequest, force_close_game, launch_game}, support::testing, system::launch::Program};
        let _guard = testing::exclusive();
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join(format!("MiraTestClient-{}.exe", std::process::id()));
        // sort waits on the input pipe until the test ends.
        let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32/sort.exe");
        std::fs::copy(system, &file).unwrap();
        let old = config::current();
        config::update(|config| {
            config.set("games", json!([{ "id": "sample", "gamePath": file }]));
            config.set("activeGameId", "sample");
            Ok(())
        }).unwrap();
        let client = Program::new(&file).start().unwrap();
        let game = running_game("sample").unwrap().unwrap();
        assert_eq!(game.pid, client.pid());
        let error = launch_game(LaunchRequest::Direct, Some("sample")).unwrap_err();
        assert_eq!(error.to_string(), t!("desktop.bar.alreadyRunning"));
        assert!(terminate_instance(game.pid, game.started + 1).is_err());
        assert!(client.is_running());
        force_close_game(&game).unwrap();
        assert!(!client.is_running());
        // A process snapshot can still list a client just after its handle was signaled.
        testing::wait_until(|| running_game("sample").unwrap().is_none());
        let next = Program::new(&file).start().unwrap();
        assert!(force_close_game(&game).is_err());
        assert!(next.is_running());
        next.close_input();
        next.wait().unwrap();
        config::update(|config| {
            *config = (*old).clone();
            Ok(())
        }).unwrap();
    }
}
