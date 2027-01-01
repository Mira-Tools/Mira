//! What the library and everything made from it takes on disk, and what can be cleared.
//!
//! Three kinds of things: the versions themselves, what the manager made and can make again, and
//! the rest. Only what nobody misses is cleared for good; what has no second source goes to the
//! recycle bin.

use std::{
    collections::{HashMap, HashSet},
    fs, io,
    iter::Sum,
    ops::AddAssign,
    sync::LazyLock,
    time::SystemTime,
};

use regex::Regex;
use uuid::Uuid;

use super::{
    bundle_cache, covers, enhance,
    files::{self, WalkOptions},
    history,
    identity::{self, Known},
    layout::{self, ModName, Version},
    migration,
    plan::threads,
    preview, runtime,
    service::{self, BackupAction, Paths},
    stat::Kind,
    view::listed::Tab,
};
use crate::{
    mods::store,
    prelude::*,
    support::jobs::JobStatus,
    system::{
        cache_buckets::{is_from_earlier_run, process_started},
        files as disk,
    },
};

/// A version that was last used longer ago than this is listed, in milliseconds.
const IDLE: i64 = 90 * 24 * 60 * 60 * 1000;
const RELOADS: &str = "reloads";
const STILLS: &str = "stills";
const ORIGINALS: &str = "OriginalBundles";
/// Builds of earlier versions read a copy of the enabled Mods. Those of today read the Mods.
const COPIES: &str = "Resources";
const COPIES_MARK: &str = ".qaqr-m4a.json";

/// A number of things and the bytes they take together.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Amount {
    pub count: usize,
    pub bytes: u64,
}

impl Amount {
    pub const fn one(bytes: u64) -> Self {
        Self { count: 1, bytes }
    }
    pub fn of(sizes: impl IntoIterator<Item = u64>) -> Self {
        sizes.into_iter().map(Self::one).sum()
    }
}

impl AddAssign for Amount {
    fn add_assign(&mut self, other: Self) {
        self.count += other.count;
        self.bytes += other.bytes;
    }
}

impl Sum for Amount {
    fn sum<I: Iterator<Item = Self>>(all: I) -> Self {
        all.fold(Self::default(), |mut sum, one| {
            sum += one;
            sum
        })
    }
}

/// What is on disk below a path.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Look {
    files: Amount,
    /// Windows refused a folder, so there is more than was counted.
    denied: bool,
}

impl Look {
    fn add(&mut self, other: Self) {
        self.files += other.files;
        self.denied |= other.denied;
    }
}

/// Links are not followed: what they point at belongs to somebody else.
fn look(path: &Path, except: &str) -> Look {
    let mut found = Look::default();
    let entries = match fs::read_dir(path) {
        Ok(entries) => entries,
        Err(error) => {
            found.denied = error.kind() == io::ErrorKind::PermissionDenied;
            if let Ok(data) = fs::symlink_metadata(path)
                && data.is_file()
            {
                found = Look { files: Amount::one(data.len()), denied: false };
            }
            return found;
        }
    };
    for entry in entries.flatten() {
        // Windows has told both with the name; neither asks for the file.
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() {
            if entry.file_name() != except {
                found.add(look(&entry.path(), ""));
            }
        } else if kind.is_file()
            && let Ok(data) = entry.metadata()
        {
            found.files += Amount::one(data.len());
        }
    }
    found
}

/// The bytes of a file, or of a folder with everything in it.
pub fn size(path: &Path) -> u64 {
    look(path, "").files.bytes
}

/// The bytes of each version, in the same order.
pub(super) fn sizes_of(folders: &[PathBuf], cancel: &task::CancelToken) -> Result<Vec<u64>> {
    let piece = folders.len().div_ceil(threads() * 4).max(1);
    let work = folders.chunks(piece).map(|some| {
        move || some.iter().map(|folder| if cancel.is_canceled() { 0 } else { size(folder) }).collect::<Vec<_>>()
    });
    let sizes = task::parallel(work.collect(), threads()).into_iter().flatten().collect();
    cancel.check()?;
    Ok(sizes)
}

