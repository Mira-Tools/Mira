//! The games whose Mods are Unreal packages: Neverness to Everness and Silver Palace.
//!
//! Both run on the player's Aurora. Its engine loads from `AuroraMods` and shows a folder with the prefix `AU GRP - `
//! as a group. For Silver Palace it takes SPF along, which runs what the Mods declare in the game.

pub mod aurora;
pub mod check;
pub mod contents;
pub mod deployment;
pub mod details;
pub mod files;
pub mod foreign;
mod package_id;
mod quick_start;
pub mod service;
pub mod session;
pub mod spf;
pub mod subject;

pub use check::{GameMatch, PakCheck};
pub use deployment::DeployedMod;
pub use details::{Doubled, PakDetails};
pub use foreign::Adopted;
pub use service::{PakClient, PakLoader, PakMods, PakSession, PakStatus};

use std::{
    collections::{HashMap, HashSet},
    sync::{
        Arc, LazyLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use super::{
    definitions::{NEVERNESS, SILVER_PALACE, is_pak_game},
    endfield::control_pipe::ReloadReply,
    neverness, running_programs, settings, silver_palace,
};
use crate::{
    characters::{catalog, hidden, libraries, shelves},
    desktop::notifications::{ChangeReason, MODS_CHANGED, ModsChanged},
    mods::{loaders, store},
    overlay::mod_controls,
    prelude::*,
};
use service::{Host, Service};

const FOLDER: &[&str] = &["AuroraMods", "AU GRP - QAQR"];

/// One line of what a loader needs before it can start a game.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    pub id: String,
    pub title: String,
    pub ok: bool,
    pub message: String,
}

struct AuroraGame {
    game_id: &'static str,
    /// What Aurora calls the game.
    aurora: &'static str,
    describe: fn(&Path) -> Option<PakClient>,
}

impl Host for AuroraGame {
    fn client(&self) -> PakClient {
        settings::game_paths(self.game_id).game.and_then(|game| (self.describe)(&game)).unwrap_or_default()
    }
    fn loader(&self) -> (Option<PathBuf>, bool) {
        let picked = settings::game(self.game_id).map(|game| game.text("pakLoaderPath")).unwrap_or_default();
        match picked.trim() {
            "" => (aurora::find(), false),
            picked => (Some(picked.into()), true),
        }
    }
    fn mods_root(&self) -> PathBuf {
        loaders::loader_mods_root(self.game_id, "pak")
    }
    fn hidden(&self) -> Box<dyn Fn(&str) -> bool + '_> {
        let hidden = hidden::HiddenNames::of(self.game_id);
        Box::new(move |character| hidden.contains(character))
    }
    fn running(&self, names: &[&str]) -> Result<HashSet<String>> {
        let programs = running_programs::running_programs(names)?;
        Ok(programs.into_iter().map(|program| program.name.to_lowercase()).collect())
    }
    fn prepare(&self, client: &PakClient) -> Result<Vec<String>> {
        if running_programs::any_running(&[aurora::EXECUTABLE]) {
            bail!(t!("backend.pak.auroraRunning"));
        }
        aurora::select_game(self.aurora, &client.root)?;
        Ok(vec!["--quick-start".into()])
    }
    fn start(&self, loader: &Path, args: &[String]) -> Result<()> {
        super::steam::bridge::start_elevated(self.game_id, loader, loader.parent().unwrap_or(loader), args)
    }
    fn arrange(&self, client: &PakClient, mods: &mut [DeployedMod]) {
        if self.game_id != SILVER_PALACE || mods.is_empty() {
            return;
        }
        match check::game_assets(client, &data_folder(SILVER_PALACE)) {
            Ok(game) => mods.iter_mut().for_each(|item| {
                item.lift = check::lift(&item.path, &game);
                if item.lift > 0 {
                    info!("[Pak] {} goes above the game's own updates", item.name);
                }
            }),
            Err(error) => warn!("[Pak] The Mods go in with the names they have: {error:#}"),
        }
    }
    fn attach(&self, folder: &Path, mods: &[PathBuf]) -> Option<String> {
        (self.game_id == SILVER_PALACE).then(|| spf::attach(folder, mods)).flatten()
    }
    fn detach(&self, folder: &Path) {
        if self.game_id == SILVER_PALACE {
            spf::detach(folder);
        }
    }
    fn close(&self, _game: &str) -> Result<()> {
        running_programs::close_windows(self.game_id)
    }
    fn start_game(&self, client: &PakClient, cancel: CancelToken) {
        quick_start::request(self.game_id, &client.root, cancel);
    }
    fn changed(&self) {
        settings::notify_games_changed();
    }
}

