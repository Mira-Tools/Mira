//! A folder the user chose for downloads. What is new in it is offered for import once.
//!
//! Nothing in the folder is moved or deleted. It is only looked at while Arknights is the current
//! game.

use std::{
    collections::HashMap,
    fs,
    os::windows::fs::OpenOptionsExt as _,
    sync::{Mutex, PoisonError, mpsc},
    time::{Duration, Instant, UNIX_EPOCH},
};

use notify::{RecommendedWatcher, RecursiveMode, Watcher as _};

use super::{GAME, files, import_pc};
use crate::{games::settings, prelude::*};

/// New files that are complete, in one group when they came together.
pub static FILES_FOUND: Topic<Vec<PathBuf>> = Topic::new();
/// Another folder was chosen, or none.
pub static FOLDER_CHANGED: Topic<Option<PathBuf>> = Topic::new();

/// The choice, among the settings of the game.
const FIELD: &str = "arknightsWatchFolder";
/// What was offered before.
const SEEN: &str = "arknights-watch-seen";
const MOST_SEEN: usize = 500;
/// A file is complete once it did not change for this long.
const STILL: Duration = Duration::from_secs(4);
/// Complete files wait this long for others that are still growing.
const TOGETHER: Duration = Duration::from_secs(25);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Choice {
    path: String,
    /// When it was chosen. What is older is not offered.
    since: u64,
}

/// A file as it is recognised again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Seen {
    name: String,
    size: u64,
    /// When it was changed last, in milliseconds.
    time: u64,
}

fn choice() -> Option<Choice> {
    let choice: Choice = settings::game(GAME)?.get(FIELD);
    (!choice.path.trim().is_empty()).then_some(choice)
}

/// The folder that is watched.
pub fn folder() -> Option<PathBuf> {
    choice().map(|choice| paths::resolve(choice.path))
}

/// Watches another folder, or none. What lies in it already is not offered.
pub fn choose(folder: Option<&Path>) -> Result<()> {
    let saved = folder.map(|folder| Choice { path: folder.to_string_lossy().into_owned(), since: now() });
    settings::update_game(GAME, |game| match &saved {
        Some(choice) => game.set(FIELD, choice),
        None => game.unset(FIELD),
    })?;
    follow_game();
    FOLDER_CHANGED.emit(self::folder());
    Ok(())
}

fn now() -> u64 {
    UNIX_EPOCH.elapsed().map_or(0, |time| time.as_millis() as u64)
}

/// The watch that runs. Dropping it ends it.
struct Watch {
    choice: Choice,
    stop: CancelToken,
    _watcher: RecommendedWatcher,
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

static WATCH: Mutex<Option<Watch>> = Mutex::new(None);

/// Begins or ends the watch, as the current game and the choice ask for.
pub fn follow_game() {
    let wanted = (settings::active_game_id() == GAME).then(choice).flatten();
    let mut watch = WATCH.lock().unwrap_or_else(PoisonError::into_inner);
    if watch.as_ref().map(|watch| &watch.choice) == wanted.as_ref() {
        return;
    }
    *watch = None;
    if let Some(choice) = wanted {
        match start(choice) {
            Ok(started) => *watch = Some(started),
            // A drive that is not there. The next switch of games tries again.
            Err(error) => warn!("the folder for downloads is not watched: {error:#}"),
        }
    }
}

/// Ends the watch, with the program.
pub fn stop() {
    *WATCH.lock().unwrap_or_else(PoisonError::into_inner) = None;
}

fn start(choice: Choice) -> Result<Watch> {
    let folder = paths::resolve(&choice.path);
    // One waiting signal says as much as many.
    let (signal, changes) = mpsc::sync_channel(1);
    let mut watcher = notify::recommended_watcher(move |_| {
        let _ = signal.try_send(());
    })?;
    watcher.watch(&folder, RecursiveMode::NonRecursive)?;
    let stop = CancelToken::new();
    let (ended, since) = (stop.clone(), choice.since);
    task::detach("import-folder", move || follow(&folder, since, &changes, &ended));
    Ok(Watch { choice, stop, _watcher: watcher })
}

fn follow(folder: &Path, since: u64, changes: &mpsc::Receiver<()>, stop: &CancelToken) {
    let mut arrivals = Arrivals::new(listing(folder), since, &prefs::json::<Vec<_>>(SEEN).unwrap_or_default());
    loop {
        // While something is on its way it is looked at again, also without a signal.
        let wait = if arrivals.pending.is_empty() { Duration::from_secs(2) } else { Duration::from_secs(1) };
        let changed = match changes.recv_timeout(wait) {
            Ok(()) => true,
            Err(mpsc::RecvTimeoutError::Timeout) => false,
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        };
        if stop.is_canceled() {
            return;
        }
        if changed || !arrivals.pending.is_empty() {
            arrivals.look(listing(folder), Instant::now());
        }
        let ready = arrivals.take(Instant::now(), |name| is_complete(&folder.join(name)));
        if ready.is_empty() {
            continue;
        }
        let mut seen: Vec<Seen> = prefs::json(SEEN).unwrap_or_default();
        seen.extend(ready.iter().cloned());
        seen.drain(..seen.len().saturating_sub(MOST_SEEN));
        prefs::set_json(SEEN, &seen);
        FILES_FOUND.emit(ready.iter().map(|file| folder.join(&file.name)).collect());
    }
}

/// An archive or something for the tools. Files a browser has not finished have endings of their
/// own.
fn is_wanted(file: &Path) -> bool {
    let extension = files::extension(&files::file_name(file));
    matches!(extension.as_str(), ".zip" | ".7z" | ".rar") || import_pc::is_importable(file)
}

/// The files of the folder itself that could be imported. Empty ones only keep a name.
fn listing(folder: &Path) -> Vec<Seen> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    let file = |entry: fs::DirEntry| {
        let name = entry.file_name().to_string_lossy().into_owned();
        let data = entry.metadata().ok().filter(|data| data.is_file() && data.len() > 0 && is_wanted(&entry.path()))?;
        let time = data.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_millis() as u64;
        Some(Seen { name, size: data.len(), time })
    };
    entries.filter_map(file).collect()
}