/// What was last used before this moment was not used for a long time. Milliseconds since 1970.
pub(super) fn long_ago() -> i64 {
    chrono::Utc::now().timestamp_millis() - IDLE
}

/// When each version was last taken into use, by its owner.
fn used() -> Result<HashMap<String, i64>> {
    store::with(|database| {
        let mut rows = database.prepare("SELECT owner, CAST(value AS INTEGER) FROM preferences WHERE field=?")?;
        Ok(rows.query_map([history::USED], |row| Ok((row.get(0)?, row.get(1)?)))?.collect::<rusqlite::Result<_>>()?)
    })
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Versions {
    pub all: Amount,
    /// By the tabs of the library, without empty ones.
    pub tabs: Vec<(Tab, Amount)>,
    /// Not in use, and not once since uses are written down.
    pub never: Amount,
    /// Not in use for a long time.
    pub idle: Amount,
}

pub fn versions(cancel: &task::CancelToken) -> Result<Versions> {
    let library = service::paths().library;
    let versions = layout::all_versions(&library)?;
    let used = used()?;
    let folders: Vec<_> = versions.iter().map(|version| version.path.clone()).collect();
    let sizes = sizes_of(&folders, cancel)?;
    let long_ago = long_ago();
    let (mut found, mut tabs) = (Versions::default(), HashMap::<Tab, Amount>::new());
    for (Version { path, enabled, .. }, bytes) in versions.iter().zip(sizes) {
        let own = Amount::one(bytes);
        found.all += own;
        let category = path.strip_prefix(&library).ok().and_then(|below| below.iter().next());
        *tabs.entry(Tab::of_folder(&category.unwrap_or_default().to_string_lossy())).or_default() += own;
        match used.get(&store::owner(path)) {
            _ if *enabled => {}
            None => found.never += own,
            Some(time) if *time < long_ago => found.idle += own,
            Some(_) => {}
        }
    }
    found.tabs = Tab::EVERY.into_iter().filter_map(|tab| Some((tab, *tabs.get(&tab)?))).collect();
    Ok(found)
}

/// One of several versions with the same content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Copy {
    pub name: ModName,
    pub enabled: bool,
    pub bytes: u64,
    /// Milliseconds since 1970.
    pub used: Option<i64>,
}

/// Versions of one part with the same content, the one worth keeping first: that in use, else the
/// one used last.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Same {
    pub copies: Vec<Copy>,
}

impl Same {
    /// What goes when only one is kept.
    pub fn spare(&self) -> Amount {
        Amount::of(self.copies.iter().skip(1).map(|copy| copy.bytes))
    }
}

/// What a version replaces with which content, whatever its files are called.
fn content(folder: &Path) -> Result<Vec<(String, String)>> {
    let found = files::inspect(folder)?;
    let targets = found.identities.iter().map(|own| (format!("{}/{}", own.bundle, own.target).to_lowercase(), &own.path));
    let raw = found.bundles.iter().map(|file| (String::new(), &file.path));
    let content = targets.chain(raw).map(|(target, file)| Ok((target, files::file_digest(file)?)));
    let mut content = content.collect::<Result<Vec<_>>>()?;
    content.sort();
    Ok(content)
}

/// Splits things into groups of the same trait, without those that are alone or have none.
fn group_by<T, K: std::hash::Hash + Eq>(all: Vec<T>, trait_of: impl Fn(&T) -> Option<K>) -> Vec<Vec<T>> {
    let mut groups: HashMap<K, Vec<T>> = HashMap::new();
    for one in all {
        if let Some(own) = trait_of(&one) {
            groups.entry(own).or_default().push(one);
        }
    }
    groups.into_values().filter(|group| group.len() > 1).collect()
}

/// The versions of one part that are alike. Only files of the same sizes are read.
fn alike(versions: Vec<Known>, cancel: &task::CancelToken) -> Vec<Vec<Known>> {
    let sizes = |own: &Known| {
        let walked = files::walk(&own.folder, WalkOptions::default(), None).ok().filter(|_| !cancel.is_canceled())?;
        let mut sizes: Vec<_> = walked.files.iter().map(|file| file.size).collect();
        sizes.sort_unstable();
        (!sizes.is_empty()).then_some(sizes)
    };
    let content = |own: &Known| {
        let content = content(&own.folder).ok().filter(|_| !cancel.is_canceled())?;
        (!content.is_empty()).then_some(content)
    };
    group_by(versions, sizes).into_iter().flat_map(|group| group_by(group, content)).collect()
}