/// The folder with the library of a game and what is remembered about it.
fn data_folder(game_id: &str) -> PathBuf {
    paths::data_root().join(if game_id == NEVERNESS { "NTE" } else { "SilverPalace" })
}

static NEVERNESS_SERVICE: LazyLock<Arc<Service>> = LazyLock::new(|| {
    let describe = |game: &Path| {
        let neverness::paths::Client { root, region, version, paks, .. } = neverness::paths::describe(game)?;
        Some(PakClient { found: true, root, region, version, paks })
    };
    Service::new(
        NEVERNESS,
        neverness::paths::PROCESS,
        &neverness::paths::LAUNCHER_PROCESSES,
        deployment::Deployment::new(data_folder(NEVERNESS), FOLDER),
        Box::new(AuroraGame { game_id: NEVERNESS, aurora: "nte", describe }),
    )
});

static SILVER_PALACE_SERVICE: LazyLock<Arc<Service>> = LazyLock::new(|| {
    let describe = |game: &Path| {
        let silver_palace::paths::Client { root, region, version, paks } = silver_palace::paths::describe(game)?;
        Some(PakClient { found: true, root, region, version, paks })
    };
    Service::new(
        SILVER_PALACE,
        silver_palace::paths::PROCESS,
        &silver_palace::paths::LAUNCHER_PROCESSES,
        deployment::Deployment::new(data_folder(SILVER_PALACE), FOLDER),
        Box::new(AuroraGame { game_id: SILVER_PALACE, aurora: "sp", describe }),
    )
});

fn service(game_id: &str) -> Result<&'static Arc<Service>> {
    match game_id {
        NEVERNESS => Ok(&NEVERNESS_SERVICE),
        SILVER_PALACE => Ok(&SILVER_PALACE_SERVICE),
        _ => bail!(t!("backend.pak.unsupported")),
    }
}

pub fn status(game_id: &str) -> Result<PakStatus> {
    Ok(service(game_id)?.status())
}

/// Starts the game with its enabled Mods. The answer is what to say about Mods that were left out.
pub fn launch(game_id: &str) -> Result<Option<String>> {
    let _operation = aurora::OPERATION.begin().with_context(|| t!("backend.pak.busy"))?;
    service(game_id)?.launch()
}

/// Takes the Mods out of the game's folder.
pub fn restore(game_id: &str) -> Result<PakStatus> {
    service(game_id)?.restore()
}

pub(crate) fn loader(game_id: &str) -> Result<PakLoader> {
    Ok(service(game_id)?.loader())
}

pub(crate) fn install_aurora(game_id: &str) -> Result<()> {
    let operation = aurora::OPERATION.begin().with_context(|| t!("backend.pak.busy"))?;
    let before = loader(game_id)?;
    aurora::install(Some(&before.path))?;
    if before.custom {
        settings::update_game(game_id, |game| game.set("pakLoaderPath", ""))?;
    }
    drop(operation);
    crate::install::external::AURORA.changed();
    Ok(())
}

/// Uses this loader, or the one that is found when there is none.
pub fn select_loader(game_id: &str, file: Option<&Path>) -> Result<PakStatus> {
    let _operation = aurora::OPERATION.begin().with_context(|| t!("backend.pak.busy"))?;
    let service = service(game_id)?;
    if let Some(file) = file
        && !(file.is_file() && file.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("exe")))
    {
        bail!(t!("backend.pak.loaderInvalid"));
    }
    settings::update_game(game_id, |game| game.set("pakLoaderPath", file.unwrap_or(Path::new(""))))?;
    Ok(service.status())
}

