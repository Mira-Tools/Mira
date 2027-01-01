//! Versions from the phone: two downloads at a time, one import after the other.

use std::{
    fs,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicI64, Ordering},
        mpsc,
    },
    thread,
};

use super::{
    super::{
        GAME,
        described::{self, Description},
        import_log,
        layout::ModName,
        library::{Category, is_category_folder},
        service,
    },
    Failed, compare,
    client::{Connection, RemoteMod, WRONG_CODE},
};
use crate::{
    desktop::notifications::{self, ModsChanged},
    imports::{
        ImportResult, OTHER_CHARACTER,
        local::{self, LocalImport},
    },
    prelude::*,
};

const AT_ONCE: usize = 2;

/// What became of the versions that were asked for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Received {
    pub added: Vec<ModName>,
    /// Left out because the library or the game has the same.
    pub known: usize,
    pub failed: Vec<Failed>,
}

struct Arrived {
    file: PathBuf,
    picture: Option<Vec<u8>>,
}

pub(super) fn run(connection: &Connection, wanted: Vec<Arc<RemoteMod>>, folder: &Path) -> Result<Received> {
    let cancel = CancelToken::new();
    let spec = JobSpec::new("arknights-transfer", "desktop.ark.transfer.receiving").value("count", wanted.len());
    jobs::track(spec.cancel(&cancel), |job| receive(connection, &wanted, folder, job, &cancel))
}

fn receive(
    connection: &Connection,
    wanted: &[Arc<RemoteMod>],
    folder: &Path,
    job: &JobHandle,
    cancel: &CancelToken,
) -> Result<Received> {
    let total: u64 = wanted.iter().map(|version| version.size).sum();
    let bytes = AtomicI64::new(0);
    let imported = AtomicI64::new(0);
    let report = || {
        let done = bytes.load(Ordering::Relaxed).max(0) as u64;
        let phase = JobProgress::phase("desktop.ark.transfer.phase").value("done", imported.load(Ordering::Relaxed));
        job.progress(phase.value("total", wanted.len()).of(done.min(total), total).bytes());
    };
    report();
    let queue = Mutex::new(wanted.iter());
    // Once the phone is gone, or wants another code, the rest is not tried one by one.
    let lost: Mutex<Option<String>> = Mutex::new(None);
    let gone = || lost.lock().unwrap_or_else(PoisonError::into_inner);
    let fetch = |version: &RemoteMod| -> Result<Arrived> {
        cancel.check()?;
        if let Some(reason) = gone().clone() {
            return Err(Error::msg(reason));
        }
        let file = folder.join(part_name(version));
        let mut received = |more: i64| {
            bytes.fetch_add(more, Ordering::Relaxed);
            report();
        };
        connection.download(version, &file, &mut received, cancel).inspect_err(|error| {
            if error_code(error) == Some(WRONG_CODE) || (error_code(error).is_none() && connection.hello().is_err()) {
                gone().get_or_insert(error.to_string());
            }
        })?;
        let picture = (version.previews > 0).then(|| connection.preview(&version.id, 0).ok()).flatten();
        Ok(Arrived { file, picture })
    };
    // One import in the list of them, whatever order the files arrive in.
    let sources: Vec<_> = wanted.iter().map(|version| Path::new(&version.id).join(&version.file)).collect();
    let names = wanted.iter().map(|version| version.name.as_str());
    let _import = import_log::begin(names.zip(sources.iter().map(PathBuf::as_path)));
    let mut received = Received::default();
    thread::scope(|scope| {
        // Files wait for their import on disk, but not many of them.
        let (sender, arrivals) = mpsc::sync_channel(AT_ONCE);
        for _ in 0..AT_ONCE {
            let (sender, queue, fetch) = (sender.clone(), &queue, &fetch);
            scope.spawn(move || {
                loop {
                    let next = queue.lock().unwrap_or_else(PoisonError::into_inner).next();
                    let Some(version) = next else { break };
                    if sender.send((version, fetch(version))).is_err() {
                        break;
                    }
                }
            });
        }
        drop(sender);
        for (version, arrived) in arrivals {
            let result = arrived.and_then(|arrived| import(version, arrived, folder, cancel));
            imported.fetch_add(1, Ordering::Relaxed);
            report();
            match result {
                Ok(result) if result.skipped => received.known += 1,
                Ok(result) => received.added.extend(result.versions),
                Err(error) if is_canceled(&error) => {}
                Err(error) => {
                    job.log(format!("{}: {error:#}", version.name));
                    received.failed.push(Failed { name: version.name.clone(), error: error.to_string() });
                }
            }
        }
    });
    if cancel.is_canceled() && received.added.is_empty() {
        cancel.check()?;
    }
    if let (true, 0, Some(first)) = (received.added.is_empty(), received.known, received.failed.first()) {
        bail!(first.error.clone());
    }
    Ok(received)
}

/// The name of an unfinished file. It is found again by it after a break.
fn part_name(version: &RemoteMod) -> String {
    let known = Some(&version.sha1).filter(|hash| described::is_sha1(hash)).cloned();
    format!("{}.part", known.unwrap_or_else(|| crate::support::hash::sha1(&version.id)))
}

/// Puts one file through the normal import, with what the phone knew about it.
fn import(version: &RemoteMod, arrived: Arrived, folder: &Path, cancel: &CancelToken) -> Result<ImportResult> {
    let package = folder.join(uuid::Uuid::new_v4().to_string());
    let result = (|| {
        let keys = version.part_keys();
        // At its place in the game a bundle is told apart even where it cannot be converted.
        let bundle = keys.first().and_then(|key| key.split("::").next());
        let file = bundle.map_or_else(|| package.join("bundle.ab"), |bundle| package.join(bundle.replace('/', "\\")));
        fs::create_dir_all(file.parent().unwrap_or(&package))?;
        fs::rename(&arrived.file, &file)?;
        let names = service::names();
        let group = keys.first().map(|key| compare::described(key, &names).0);
        let operator = group.filter(|group| !is_category_folder(group) && group != Category::Operators.folder());
        local::import(&LocalImport {
            character_name: operator.unwrap_or_else(|| OTHER_CHARACTER.into()),
            source: package.clone(),
            mod_name: described::folder_name(&version.name),
            game_id: GAME.into(),
            rename_duplicate: true,
            cancel: cancel.clone(),
            ..Default::default()
        })
    })();
    let _ = fs::remove_dir_all(&package);
    let result = result?;
    let description = Description {
        name: version.name.clone(),
        author: version.author.clone(),
        note: version.note.clone(),
        tags: version.tags.clone(),
        link: version.link.clone(),
        source: version.source.clone(),
        picture: arrived.picture,
    };
    description.apply(&result.installed_mod_dirs);
    notifications::notify_character_list_changed(ModsChanged::of(GAME, &result.character_name));
    Ok(result)
}