/// Whether nobody is writing the file any more.
fn is_complete(file: &Path) -> bool {
    const SHARE_READ: u32 = 1;
    let name = files::file_name(file);
    let unfinished = [".crdownload", ".part", ".tmp"].iter().any(|end| file.with_file_name(format!("{name}{end}")).exists());
    !unfinished && fs::OpenOptions::new().read(true).share_mode(SHARE_READ).open(file).is_ok()
}

/// What appeared and is not complete yet.
struct Arrivals {
    /// Everything that is there and was offered or was there from the start, by name.
    known: HashMap<String, Seen>,
    /// With the time of the last change.
    pending: HashMap<String, (Seen, Instant)>,
}

impl Arrivals {
    /// Of what is there at the start, only files that came after the folder was chosen are new:
    /// those that were loaded while the manager was closed.
    fn new(present: Vec<Seen>, since: u64, offered: &[Seen]) -> Self {
        let (mut known, mut pending) = (HashMap::new(), HashMap::new());
        for file in present {
            if file.time > since && !offered.contains(&file) {
                pending.insert(file.name.clone(), (file, Instant::now()));
            } else {
                known.insert(file.name.clone(), file);
            }
        }
        Self { known, pending }
    }

    fn look(&mut self, present: Vec<Seen>, now: Instant) {
        self.known.retain(|name, _| present.iter().any(|file| file.name == *name));
        self.pending.retain(|name, _| present.iter().any(|file| file.name == *name));
        for file in present {
            if self.known.get(&file.name) == Some(&file) {
                continue;
            }
            match self.pending.get(&file.name) {
                Some((same, _)) if *same == file => {}
                _ => {
                    self.pending.insert(file.name.clone(), (file, now));
                }
            }
        }
    }

    /// The files of a group that is complete. Each is given out once.
    fn take(&mut self, now: Instant, is_complete: impl Fn(&str) -> bool) -> Vec<Seen> {
        let still = |since: &Instant| now.duration_since(*since) >= STILL;
        let (ready, growing): (Vec<_>, Vec<_>) =
            self.pending.values().partition(|(file, since)| still(since) && is_complete(&file.name));
        let waited = ready.iter().map(|(_, since)| now.duration_since(*since)).max().unwrap_or_default();
        if ready.is_empty() || (!growing.is_empty() && waited < TOGETHER) {
            return Vec::new();
        }
        let mut ready: Vec<Seen> = ready.into_iter().map(|(file, _)| file.clone()).collect();
        ready.sort_by(|left, right| crate::support::collate::compare_natural(&left.name, &right.name));
        for file in &ready {
            self.pending.remove(&file.name);
            self.known.insert(file.name.clone(), file.clone());
        }
        ready
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, size: u64, time: u64) -> Seen {
        Seen { name: name.into(), size, time }
    }

    #[test]
    fn new_files_are_offered_together_and_once() {
        assert!(["a.zip", "a.7Z", "a.rar", "a.ab", "a.unity3d"].iter().all(|name| is_wanted(Path::new(name))));
        assert!(!["a.zip.crdownload", "a.part", "a.zip.tmp", "a.png"].iter().any(|name| is_wanted(Path::new(name))));

        let start = Instant::now();
        let at = |seconds: u64| start + Duration::from_secs(seconds);
        let names = |ready: Vec<Seen>| ready.into_iter().map(|file| file.name).collect::<Vec<_>>();
        let old = [file("old.zip", 1, 5), file("offered.zip", 1, 20), file("meanwhile.zip", 1, 30)];
        let mut arrivals = Arrivals::new(old.to_vec(), 10, &old[1..2]);
        // Loaded while the manager was closed.
        assert_eq!(names(arrivals.take(at(6), |_| true)), ["meanwhile.zip"]);

        let with = |more: &[Seen]| [&old[..], more].concat();
        arrivals.look(with(&[file("a.zip", 10, 40), file("b.zip", 5, 40)]), at(10));
        assert!(arrivals.take(at(11), |_| true).is_empty());
        // One of them still grows, and the other waits for it.
        arrivals.look(with(&[file("a.zip", 10, 40), file("b.zip", 9, 41)]), at(14));
        assert!(arrivals.take(at(15), |_| true).is_empty());
        assert!(arrivals.take(at(19), |name| name != "b.zip").is_empty(), "still open elsewhere");
        assert_eq!(names(arrivals.take(at(20), |_| true)), ["a.zip", "b.zip"]);
        arrivals.look(with(&[file("a.zip", 10, 40), file("b.zip", 9, 41)]), at(21));
        assert!(arrivals.take(at(60), |_| true).is_empty());
        // Loaded again under the same name.
        arrivals.look(with(&[file("a.zip", 12, 60)]), at(61));
        assert_eq!(names(arrivals.take(at(66), |_| true)), ["a.zip"]);
    }
}
