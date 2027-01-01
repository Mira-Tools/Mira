//! The Pak loader of a game. Mods stay in the library; a launch links the enabled ones into the game, starts Aurora,
//! and the end of the run takes them out again.

use std::{
    collections::HashSet,
    fs,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use super::{
    Check, aurora,
    deployment::{DeployedMod, Deployment, TARGET_TAKEN},
    files,
    foreign::{self, ForeignMod},
    session::{INTERVAL, Programs, Run},
};
use crate::{
    characters::{
        inventory::without_disabled_prefix,
        shelves::{self, Item},
    },
    games::definitions::DISABLED_PREFIX,
    prelude::*,
    support::task::{CancelToken, Solo, detach},
};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PakStatus {
    pub game_id: String,
    pub client: PakClient,
    pub loader: PakLoader,
    pub mods: PakMods,
    pub session: PakSession,
    pub checks: Vec<Check>,
    /// The names of Mods in the game's folder that are not the manager's.
    pub foreign: Vec<String>,
}

/// The game on disk.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PakClient {
    pub found: bool,
    pub root: PathBuf,
    /// `cn`, `global`, `tw`, `bilibili`, or empty when nothing tells.
    pub region: String,
    pub version: String,
    pub paks: PathBuf,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PakLoader {
    pub found: bool,
    pub path: PathBuf,
    /// The user picked it.
    pub custom: bool,
    pub managed: bool,
    pub version: Option<String>,
    pub latest: Option<String>,
    pub update_available: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PakMods {
    pub root: PathBuf,
    pub total: usize,
    pub enabled: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PakSession {
    pub running: bool,
    /// How many files are in the game's folder.
    pub deployed: usize,
}

/// What a game's service asks of the rest of the manager and of the system.
pub(super) trait Host: Send + Sync {
    fn client(&self) -> PakClient;
    /// The loader the user picked, or the one that was found, and which of the two it is.
    fn loader(&self) -> (Option<PathBuf>, bool);
    fn mods_root(&self) -> PathBuf;
    fn hidden(&self) -> Box<dyn Fn(&str) -> bool + '_>;
    /// Which of the programs run, in lower case.
    fn running(&self, names: &[&str]) -> Result<HashSet<String>>;
    /// Readies the loader for the game and returns the words to start it with.
    fn prepare(&self, client: &PakClient) -> Result<Vec<String>>;
    fn start(&self, loader: &Path, args: &[String]) -> Result<()>;
    /// Decides where the Mods go in the order of loading.
    fn arrange(&self, _client: &PakClient, _mods: &mut [DeployedMod]) {}
    /// Readies what goes into the game beside the packages, before the loader starts. `folder` holds the manager's own
    /// and `mods` are the folders of the enabled Mods. The answer is what to tell the user.
    fn attach(&self, _folder: &Path, _mods: &[PathBuf]) -> Option<String> {
        None
    }
    /// Takes that out again.
    fn detach(&self, _folder: &Path) {}
    /// The official launcher may need a separate Start action after the loader opens it.
    fn start_game(&self, _client: &PakClient, _cancel: CancelToken) {}
    /// Asks the windows of the game to close, as their X does.
    fn close(&self, _game: &str) -> Result<()> {
        Ok(())
    }
    fn wait(&self, time: Duration) {
        std::thread::sleep(time);
    }
    /// The pages should look again.
    fn changed(&self) {}
}

pub(super) struct Service {
    game_id: &'static str,
    /// The game's program and those of its launcher.
    process: &'static str,
    launchers: &'static [&'static str],
    host: Box<dyn Host>,
    deployment: Deployment,
    /// Held while files go into the game or come out of it.
    files: Mutex<()>,
    /// An operation of the user's; a second one is refused.
    operation: Solo,
    session: Mutex<Option<CancelToken>>,
    /// The game was closed to be started again, so a launcher that is still open is left of that run.
    starts_again: AtomicBool,
}

fn failure(key: &str) -> Error {
    Error::msg(if key == "loaderMissing" { t!("desktop.packages.missingAurora") } else { t!(format!("backend.pak.{key}")) })
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn folders(folder: &Path) -> impl Iterator<Item = String> + use<> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let folders = entries.filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()));
    let names = folders.map(|entry| entry.file_name().to_string_lossy().into_owned());
    names.filter(|name| !name.starts_with('.'))
}

