//! Follows the exported folder of a part and hands what is saved there to the running game.
//!
//! The first save makes a version of the folder and takes it into use; every later one writes the
//! changed files into that version. The folder itself stays the author's.

use std::{
    collections::BTreeMap,
    fs,
    sync::{Arc, Mutex, PoisonError, mpsc},
    time::{Duration, UNIX_EPOCH},
};

use notify::{RecommendedWatcher, RecursiveMode, Watcher as _};

use super::{
    files::{self, Identity, WalkOptions},
    layout::{self, ModName},
    runtime, service, sets,
};
use crate::{prelude::*, system};

/// Programs write a picture in several steps. This long nothing may have happened.
const STILL: Duration = Duration::from_millis(700);

/// How the folder that is followed is doing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LiveEdit {
    pub folder: PathBuf,
    pub title: String,
    /// The versions the folder became, once something was saved.
    pub versions: Vec<ModName>,
    /// How often something was taken over.
    pub updates: usize,
    pub error: Option<String>,
}

pub static LIVE_EDIT_CHANGED: Topic<Option<LiveEdit>> = Topic::new();

struct Session {
    state: Arc<Mutex<LiveEdit>>,
    stop: CancelToken,
    _watcher: RecommendedWatcher,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

static SESSION: Mutex<Option<Session>> = Mutex::new(None);

/// A file's size and time, by its place in the folder.
type Stamps = BTreeMap<String, (u64, u128)>;

fn stamps(folder: &Path) -> Stamps {
    let files = files::walk(folder, WalkOptions::names(), None).unwrap_or_default().files;
    let wanted = files.into_iter().filter(|file| files::is_resource(&file.extension) || file.name == files::RESOURCE_MANIFEST);
    let stamp = |path: &Path| {
        let data = fs::metadata(path).ok()?;
        Some((data.len(), data.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_nanos()))
    };
    wanted.filter_map(|file| Some((files::slashed(&file.relative), stamp(&file.path)?))).collect()
}

/// The folder that is followed now.
pub fn current() -> Option<LiveEdit> {
    let session = SESSION.lock().unwrap_or_else(PoisonError::into_inner);
    session.as_ref().map(|session| session.state.lock().unwrap_or_else(PoisonError::into_inner).clone())
}

/// Follows a folder from now on, in place of another one.
pub fn start(folder: &Path, title: &str) -> Result<()> {
    let folder = paths::resolve(folder);
    ensure!(folder.is_dir(), t!("desktop.ark.export.noFolder"));
    let before = stamps(&folder);
    ensure!(!before.is_empty(), t!("desktop.ark.export.nothing"));
    let (signal, changes) = mpsc::sync_channel(1);
    let mut watcher = notify::recommended_watcher(move |_| {
        let _ = signal.try_send(());
    })?;
    watcher.watch(&folder, RecursiveMode::Recursive)?;
    let state = LiveEdit { folder: folder.clone(), title: title.to_owned(), ..Default::default() };
    let state = Arc::new(Mutex::new(state));
    let stop = CancelToken::new();
    let (own, ended) = (state.clone(), stop.clone());
    *SESSION.lock().unwrap_or_else(PoisonError::into_inner) = Some(Session { state, stop, _watcher: watcher });
    task::detach("arknights-live-edit", move || follow(&folder, before, &changes, &own, &ended));
    LIVE_EDIT_CHANGED.emit(current());
    Ok(())
}

/// Lets go of the folder. The version stays as it is.
pub fn stop() {
    *SESSION.lock().unwrap_or_else(PoisonError::into_inner) = None;
    LIVE_EDIT_CHANGED.emit(None);
}

fn follow(
    folder: &Path,
    mut before: Stamps,
    changes: &mpsc::Receiver<()>,
    state: &Mutex<LiveEdit>,
    stop: &CancelToken,
) {
    loop {
        match changes.recv_timeout(Duration::from_secs(1)) {
            Ok(()) => {}
            Err(mpsc::RecvTimeoutError::Timeout) if !stop.is_canceled() => continue,
            Err(_) => return,
        }
        while changes.recv_timeout(STILL).is_ok() {}
        if stop.is_canceled() {
            return;
        }
        let now = stamps(folder);
        let changed: Vec<String> =
            now.iter().filter(|(file, stamp)| before.get(*file) != Some(stamp)).map(|(file, _)| file.clone()).collect();
        if changed.is_empty() {
            before = now;
            continue;
        }
        let versions = state.lock().unwrap_or_else(PoisonError::into_inner).versions.clone();
        let result = if versions.is_empty() { begin(folder, state) } else { update(folder, &changed, &versions) };
        // What could not be taken over is tried again with the next save.
        if result.is_ok() {
            before = now;
        }
        {
            let mut state = state.lock().unwrap_or_else(PoisonError::into_inner);
            state.updates += usize::from(result.is_ok());
            state.error = result.err().map(|error| error.to_string());
        }
        if !stop.is_canceled() {
            LIVE_EDIT_CHANGED.emit(current());
        }
    }
}

/// Makes a version of the folder and takes it into use.
fn begin(folder: &Path, state: &Mutex<LiveEdit>) -> Result<()> {
    service::ready()?;
    let library = service::paths().library;
    let title = state.lock().unwrap_or_else(PoisonError::into_inner).title.clone();
    let name = super::placement::safe_name(&title, "编辑");
    let incoming = library.join(layout::INCOMING).join("edit").join(format!("{}{name}", layout::PREFIX));
    if incoming.exists() {
        fs::remove_dir_all(&incoming)?;
    }
    system::files::copy_directory_recursive(folder, &incoming)?;
    let imported = service::prepare_imported_mod(&incoming, false)?;
    let versions = service::describe_versions(&imported.installed);
    ensure!(!versions.is_empty(), t!("arknights.errors.noResources"));
    state.lock().unwrap_or_else(PoisonError::into_inner).versions.clone_from(&versions);
    let done = sets::switch(versions, Vec::new())?;
    done.reload_error.map_or(Ok(()), |error| Err(Error::msg(error)))
}

/// What each changed file of the folder replaces in the game. Files of two bundles can have the same
/// name. One that nothing is written down about has its name and no bundle.
fn replaced(folder: &Path, changed: &[String]) -> Vec<Identity> {
    let known = files::inspect(folder).map(|found| found.identities).unwrap_or_default();
    let identity = |file: &String| {
        let path = files::join(folder, file);
        let own = known.iter().find(|own| paths::same(&own.path, &path)).cloned();
        own.unwrap_or_else(|| Identity { target: files::file_name(&path), path, ..Identity::default() })
    };
    changed.iter().map(identity).collect()
}

/// Filing moves files into other folders, and a version has the files of one part only.
fn is_same(saved: &Identity, own: &Identity) -> bool {
    let is_bundle = saved.bundle == own.bundle || saved.bundle.is_empty() || own.bundle.is_empty();
    is_bundle && saved.target.eq_ignore_ascii_case(&own.target)
}

/// Writes the changed files into the versions that have them and gives these to the game.
fn update(folder: &Path, changed: &[String], versions: &[ModName]) -> Result<()> {
    let saved = replaced(folder, changed);
    let mut touched = Vec::new();
    for version in versions {
        let own = service::resolve_mod(&version.character_name, &version.mod_name)?;
        let mut is_touched = false;
        for file in &files::assert_loadable(&own, None)?.identities {
            let Some(source) = saved.iter().find(|saved| is_same(saved, file)) else { continue };
            let beside = file.path.with_extension("new");
            fs::copy(&source.path, &beside)?;
            files::rename_directory(&beside, &file.path)?;
            is_touched = true;
        }
        if is_touched {
            touched.push(version);
        }
    }
    if runtime::is_running() {
        for version in touched {
            service::reload_mod(version)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_of_the_same_name_go_to_their_own_bundle() {
        let folder = tempfile::tempdir().unwrap();
        let root = paths::resolve(folder.path());
        let (one, two) = ("skinpack/char_2_a.ab", "chararts/char_2_a.ab");
        let rows = [("one/build_a.png", one), ("two/build_a.png", two)].map(|(file, bundle)| {
            fs::create_dir_all(files::join(&root, file).parent().unwrap()).unwrap();
            fs::write(files::join(&root, file), file).unwrap();
            json!({ "file": file, "target": "build_a.png", "bundle": bundle })
        });
        let manifest = json!({ "schemaVersion": 1, "resources": rows });
        fs::write(root.join(files::RESOURCE_MANIFEST), manifest.to_string()).unwrap();
        fs::write(root.join("loose.png"), "").unwrap();
        let own = |bundle: &str, target: &str| Identity { bundle: bundle.into(), target: target.into(), ..Identity::default() };
        let saved = replaced(&root, &["two/build_a.png".into(), "loose.png".into()]);
        assert!(is_same(&saved[0], &own(two, "build_a.png")) && !is_same(&saved[0], &own(one, "build_a.png")));
        assert!(is_same(&saved[1], &own(one, "Loose.png")) && !is_same(&saved[1], &own(one, "build_a.png")));
    }
}