pub fn duplicates(cancel: &task::CancelToken) -> Result<Vec<Same>> {
    let library = service::paths().library;
    let parts = identity::by_part(&library)?.into_values().filter(|own| own.len() > 1);
    let work = parts.map(|own| move || alike(own, cancel));
    let groups: Vec<_> = task::parallel(work.collect(), threads()).into_iter().flatten().collect();
    cancel.check()?;
    let used = used()?;
    let same = groups.into_iter().map(|group| {
        let copies = group.into_iter().map(|own| Copy {
            used: used.get(&store::owner(&own.folder)).copied(),
            bytes: size(&own.folder),
            enabled: own.enabled,
            name: own.name,
        });
        let mut copies: Vec<_> = copies.collect();
        copies.sort_by(|left, right| {
            (right.enabled, right.used).cmp(&(left.enabled, left.used)).then_with(|| left.name.cmp(&right.name))
        });
        Same { copies }
    });
    let mut same: Vec<_> = same.collect();
    same.sort_by(|left, right| {
        right.spare().bytes.cmp(&left.spare().bytes).then_with(|| left.copies[0].name.cmp(&right.copies[0].name))
    });
    Ok(same)
}

/// Something beside the versions that takes room.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Item {
    /// The game's bundles with the Mods in them.
    Bundles,
    /// Bundles a running game took over.
    Patches,
    /// Enlarged pictures.
    Textures,
    /// Bundles of versions that are not in use now.
    Variants,
    Previews,
    Stills,
    /// Phone bundles as they were imported.
    Originals,
    /// The library as it was before it was arranged by part.
    Backup,
    /// What nothing reads any more.
    Leftovers,
}

impl Item {
    /// Made again whenever it is needed.
    pub const GENERATED: [Self; 6] = [
        Self::Bundles,
        Self::Patches,
        Self::Textures,
        Self::Variants,
        Self::Previews,
        Self::Stills,
    ];
    pub const OTHER: [Self; 3] = [Self::Originals, Self::Backup, Self::Leftovers];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Bundles => "bundles",
            Self::Patches => "patches",
            Self::Textures => "textures",
            Self::Variants => "variants",
            Self::Previews => "previews",
            Self::Stills => "stills",
            Self::Originals => "originals",
            Self::Backup => "backup",
            Self::Leftovers => "leftovers",
        }
    }
    pub fn name(self) -> String {
        t!(format!("desktop.ark.storage.items.{}.name", self.id()))
    }
    pub fn details(self) -> String {
        t!(format!("desktop.ark.storage.items.{}.details", self.id()))
    }
    /// Neither the game nor a build may use it while it is cleared.
    const fn is_shared_with_game(self) -> bool {
        !matches!(self, Self::Textures | Self::Previews | Self::Stills)
    }
}

/// An item as it is on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub item: Item,
    /// The folder it is in.
    pub folder: PathBuf,
    pub files: Amount,
    /// What clearing it frees, which can be less.
    pub clearable: Amount,
    /// Only an administrator can look into it, so the sizes are not known.
    pub denied: bool,
}

/// Names the manager gives to folders it works in. One that is older than the running program was
/// left behind by a stopped one.
fn is_work_folder(name: &str) -> bool {
    static WORK: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:PC-Bundles\.previous|(?:conversion-|skipped-import-|DISABLE_QAQR_stage_)[0-9a-f-]{36})$")
            .expect("a valid pattern")
    });
    WORK.is_match(name)
}

fn folders_in(folder: &Path) -> Vec<String> {
    let children = files::read_folder(folder).unwrap_or_default().into_iter();
    children.filter(|child| child.kind == Kind::Folder).map(|child| child.name).collect()
}