/// The Mods that go into the game with the next start. Empty for a game whose Mods are no packages.
pub fn enabled_mods(game_id: &str) -> Vec<DeployedMod> {
    if is_pak_game(game_id) { service(game_id).map(|service| service.enabled()).unwrap_or_default() } else { Vec::new() }
}

/// Holds the Mods against the game as it is now, which takes a moment after an update. Only for the game whose files are
/// known.
pub fn check(game_id: &str) -> Result<PakCheck> {
    if game_id != SILVER_PALACE {
        return Ok(PakCheck::default());
    }
    let service = service(game_id)?;
    check::run(&service.client(), &data_folder(game_id), &service.mods())
}

/// What the page of a Mod says about its packages.
pub fn details(game_id: &str, folder: &Path) -> PakDetails {
    details::of_mod(folder, &data_folder(game_id), &enabled_mods(game_id), game_id)
}

/// Moves the Mods others put into the game's folder into the library.
pub fn adopt_foreign(game_id: &str) -> Result<Adopted> {
    let _operation = aurora::OPERATION.begin().with_context(|| t!("backend.pak.busy"))?;
    let service = service(game_id)?;
    service.while_closed(|| {
        if running_programs::any_running(&[aurora::EXECUTABLE]) {
            bail!(t!("backend.pak.auroraRunning"));
        }
        Ok(foreign::adopt(service.foreign(), game_id))
    })
}

pub fn spf_status() -> spf::SpfStatus {
    spf::status(&SILVER_PALACE_SERVICE.enabled_folders())
}

/// The folder of the program that draws a game.
pub(crate) fn program_folder(game_id: &str) -> Option<PathBuf> {
    let game = settings::game_paths(game_id).game?;
    match game_id {
        NEVERNESS => Some(neverness::paths::describe(&game)?.win64),
        SILVER_PALACE => Some(silver_palace::paths::describe(&game)?.root.join(r"SilverPalace\Binaries\Win64")),
        _ => None,
    }
}

/// Names the Mod of a manifest by its item and folder in the library.
fn title(folder: &Path, own: &str) -> String {
    let library = loaders::loader_mods_root(SILVER_PALACE, "pak");
    mod_controls::folder_title(&library, &folder.to_string_lossy(), own)
}

/// Every key SPF answers, with those of the enabled Mods.
pub fn spf_keys() -> spf::keys::SpfKeys {
    spf::keys::read(&spf::root(), &SILVER_PALACE_SERVICE.enabled_folders(), &spf::control(), &title)
}

/// What the enabled Mods are called, by their ids in lower case.
pub fn spf_names() -> HashMap<String, String> {
    let of = |folder: PathBuf| {
        let declared = spf::manifest::declared(&folder).into_iter();
        declared.map(move |own| (own.id.to_ascii_lowercase(), title(&folder, &own.name))).collect::<Vec<_>>()
    };
    SILVER_PALACE_SERVICE.enabled_folders().into_iter().flat_map(of).collect()
}

/// Whether SPF hands the controller to Silver Palace in the run that was just started.
pub(super) fn has_controller() -> bool {
    SILVER_PALACE_SERVICE.in_run().is_some_and(|(folder, _)| spf::has_controller(&folder))
}

/// Has SPF in the running game read the Mods again. Nothing without it.
pub fn reload(game_id: &str) -> Result<Option<ReloadReply>> {
    let Some(control) = spf::control::control_for(game_id) else { return Ok(None) };
    let Some((folder, mods)) = service(game_id)?.in_run() else { return Ok(None) };
    // Also for a game that has yet to open.
    let is_linked = spf::relink(&folder, &mods)?;
    if is_linked && control.is_running() { Ok(Some(control.reload()?)) } else { Ok(None) }
}

/// Whether switching this Mod changes nothing before the next start.
pub fn waits_for_start(game_id: &str, folder: &Path) -> bool {
    service(game_id).is_ok_and(|service| service.waits_for_start(folder))
}

/// The folders of the Mods in the running game, those that were switched off since among them. Nothing without it.
pub(crate) fn mods_in_game(game_id: &str) -> Option<Vec<PathBuf>> {
    let service = service(game_id).ok()?;
    service.is_in_game().then(|| service.in_run().map(|(_, mods)| mods)).flatten()
}