impl Service {
    pub fn new(
        game_id: &'static str,
        process: &'static str,
        launchers: &'static [&'static str],
        deployment: Deployment,
        host: Box<dyn Host>,
    ) -> Arc<Self> {
        Arc::new(Self {
            game_id,
            process,
            launchers,
            host,
            deployment,
            files: Mutex::default(),
            operation: Solo::new(),
            session: Mutex::default(),
            starts_again: AtomicBool::new(false),
        })
    }

    /// All Mods of the library and whether each is enabled, those without packages among them.
    pub fn mods(&self) -> Vec<(DeployedMod, bool)> {
        let hidden = self.host.hidden();
        let items = shelves::items(&self.host.mods_root()).unwrap_or_default();
        let of_character = |Item { name: character, root: folder, .. }: Item| {
            let hidden = hidden(&character);
            folders(&folder).map(move |entry| {
                let name = without_disabled_prefix(&entry).to_owned();
                let enabled = !hidden && !entry.starts_with(DISABLED_PREFIX);
                (DeployedMod { character: character.clone(), path: folder.join(&entry), name, lift: 0 }, enabled)
            })
        };
        items.into_iter().flat_map(of_character).collect()
    }

    pub fn enabled(&self) -> Vec<DeployedMod> {
        self.mods().into_iter().filter(|(_, enabled)| *enabled).map(|(item, _)| item).collect()
    }

    pub fn enabled_folders(&self) -> Vec<PathBuf> {
        self.enabled().into_iter().map(|item| item.path).collect()
    }

    /// The folder of the run that is under way and the Mods in it, wherever they are in the library now. Packages stay
    /// in the game until it ends, and new ones need another start; a Mod without any comes and goes as it is switched.
    pub fn in_run(&self) -> Option<(PathBuf, Vec<PathBuf>)> {
        let record = self.deployment.read()?;
        let place = |path: PathBuf| {
            let name = path.file_name()?.to_string_lossy().into_owned();
            let off = path.with_file_name(format!("{DISABLED_PREFIX}{name}"));
            [path, off].into_iter().find(|path| path.is_dir())
        };
        let mut mods: Vec<_> = record.mods.into_iter().filter_map(place).collect();
        mods.extend(self.enabled_folders().into_iter().filter(|folder| !files::has_packages(folder)));
        Some((record.target.parent()?.to_path_buf(), mods))
    }

    /// Whether switching this Mod changes nothing before the next start.
    pub fn waits_for_start(&self, folder: &Path) -> bool {
        self.deployment.read().is_some() && files::has_packages(folder) && self.game_running().unwrap_or(false)
    }

    fn game_running(&self) -> Result<bool> {
        Ok(!self.host.running(&[self.process])?.is_empty())
    }

    pub fn loader(&self) -> PakLoader {
        let (file, custom) = self.host.loader();
        let path = file.unwrap_or_default();
        let found = path.is_file();
        let managed = found && paths::same(&path, aurora::managed());
        let version = aurora::version(&path);
        let latest = crate::install::external::AURORA.latest();
        let update_available = latest.as_ref().zip(version.as_ref())
            .is_some_and(|(latest, installed)| crate::install::external::newer(latest, installed));
        PakLoader { found, path, custom, managed, version, latest, update_available }
    }

    pub fn status(&self) -> PakStatus {
        let client = self.host.client();
        let loader = self.loader();
        let mut mods = PakMods { root: self.host.mods_root(), ..Default::default() };
        for item in shelves::items(&mods.root).unwrap_or_default() {
            for entry in folders(&item.root) {
                mods.total += 1;
                mods.enabled += usize::from(!entry.starts_with(DISABLED_PREFIX));
            }
        }
        let check = |id: &str, ok: bool, ready: &Path| Check {
            id: id.into(),
            title: t!(format!("backend.pak.{id}Title")),
            ok,
            message: if ok { ready.display().to_string() } else { failure(&format!("{id}Missing")).to_string() },
        };
        PakStatus {
            game_id: self.game_id.into(),
            checks: vec![check("client", client.found, &client.root), check("loader", loader.found, &loader.path)],
            foreign: self.foreign().into_iter().map(|item| item.name).collect(),
            client,
            loader,
            mods,
            session: PakSession {
                running: self.game_running().unwrap_or(false),
                deployed: self.deployment.read().map_or(0, |record| record.files),
            },
        }
    }

    /// Runs an operation of the user's, one at a time.
    fn locked<T>(&self, action: impl FnOnce() -> Result<T>) -> Result<T> {
        let operation = self.operation.begin().ok_or_else(|| failure("busy"))?;
        let result = action();
        drop(operation);
        self.host.changed();
        result
    }

    fn clear(&self) -> Result<usize> {
        let _files = lock(&self.files);
        self.take_out()
    }

    /// With the lock of the files held.
    fn take_out(&self) -> Result<usize> {
        if let Some(folder) = self.deployment.read().as_ref().and_then(|record| record.target.parent()) {
            self.host.detach(folder);
        }
        self.deployment.clear()
    }

    /// A loader without a window has nobody else to say that it gave up: it ended, and no launcher had opened by
    /// then. One that is still at work after the wait may be asking about an update, and is left to it.
    fn wait_for_launcher(&self, loader: &str) -> Result<()> {
        const STEP: Duration = Duration::from_millis(500);
        let own: Vec<&str> = std::iter::once(self.process).chain(self.launchers.iter().copied()).collect();
        let all: Vec<&str> = own.iter().copied().chain([loader]).collect();
        let mut seen = false;
        for elapsed in (0..90).map(|step| STEP * step) {
            let names = self.host.running(&all).ok();
            if names.as_ref().is_some_and(|names| own.iter().any(|name| names.contains(&name.to_lowercase()))) {
                return Ok(());
            }
            // A listing that failed says nothing.
            let running = names.is_none_or(|names| names.contains(&loader.to_lowercase()));
            if !running && (seen || elapsed >= Duration::from_secs(5)) {
                bail!(t!("backend.pak.loaderGaveUp", name = loader));
            }
            seen |= running;
            self.host.wait(STEP);
        }
        Ok(())
    }

    /// The answer is what to say about what was left out.
    fn deploy_and_start(&self, client: &PakClient, loader: &Path) -> Result<Vec<String>> {
        let args = self.host.prepare(client)?;
        let enabled = self.enabled();
        let folders: Vec<_> = enabled.iter().map(|item| item.path.clone()).collect();
        let mut mods: Vec<_> = enabled.into_iter().filter(|item| files::has_packages(&item.path)).collect();
        self.host.arrange(client, &mut mods);
        let result = (|| {
            let deployed = {
                let _files = lock(&self.files);
                self.deployment.deploy(&client.paks, &mods).map_err(|error| match error_code(&error) {
                    Some(TARGET_TAKEN) => Error::msg(t!("backend.pak.targetTaken", path = error)),
                    _ => error,
                })?
            };
            let folder = self.deployment.read().and_then(|record| Some(record.target.parent()?.to_path_buf()));
            let note = folder.and_then(|folder| self.host.attach(&folder, &folders));
            let start = self.host.start(loader, &args);
            start.map_err(|error| Error::msg(t!("backend.pak.loaderFailed", reason = format!("{error:#}"))))?;
            self.wait_for_launcher(&loader.file_name().unwrap_or_default().to_string_lossy())?;
            let skipped = deployed.skipped;
            let incomplete = (!skipped.is_empty()).then(|| t!("backend.pak.incomplete", names = skipped.join("、")));
            Ok(incomplete.into_iter().chain(note).collect())
        })();
        if result.is_err()
            && let Err(error) = self.clear()
        {
            warn!("[Pak] {}: Mods are still in the game: {error:#}", self.game_id);
        }
        result
    }

    /// Starts the game with the enabled Mods. The answer is what to say about Mods that were left out.
    pub fn launch(self: &Arc<Self>) -> Result<Option<String>> {
        self.locked(|| {
            let client = self.host.client();
            ensure!(client.found, failure("clientMissing"));
            let loader = self.host.loader().0.filter(|file| file.is_file()).ok_or_else(|| failure("loaderMissing"))?;
            ensure!(!self.game_running()?, failure("gameRunning"));
            self.stop();
            // Leave a launcher the player already had open alone.
            let fresh = self.starts_again.swap(false, Ordering::SeqCst)
                || self.host.running(self.launchers).is_ok_and(|running| running.is_empty());
            let notes = self.deploy_and_start(&client, &loader)?;
            let cancel = self.follow(false);
            if fresh {
                self.host.start_game(&client, cancel);
            }
            Ok((!notes.is_empty()).then(|| notes.join("\n")))
        })
    }

    /// Stops following a run. The files stay in the game.
    pub fn stop(&self) {
        if let Some(token) = lock(&self.session).take() {
            token.cancel();
        }
    }

    /// Follows a run and takes the Mods out at its end. `seen` for a game that already runs.
    fn follow(self: &Arc<Self>, seen: bool) -> CancelToken {
        self.stop();
        let token = CancelToken::new();
        *lock(&self.session) = Some(token.clone());
        let service = self.clone();
        let watch = token.clone();
        detach("pak-session", move || service.watch(&watch, seen));
        token
    }

    fn watch(&self, token: &CancelToken, seen: bool) {
        let mut run = Run::new(seen, Instant::now());
        while token.sleep(INTERVAL) {
            let loader = self.host.loader().0.and_then(|file| Some(file.file_name()?.to_string_lossy().into_owned()));
            let programs = Programs::new(self.process, self.launchers, loader.as_deref().unwrap_or(aurora::EXECUTABLE));
            let look = run.look(self.host.running(&programs.all()).ok().as_ref(), &programs, Instant::now());
            if look.changed {
                self.host.changed();
            }
            // A file may still be held for a moment. Tried again with the next look.
            if look.over && self.finish(token) {
                self.host.changed();
                return;
            }
        }
    }

    fn finish(&self, token: &CancelToken) -> bool {
        let _files = lock(&self.files);
        // Another launch may have put its own files in while this one waited.
        if token.is_canceled() {
            return true;
        }
        if self.take_out().is_err() {
            return false;
        }
        lock(&self.session).take();
        true
    }

    /// At start-up: an earlier run that ended with the manager closed is cleaned up, one still going is followed
    /// again.
    pub fn recover(self: &Arc<Self>) -> Result<()> {
        if self.deployment.read().is_none() || lock(&self.session).is_some() {
            return Ok(());
        }
        if self.game_running()? {
            self.follow(true);
        } else {
            self.clear()?;
        }
        self.host.changed();
        Ok(())
    }

    pub fn client(&self) -> PakClient {
        self.host.client()
    }

    /// Mods in the game's folder that are not the manager's.
    pub fn foreign(&self) -> Vec<ForeignMod> {
        let paks = self.host.client().paks;
        if paks.as_os_str().is_empty() { Vec::new() } else { foreign::find(&paks, self.deployment.folder_name()) }
    }

    /// Runs an operation on the game's folder that has to wait until the game is closed.
    pub fn while_closed<T>(&self, action: impl FnOnce() -> Result<T>) -> Result<T> {
        self.locked(|| {
            ensure!(!self.game_running()?, failure("gameRunning"));
            action()
        })
    }

    /// The game runs with what was put into it.
    pub fn is_in_game(&self) -> bool {
        self.deployment.read().is_some() && self.game_running().unwrap_or(false)
    }

    pub fn is_busy(&self) -> bool {
        self.operation.is_busy()
    }

    /// Whether the program ended in time.
    fn wait_for_end(&self, name: &str, limit: Duration) -> bool {
        const STEP: Duration = Duration::from_millis(500);
        for _ in 0..limit.as_millis() / STEP.as_millis() {
            if self.host.running(&[name]).is_ok_and(|running| running.is_empty()) {
                return true;
            }
            self.host.wait(STEP);
        }
        false
    }

    /// Closes the game as the player would and takes its Mods out, so that it can be started again at once.
    pub fn close(&self) -> Result<()> {
        self.locked(|| {
            self.host.close(self.process)?;
            // It may ask the player first, and it saves.
            ensure!(self.wait_for_end(self.process, Duration::from_secs(90)), t!("desktop.restart.stillOpen"));
            // The loader goes with the game. It would load the Mods into the next start as well.
            if let Some(loader) = self.host.loader().0.as_deref().and_then(Path::file_name) {
                let gone = self.wait_for_end(&loader.to_string_lossy(), Duration::from_secs(30));
                ensure!(gone, t!("backend.pak.auroraRunning"));
            }
            self.stop();
            // A file may still be held for a moment.
            let mut left = self.clear();
            for _ in 0..20 {
                if left.is_ok() {
                    break;
                }
                self.host.wait(Duration::from_millis(500));
                left = self.clear();
            }
            left?;
            self.starts_again.store(true, Ordering::SeqCst);
            Ok(())
        })
    }

    /// Takes everything out of the game now.
    pub fn restore(&self) -> Result<PakStatus> {
        self.locked(|| {
            ensure!(!self.game_running()?, failure("gameRunning"));
            self.stop();
            self.clear()?;
            Ok(self.status())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::test_files::{list, write};

    #[derive(Default)]
    struct State {
        running: Mutex<HashSet<String>>,
        started: Mutex<Vec<String>>,
        opening: Mutex<Option<CancelToken>>,
        refuse: AtomicBool,
        /// Programs end with the first wait.
        ends: AtomicBool,
        /// The game ends when its window is closed.
        closes: AtomicBool,
        attached: Mutex<Vec<String>>,
    }

    struct Fixture(PathBuf, Arc<State>);

    impl Host for Fixture {
        fn client(&self) -> PakClient {
            PakClient { found: true, root: self.0.join("game"), paks: self.0.join(r"game\Paks"), ..Default::default() }
        }
        fn loader(&self) -> (Option<PathBuf>, bool) {
            (Some(self.0.join(r"loader\Loader.exe")), false)
        }
        fn mods_root(&self) -> PathBuf {
            self.0.join("lib")
        }
        fn hidden(&self) -> Box<dyn Fn(&str) -> bool + '_> {
            Box::new(|character| character == "隐藏")
        }
        fn running(&self, names: &[&str]) -> Result<HashSet<String>> {
            let running = lock(&self.1.running);
            Ok(names.iter().map(|name| name.to_lowercase()).filter(|name| running.contains(name)).collect())
        }
        fn prepare(&self, _client: &PakClient) -> Result<Vec<String>> {
            Ok(vec!["--quick-start".into()])
        }
        fn start(&self, _loader: &Path, args: &[String]) -> Result<()> {
            ensure!(!self.1.refuse.load(Ordering::SeqCst), "denied");
            lock(&self.1.started).extend_from_slice(args);
            if !self.1.ends.load(Ordering::SeqCst) {
                lock(&self.1.running).insert("launcher.exe".into());
            }
            Ok(())
        }
        fn attach(&self, folder: &Path, mods: &[PathBuf]) -> Option<String> {
            assert!(folder.ends_with("MOD"));
            *lock(&self.1.attached) = names(mods);
            Some("note".into())
        }
        fn detach(&self, folder: &Path) {
            assert!(folder.ends_with("MOD"));
            lock(&self.1.attached).clear();
        }
        fn start_game(&self, _client: &PakClient, cancel: CancelToken) {
            *lock(&self.1.opening) = Some(cancel);
        }
        fn close(&self, game: &str) -> Result<()> {
            if self.1.closes.load(Ordering::SeqCst) {
                lock(&self.1.running).remove(&game.to_lowercase());
            }
            Ok(())
        }
        fn wait(&self, _time: Duration) {
            if self.1.ends.load(Ordering::SeqCst) {
                lock(&self.1.running).clear();
            }
        }
    }

    fn names(mods: &[PathBuf]) -> Vec<String> {
        mods.iter().map(|path| path.file_name().unwrap().to_string_lossy().into_owned()).collect()
    }

    fn fixture() -> (tempfile::TempDir, Arc<State>, Arc<Service>) {
        let folder = tempfile::tempdir().unwrap();
        for file in [
            "game/Paks/base.pak",
            "loader/Loader.exe",
            "lib/甲/开着/a_P.pak",
            "lib/甲/DISABLED_关着/b_P.pak",
            "lib/隐藏/c/c_P.pak",
        ] {
            write(folder.path(), file, "");
        }
        let state = Arc::new(State::default());
        lock(&state.running).insert("launcher.exe".into());
        let deployment = Deployment::new(folder.path().join("state"), &["MOD", "QAQR"]);
        let host = Box::new(Fixture(folder.path().to_path_buf(), state.clone()));
        let service = Service::new("neverness-to-everness", "Game.exe", &["Launcher.exe"], deployment, host);
        (folder, state, service)
    }

    #[test]
    fn a_launch_puts_in_the_enabled_mods_of_visible_characters_only() {
        let (folder, state, service) = fixture();
        assert_eq!(service.launch().unwrap().as_deref(), Some("note"));
        assert_eq!(list(&folder.path().join("game/Paks/MOD/QAQR")), ["甲 - 开着", "甲 - 开着/a_P.pak"]);
        assert_eq!(*lock(&state.started), ["--quick-start"]);
        let status = service.status();
        assert_eq!((status.mods.total, status.mods.enabled, status.session.deployed), (3, 2, 1));
        assert_eq!(service.restore().unwrap().session.deployed, 0);
        assert!(!folder.path().join("game/Paks/MOD").exists());
    }

    #[test]
    fn a_run_keeps_the_packages_it_started_with_while_the_rest_is_switched() {
        let (folder, state, service) = fixture();
        write(folder.path(), "lib/甲/开关/mod.ini", "");
        service.launch().unwrap();
        assert_eq!(*lock(&state.attached), ["开关", "开着"]);
        lock(&state.running).insert("game.exe".into());
        let library = folder.path().join("lib/甲");
        for (from, to) in [("开着", "DISABLED_开着"), ("DISABLED_关着", "关着"), ("开关", "DISABLED_开关")] {
            fs::rename(library.join(from), library.join(to)).unwrap();
        }
        let (place, mods) = service.in_run().unwrap();
        assert!(place.ends_with(r"Paks\MOD"));
        assert_eq!(names(&mods), ["DISABLED_开着"]);
        assert!(service.waits_for_start(&library.join("关着")) && !service.waits_for_start(&library.join("DISABLED_开关")));
        service.stop();
        lock(&state.running).clear();
        service.recover().unwrap();
        assert!(lock(&state.attached).is_empty() && service.in_run().is_none());
    }

    #[test]
    fn only_a_new_launcher_gets_start_and_restoring_mods_cancels_it() {
        let (_folder, state, service) = fixture();
        service.launch().unwrap();
        assert!(lock(&state.opening).is_none());
        service.restore().unwrap();

        lock(&state.running).clear();
        service.launch().unwrap();
        let pending = lock(&state.opening).take().unwrap();
        assert!(!pending.is_canceled());
        service.restore().unwrap();
        assert!(pending.is_canceled());
    }

    #[test]
    fn a_game_that_was_closed_to_start_again_gets_its_mods_anew_and_start_pressed() {
        let (folder, state, service) = fixture();
        service.launch().unwrap();
        lock(&state.running).insert("game.exe".into());
        assert!(service.is_in_game());
        assert_eq!(service.close().unwrap_err().to_string(), t!("desktop.restart.stillOpen"));
        assert!(service.is_in_game());

        state.closes.store(true, Ordering::SeqCst);
        service.close().unwrap();
        assert!(!folder.path().join("game/Paks/MOD").exists());
        // The launcher is still there, but it is this run's own.
        let library = folder.path().join("lib/甲");
        fs::rename(library.join("DISABLED_关着"), library.join("关着")).unwrap();
        service.launch().unwrap();
        assert!(lock(&state.opening).take().is_some());
        assert_eq!(service.status().session.deployed, 2);
        service.restore().unwrap();
        service.launch().unwrap();
        assert!(lock(&state.opening).is_none());
    }

    #[test]
    fn a_loader_that_fails_or_gives_up_leaves_the_game_as_it_was() {
        let (folder, state, service) = fixture();
        state.refuse.store(true, Ordering::SeqCst);
        assert!(service.launch().unwrap_err().to_string().contains("denied"));
        assert_eq!(list(&folder.path().join("game/Paks")), ["base.pak"]);

        state.refuse.store(false, Ordering::SeqCst);
        state.ends.store(true, Ordering::SeqCst);
        *lock(&state.running) = HashSet::from(["loader.exe".into()]);
        assert!(service.launch().unwrap_err().to_string().contains("Loader.exe"));
        assert_eq!(list(&folder.path().join("game/Paks")), ["base.pak"]);
    }

    #[test]
    fn nothing_is_touched_while_the_game_runs_and_an_interrupted_run_is_taken_up_again() {
        let (folder, state, service) = fixture();
        service.launch().unwrap();
        lock(&state.running).insert("game.exe".into());
        assert!(service.launch().is_err() && service.restore().is_err());
        service.stop();
        service.recover().unwrap();
        assert!(folder.path().join("game/Paks/MOD/QAQR").exists());
        service.stop();
        lock(&state.running).clear();
        service.recover().unwrap();
        assert!(!folder.path().join("game/Paks/MOD").exists());
    }
}