/// Folders in the manager's own data that nothing reads any more.
fn leftovers(places: &Paths, started: SystemTime) -> Vec<PathBuf> {
    let work = |root: &Path| {
        let work = folders_in(root).into_iter().filter(|name| is_work_folder(name)).map(|name| root.join(name));
        let work = work.chain(bundle_cache::leftover_builds(root));
        work.filter(|path| is_from_earlier_run(path, started)).collect::<Vec<_>>()
    };
    let copies = |root: &Path| {
        let copies = [COPIES, "DISABLE_QAQR_previous"].map(|name| root.join(name));
        copies.into_iter().filter(|folder| folder.join(COPIES_MARK).exists()).collect::<Vec<_>>()
    };
    let mut found = [work(&places.root), copies(&places.root)].concat();
    // The data moved into a folder of its own once. What was made before stayed where it was.
    let former = paths::data_root().join("Arknights");
    if !paths::same(&former, &places.root) {
        found.extend([work(&former), copies(&former)].concat());
        found.push(former.join("PC-Bundles"));
    }
    let in_use = [&places.library, &places.root, &places.bundle_root];
    found.retain(|path| path.is_dir() && !in_use.iter().any(|place| files::inside(place, path)));
    found.sort();
    found.dedup();
    found
}

/// Tells rows of the store that stand for a version from those of versions that are gone.
pub(super) struct Owners {
    alive: HashSet<String>,
    library: String,
}

impl Owners {
    pub fn read() -> Result<Self> {
        let library = service::paths().library;
        // On a drive that is not there nothing is gone.
        ensure!(library.is_dir(), t!("backend.presets.service.modsDirectoryMissing"));
        let alive = layout::all_versions(&library)?.iter().map(|version| store::owner(&version.path)).collect();
        Ok(Self { alive, library: format!("{}/", store::location(&library)) })
    }

    /// Rows of a folder elsewhere may be of a library that is not open now. Those the manager put
    /// aside itself, when it cut a package into parts, are never read again; only the ones of the
    /// older layout are, as long as its backup exists.
    pub fn is_gone(&self, owner: &str) -> bool {
        match owner.strip_prefix("arknights-") {
            Some(kind) => !kind.starts_with("layout/"),
            None => owner.starts_with(&self.library) && !self.alive.contains(owner),
        }
    }
}

/// The folders of phone bundles that were imported as versions which no longer exist.
fn orphaned_originals(root: &Path, started: SystemTime) -> Result<Vec<PathBuf>> {
    let owners = Owners::read()?;
    let rows: Vec<(String, Option<String>)> = store::with(|database| {
        let query = "SELECT owner, json_extract(value,'$.original') FROM preferences \
            WHERE field='conversion' AND typeof(value)='text' AND json_valid(value)";
        let mut rows = database.prepare(query)?;
        Ok(rows.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?.collect::<rusqlite::Result<_>>()?)
    })?;
    let needed: HashSet<String> = rows
        .into_iter()
        .filter(|(owner, _)| !owners.is_gone(owner))
        .filter_map(|(_, original)| Some(original?.split(['\\', '/']).nth(1)?.to_lowercase()))
        .collect();
    let folders = folders_in(root).into_iter().filter(|name| !needed.contains(&name.to_lowercase()));
    // One that was just made belongs to an import that is not finished.
    Ok(folders.map(|name| root.join(name)).filter(|folder| is_from_earlier_run(folder, started)).collect())
}

fn folder_of(item: Item, places: &Paths) -> PathBuf {
    match item {
        Item::Bundles => places.bundle_root.clone(),
        Item::Patches => places.bundle_root.join(RELOADS),
        Item::Textures => places.root.join("Textures"),
        Item::Variants => places.root.join("Variants"),
        Item::Previews => places.root.join("Preview"),
        Item::Stills => places.root.join("Preview").join(STILLS),
        Item::Originals => places.root.join(ORIGINALS),
        Item::Backup => places.root.join("LayoutBackup"),
        Item::Leftovers => paths::data_root().join("Arknights"),
    }
}