/// Something that has to end before the game may be closed.
pub(crate) fn unfinished(game_id: &str) -> bool {
    aurora::OPERATION.is_busy() || service(game_id).is_ok_and(|service| service.is_busy())
}

/// Closes the running game and takes its Mods out.
pub(crate) fn close(game_id: &str) -> Result<()> {
    let _operation = aurora::OPERATION.begin().with_context(|| t!("backend.pak.busy"))?;
    service(game_id)?.close()
}

/// How many Mods SPF could not load after the library changed, when it is another number than before.
pub static SPF_FAILURES: Topic<u64> = Topic::new();

/// Folders change their names when Mods are switched, so SPF is told where they are.
fn follow_library(change: &ModsChanged) {
    static WAITING: AtomicBool = AtomicBool::new(false);
    static FAILED: AtomicU64 = AtomicU64::new(0);
    let concerns = change.game_id == SILVER_PALACE && change.reason != ChangeReason::Preview;
    if !concerns || WAITING.swap(true, Ordering::AcqRel) {
        return;
    }
    task::detach("spf-library", || {
        WAITING.store(false, Ordering::Release);
        match reload(SILVER_PALACE) {
            Ok(reply) => {
                let failed = reply.map_or(0, |reply| reply.failed);
                if FAILED.swap(failed, Ordering::AcqRel) != failed && failed > 0 {
                    SPF_FAILURES.emit(failed);
                }
            }
            Err(error) => warn!("[SPF] The game still has the Mods as they were: {error:#}"),
        }
    });
}

/// Refuses a folder without packages for a game that loads nothing else. SPF also runs Mods that only have a manifest.
pub fn assert_packages(game_id: &str, folder: &Path) -> Result<()> {
    let is_mod = || files::has_packages(folder) || game_id == SILVER_PALACE && spf::manifest::is_used_by(folder);
    if is_pak_game(game_id) && !is_mod() {
        bail!(t!("backend.pak.packagesMissing"));
    }
    Ok(())
}

/// Takes the Mods of a run that ended with the manager closed out of the game, and moves the Mods of earlier versions
/// into the library.
pub fn initialize() {
    static FOLLOWING: LazyLock<Subscription> = LazyLock::new(|| MODS_CHANGED.listen(follow_library));
    LazyLock::force(&FOLLOWING);
    task::detach("pak-recovery", || {
        for service in [&*NEVERNESS_SERVICE, &*SILVER_PALACE_SERVICE] {
            if let Err(error) = service.recover() {
                warn!("[Pak] Mods of the last run are still in the game: {error:#}");
            }
        }
        if let Err(error) = migrate_neverness() {
            warn!("[Pak] Moving the older Pak Mods is left for the next start: {error:#}");
        }
    });
}

/// Once: the Pak Mods of earlier versions move out of the game's folder into the library.
fn migrate_neverness() -> Result<()> {
    use neverness::{migration, paths as client};
    let Some(game) = settings::game(NEVERNESS).filter(|game| !game.flag("pakMigrated", false)) else { return Ok(()) };
    let found = client::describe(Path::new(&game.text("gamePath")));
    let target = loaders::loader_mods_root(NEVERNESS, "pak");
    let sources = migration::legacy_folders(&game, found.as_ref(), &paths::data_root().join("NEMI"));
    if !sources.is_empty() && !running_programs::running_programs(&[client::PROCESS])?.is_empty() {
        return Ok(());
    }
    let moved = |from: &Path, to: &Path| {
        if let Err(error) = store::move_owner(from, to) {
            warn!("[Pak] {}: {error:#}", to.display());
        }
    };
    libraries::settled();
    let folder_of = |name: &str| Ok(shelves::new_root(&target, &catalog::display_name(name, NEVERNESS), None)?);
    let count = migration::migrate_mods(&sources, folder_of, moved)?;
    if let Some(client) = &found {
        migration::remove_legacy_plugin(&client.win64);
    }
    // The enabled ones were in the game, so this is not over before its folder is known.
    settings::update_game(NEVERNESS, |game| game.set("pakMigrated", found.is_some()))?;
    if count > 0 {
        info!("[Pak] {count} Neverness to Everness Mods moved into {}", target.display());
    }
    Ok(())
}