/// The items there are, without what they take.
pub fn present() -> Vec<Item> {
    let places = service::paths();
    let is_there = |item: &Item| match item {
        Item::Leftovers => !leftovers(&places, process_started()).is_empty(),
        _ => folder_of(*item, &places).is_dir(),
    };
    Item::GENERATED.into_iter().chain(Item::OTHER).filter(is_there).collect()
}

/// An item as it is now. Nothing when there is none of it.
pub fn find(item: Item) -> Result<Option<Found>> {
    let places = service::paths();
    let folder = folder_of(item, &places);
    let mut found = match item {
        Item::Bundles => look(&folder, RELOADS),
        Item::Previews => look(&folder, STILLS),
        Item::Leftovers => {
            let mut all = Look::default();
            leftovers(&places, process_started()).iter().for_each(|folder| all.add(look(folder, "")));
            all
        }
        _ => look(&folder, ""),
    };
    let mut clearable = found.files;
    match item {
        Item::Originals => {
            let orphaned = orphaned_originals(&folder, process_started())?;
            clearable = Amount::of(orphaned.iter().map(|folder| size(folder)));
        }
        Item::Backup => {
            // It is partly in the database.
            let kept = migration::backup_info(&places.root);
            found.files = kept.as_ref().map_or(Amount::default(), |kept| Amount { count: kept.packages, bytes: kept.bytes });
            clearable = found.files;
        }
        _ => {}
    }
    let Look { files, denied } = found;
    Ok((files.bytes > 0 || denied).then_some(Found { item, folder, files, clearable, denied }))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cleared {
    pub freed: u64,
    /// Files and folders that are open elsewhere and stayed.
    pub failed: usize,
}

/// Removes folders for good and says how far it is.
struct Broom<'a> {
    job: &'a JobHandle,
    cancel: &'a task::CancelToken,
    total: u64,
    seen: usize,
    cleared: Cleared,
}

impl Broom<'_> {
    fn sweep(&mut self, folder: &Path) -> Result<()> {
        let entries = match fs::read_dir(folder) {
            Ok(entries) => entries,
            Err(error) => {
                self.cleared.failed += usize::from(error.kind() != io::ErrorKind::NotFound);
                return Ok(());
            }
        };
        for entry in entries.flatten() {
            self.cancel.check()?;
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_dir() {
                self.sweep(&entry.path())?;
                continue;
            }
            let bytes = entry.metadata().map_or(0, |data| data.len());
            // A link goes, not what it points at.
            match fs::remove_file(entry.path()).or_else(|error| fs::remove_dir(entry.path()).map_err(|_| error)) {
                Ok(()) => self.cleared.freed += bytes,
                Err(error) => {
                    self.cleared.failed += 1;
                    self.job.log(format!("{}: {error}", entry.path().display()));
                }
            }
            self.seen += 1;
            if self.seen.is_multiple_of(50) {
                let progress = JobProgress::phase("desktop.ark.storage.removing").of(self.cleared.freed, self.total.max(1));
                self.job.progress(progress.bytes());
            }
        }
        let _ = fs::remove_dir(folder);
        Ok(())
    }

    /// Takes a folder out of its place first, so that it is either there as a whole or not at all.
    /// Under its new name the next build or the next look at the leftovers finds what an
    /// interruption left of it.
    fn take_away(&mut self, folder: &Path, name: String) -> Result<()> {
        let aside = folder.with_file_name(name);
        files::rename_directory(folder, &aside)?;
        self.sweep(&aside)
    }
}

/// Whether a job of these kinds goes on, apart from harmless ones. Enlarging pictures can take
/// hours and only writes to a folder of its own.
fn is_working(kinds: &str, harmless: &str) -> bool {
    let is_busy = |job: &jobs::Job| {
        let kind = job.kind.as_str();
        job.status == JobStatus::Running && kind.starts_with(kinds) && kind != "arknights-enhance" && kind != harmless
    };
    jobs::list().iter().any(is_busy)
}

fn job(name: String, cancel: &task::CancelToken) -> JobSpec {
    JobSpec::new("arknights-storage", "desktop.ark.storage.clearing").value("name", name).cancel(cancel)
}

/// Clears what [`find`] says can go.
pub fn clear(item: Item) -> Result<Cleared> {
    if item == Item::Backup {
        let freed = find(item)?.map_or(0, |found| found.clearable.bytes);
        service::change_layout_backup(BackupAction::Remove)?;
        return Ok(Cleared { freed, failed: 0 });
    }
    if item == Item::Textures {
        let before = enhance::cache_bytes();
        enhance::clear_cache()?;
        return Ok(Cleared { freed: before.saturating_sub(enhance::cache_bytes()), failed: 0 });
    }
    let work = || {
        let places = service::paths();
        let folder = folder_of(item, &places);
        let Some(found) = find(item)? else { return Ok(Cleared::default()) };
        files::assert_outside_game(&folder, places.game.as_deref())?;
        let cancel = task::CancelToken::new();
        jobs::track(job(item.name(), &cancel), |job| {
            let total = found.clearable.bytes;
            let mut broom = Broom { job, cancel: &cancel, total, seen: 0, cleared: Cleared::default() };
            match item {
                Item::Bundles => {
                    let name = format!(".qaqr-bundles-{}", &Uuid::new_v4().simple().to_string()[..8]);
                    broom.take_away(&folder, name)?;
                }
                Item::Leftovers => {
                    for folder in leftovers(&places, process_started()) {
                        // A copy of the Mods is known by a file in it, which would go before the rest.
                        if files::file_name(&folder) == COPIES {
                            broom.take_away(&folder, format!("{}{}", service::STAGE, Uuid::new_v4()))?;
                        } else {
                            broom.sweep(&folder)?;
                        }
                    }
                }
                Item::Originals => {
                    for folder in orphaned_originals(&folder, process_started())? {
                        cancel.check()?;
                        let bytes = size(&folder);
                        match disk::move_path_to_recycle_bin(&folder, "imported bundle of a removed version") {
                            Ok(()) => broom.cleared.freed += bytes,
                            Err(error) => {
                                broom.cleared.failed += 1;
                                job.log(format!("{error:#}"));
                            }
                        }
                    }
                }
                Item::Previews => {
                    preview::clear();
                    broom.cleared.freed = total.saturating_sub(look(&folder, STILLS).files.bytes);
                }
                _ => broom.sweep(&folder)?,
            }
            Ok(broom.cleared)
        })
    };
    if !item.is_shared_with_game() {
        return work();
    }
    service::exclusive(|| {
        ensure!(!runtime::is_running(), t!("desktop.ark.storage.gameRunning"));
        ensure!(!is_working("arknights-", "arknights-previews"), t!("arknights.errors.busy"));
        work()
    })
}

/// The database of the manager, which keeps the covers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Database {
    pub file: PathBuf,
    /// With the log beside it.
    pub bytes: u64,
    pub covers: Amount,
    /// Covers of versions that are gone.
    pub orphaned: Amount,
    /// What [`compact`] gives back.
    pub free: u64,
}

fn database_size() -> u64 {
    let file = store::file();
    let log = file.with_extension("sqlite-wal");
    [file, log].iter().map(|file| size(file)).sum()
}

pub fn database() -> Result<Database> {
    Ok(Database {
        file: store::file(),
        bytes: database_size(),
        covers: covers::amount()?,
        orphaned: covers::orphaned()?,
        free: store::space()?.free,
    })
}

/// Whether the drives have room to write the database anew: once in the temporary folder, once in
/// its log.
fn assert_room(used: u64) -> Result<()> {
    let (temporary, own) = (std::env::temp_dir(), store::directory());
    let drive = |path: &Path| path.ancestors().last().map(paths::comparable);
    let needs: Vec<(&Path, u64)> = match drive(&temporary) == drive(&own) {
        true => vec![(&own, used * 2)],
        false => vec![(&own, used), (&temporary, used)],
    };
    for (folder, need) in needs {
        let need = need + (256 << 20);
        let free = disk::free_space(folder)?;
        let drive = folder.ancestors().last().unwrap_or(folder).display();
        let size = |bytes: u64| format!("{:.1} GB", bytes as f64 / 1_073_741_824.);
        ensure!(free >= need, t!("desktop.ark.storage.noRoom", drive = drive, need = size(need), free = size(free)));
    }
    Ok(())
}

/// Gives the unused part of the database back to the disk. Nothing else may be going on: whoever
/// writes would wait for it.
pub fn compact() -> Result<Cleared> {
    service::exclusive(|| {
        ensure!(!is_working("", ""), t!("desktop.ark.storage.otherWork"));
        assert_room(store::space()?.used)?;
        let before = database_size();
        let cancel = task::CancelToken::new();
        let spec = JobSpec::new("arknights-storage", "desktop.ark.storage.compacting").cancel(&cancel);
        jobs::track(spec, |_| store::compact(&cancel))?;
        Ok(Cleared { freed: before.saturating_sub(database_size()), failed: 0 })
    })
}

/// Forgets the covers of versions that are gone. The database gets smaller with [`compact`].
pub fn clear_orphaned_covers() -> Result<Cleared> {
    let cancel = task::CancelToken::new();
    let name = t!("desktop.ark.storage.orphanedCovers");
    let removed = jobs::track(job(name, &cancel), |_| covers::clear_orphaned(&cancel))?;
    Ok(Cleared { freed: removed.bytes, failed: 0 })
}

#[cfg(test)]
mod tests {
    use super::{super::testing::Library, *};

    const ART: &str = "illust_char_249_mlyss_boc#8.png";
    const SKIN: &str = "skinpack/char_249_mlyss.ab";

    fn version(library: &Library, name: &str, file: &str, target: &str, content: &str) -> Known {
        let folder = library.add(&format!("干员/缪尔赛思/立绘/DISABLED_{name}"), &[]);
        let bindings = json!({ "schemaVersion": 1, "resources": [{ "file": file, "target": target, "bundle": SKIN }] });
        fs::write(folder.join(file), content).unwrap();
        store::set(&store::owner(&folder), files::BINDING_FIELD, bindings.to_string()).unwrap();
        let name = layout::identify(&library.mods, &folder).unwrap().name;
        Known { name, folder, enabled: false, part: SKIN.into() }
    }

    #[test]
    fn duplicates_are_found_by_what_they_hold_not_by_their_names() {
        let library = Library::new();
        let same = ["夏日", "另一个名字"].map(|name| version(&library, name, &format!("{name}.png"), ART, "picture"));
        let others = vec![
            // The same name and size with another picture, and the same picture for something else.
            version(&library, "夏日 (2)", "夏日.png", ART, "pictura"),
            version(&library, "背面", "夏日.png", "back_char_249_mlyss_boc#8.png", "picture"),
        ];
        let wanted: HashSet<_> = same.iter().map(|own| own.name.clone()).collect();
        let found = alike(others.into_iter().chain(same).collect(), &task::CancelToken::new());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].iter().map(|own| own.name.clone()).collect::<HashSet<_>>(), wanted);
    }

    #[test]
    fn only_what_nobody_reads_counts_as_left_over() {
        let library = Library::new();
        let places = Paths {
            root: library.root.clone(),
            library: library.mods.clone(),
            bundle_root: library.root.join("PC-Bundles"),
            game: None,
        };
        let stopped = ["PC-Bundles.previous", "conversion-0f8fad5b-d9cb-469f-a165-70867728950e", ".qaqr-bundles-s0e9ne2l"];
        for name in stopped.iter().chain(&["PC-Bundles", COPIES, "OriginalBundles", "conversion-notes", "Preview"]) {
            fs::create_dir_all(library.root.join(name)).unwrap();
        }
        let found = |started| {
            let found = leftovers(&places, started).into_iter().filter(|path| files::inside(path, &places.root));
            found.map(|path| files::file_name(&path)).collect::<HashSet<_>>()
        };
        let later = SystemTime::now() + std::time::Duration::from_secs(5);
        assert_eq!(found(later), stopped.map(str::to_owned).into(), "a folder without our mark is not ours");
        assert!(found(SystemTime::UNIX_EPOCH).is_empty(), "work of this run is not touched");
        fs::write(library.root.join(COPIES).join(COPIES_MARK), "{}").unwrap();
        assert_eq!(found(SystemTime::UNIX_EPOCH), [COPIES.to_owned()].into());
    }
}
