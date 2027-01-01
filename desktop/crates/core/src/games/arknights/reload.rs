//! Brings the running game in line with the library. The difference between what is enabled and
//! what the game was given is made into one patch, whatever led to it: a switch, several of them,
//! a preset, or files edited outside.
//!
//! A patch is a folder named by what it is made from. One that is there already, because a version
//! was in use before or was made ahead, goes to the game without any work.

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant, SystemTime},
};

use super::{
    component, files, game_bundles,
    layout::write_new,
    plan::{Plan, Resource},
    preview_worker::Priority,
    runtime,
    service::{self, Paths, ReloadResult, SkippedMod},
    stat::{self, Kind, Stat},
};
use crate::{mods::store, prelude::*, support::js};

/// The tools cannot use Mods that must not be missing from a patch. Nothing was sent.
#[derive(Debug)]
pub struct LeftOut {
    pub ids: Vec<String>,
    reason: String,
}

impl std::fmt::Display for LeftOut {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.reason)
    }
}

impl std::error::Error for LeftOut {}

/// Beside a build, what its bundles were made of.
const MADE: &str = "enabled-bundles.json";
/// Beside a patch, everything that is different from the build since the launch.
const SINCE: &str = "live.json";
/// Beside a patch that is complete, what became of it.
const NOTE: &str = "patch.json";
/// The folder the tools work in when a change is looked at. Nothing of it stays.
const LOOKED: &str = "looked-at";
/// More bundles than this are not handed to a running game: making and checking them takes longer
/// than a start. They are used from the next start on.
pub(super) const MOST: usize = 100;
/// Patches kept for the next session, and for how long.
const KEPT: usize = 40;
const KEPT_FOR: Duration = Duration::from_secs(7 * 24 * 3600);

/// What a build was made of.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Made {
    /// The digest of every bundle's inputs, by the name Mods are bound to.
    bundles: BTreeMap<String, String>,
    /// Bundles that an update moved, by the name Mods are bound to.
    moved: BTreeMap<String, String>,
    /// Ids of the Mods the tools left out.
    skipped: BTreeSet<String>,
}

/// What patches changed of it. Nothing for a bundle that is the game's own again.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Since {
    bundles: BTreeMap<String, Option<String>>,
    moved: BTreeMap<String, String>,
    skipped: Option<BTreeSet<String>>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Note {
    bundles: usize,
    skipped_mods: Vec<SkippedMod>,
    moved: BTreeMap<String, String>,
    /// The process it was made for.
    made_for: u32,
}

fn read_json<T: for<'a> Deserialize<'a>>(file: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(file).ok()?).ok()
}

/// Bundles the game has under another name than the Mods say, by an input of theirs.
fn moved(plan: &Plan, rows: &[Value]) -> BTreeMap<String, String> {
    let logical = |row: &Value| row["logical"].as_str().unwrap_or_default().to_lowercase();
    let made: HashSet<String> = rows.iter().map(logical).collect();
    let mut found = BTreeMap::new();
    for supply in &plan.mods {
        let is_gone = |it: &&Resource| !it.bundle.is_empty() && !it.is_translated() && !made.contains(&it.bundle);
        for resource in supply.resources.iter().filter(is_gone) {
            if found.contains_key(&resource.bundle) {
                continue;
            }
            let input = format!("{}/{}", supply.id, resource.file);
            let holds =
                |row: &&Value| row["inputs"].as_array().is_some_and(|all| all.iter().any(|it| *it == input.as_str()));
            if let Some(row) = rows.iter().find(holds) {
                found.insert(resource.bundle.clone(), logical(row));
            }
        }
    }
    found
}

/// Records what a finished build of the library was made of, for the patches of the session that
/// starts with it.
pub(super) fn record_build(bundle_root: &Path, plan: &Plan, built: &Value) -> Result<()> {
    let rows = built["bundles"].as_array().map(Vec::as_slice).unwrap_or_default();
    let skipped: Vec<SkippedMod> = Deserialize::deserialize(&built["skippedMods"]).unwrap_or_default();
    let made = Made {
        bundles: plan.bundles().into_iter().map(|(bundle, digest)| (bundle.to_owned(), digest)).collect(),
        moved: moved(plan, rows),
        skipped: skipped.into_iter().filter(SkippedMod::is_left_out).map(|it| it.r#mod).collect(),
    };
    write_new(&bundle_root.join(MADE), &serde_json::to_string(&made)?)
}

/// The record of the build the game was started with, read again only when it was replaced.
fn made(bundle_root: &Path) -> Option<Arc<Made>> {
    type Known = (PathBuf, Stat, Arc<Made>);
    static KNOWN: Mutex<Option<Known>> = Mutex::new(None);
    let file = bundle_root.join(MADE);
    let now = stat::read(&file).ok()??;
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, _, made)) = known.as_ref().filter(|known| known.0 == file && known.1 == now) {
        return Some(made.clone());
    }
    let made: Arc<Made> = Arc::new(read_json(&file)?);
    *known = Some((file, now, made.clone()));
    Some(made)
}

/// What the running game was given so far.
struct Live {
    made: Arc<Made>,
    since: Since,
}

fn unavailable() -> Error {
    crate::error::anyhow!(t!("arknights.errors.reloadUnavailable"))
}

impl Live {
    fn read(places: &Paths, pid: u32) -> Result<Self> {
        let status = loop {
            match runtime::status(pid) {
                // A switch that waited for the start comes before the runtime is ready.
                Err(error) if error_code(&error) == Some(runtime::NO_RUNTIME) && service::is_starting(pid) => {
                    std::thread::sleep(Duration::from_millis(250));
                }
                status => break status?,
            }
        };
        ensure!(status.protocol != 1, t!("arknights.errors.reloadUnsupported"));
        let manifest = places.bundle_root.join("manifest.tsv");
        if status.protocol != runtime::PATCHES || status.pid != pid || !paths::same(&status.manifest, &manifest) {
            return Err(unavailable());
        }
        // Without a record the game was started by an older manager.
        let made = made(&places.bundle_root).ok_or_else(unavailable)?;
        let since = if status.last_patch.as_os_str().is_empty() {
            Since::default()
        } else {
            let known = files::inside(&status.last_patch, &reloads(places))
                && files::file_name(&status.last_patch) == "manifest.tsv";
            ensure!(known, t!("arknights.errors.invalidManifest"));
            files::assert_no_links(&status.last_patch)?;
            read_json(&status.last_patch.with_file_name(SINCE)).ok_or_else(unavailable)?
        };
        Ok(Self { made, since })
    }

    fn digest(&self, bundle: &str) -> Option<&str> {
        match self.since.bundles.get(bundle) {
            Some(digest) => digest.as_deref(),
            None => self.made.bundles.get(bundle).map(String::as_str),
        }
    }

    fn skipped(&self) -> &BTreeSet<String> {
        self.since.skipped.as_ref().unwrap_or(&self.made.skipped)
    }

    fn place<'a>(&'a self, bundle: &'a str) -> &'a str {
        self.since.moved.get(bundle).or_else(|| self.made.moved.get(bundle)).map_or(bundle, String::as_str)
    }
}

fn reloads(places: &Paths) -> PathBuf {
    places.bundle_root.join("reloads")
}

/// What a change is about, so that it is served even when much else is different too.
#[derive(Clone, Debug, Default)]
pub struct Concern {
    /// Ids of the Mods that were switched on or are handed over again.
    pub mods: HashSet<String>,
    pub switched_off: HashSet<String>,
    /// Those of `mods` without which there is no patch.
    pub needed: HashSet<String>,
    /// The bundles of every Mod that was switched, by the names they are bound to. The empty name
    /// stands for files that say no bundle.
    pub bundles: BTreeSet<String>,
    /// The bundles are made again although the game has them.
    pub again: bool,
}

/// One patch: which bundles change, what they are made of, and where it is kept.
struct Patch {
    /// By the names Mods are bound to, with their digests.
    bundles: BTreeMap<String, Option<String>>,
    request: Value,
    folder: PathBuf,
    /// The game that runs.
    pid: u32,
}

impl Patch {
    fn new(
        places: &Paths,
        plan: &Plan,
        pid: u32,
        live: &Live,
        wanted: &BTreeSet<String>,
        concern: &Concern,
    ) -> Result<Self> {
        let want = plan.bundles();
        let bundles: BTreeMap<_, _> =
            wanted.iter().map(|bundle| (bundle.clone(), want.get(bundle.as_str()).cloned())).collect();
        // A Mod the launch left out stays out of patches to bundles it shares, unless it is the one
        // that was asked for.
        let left_out = |id: &String| live.skipped().contains(id) && !concern.mods.contains(id);
        let mods = plan.mods.iter().filter(|supply| !left_out(&supply.id));
        let mods: Vec<_> = mods.filter_map(|supply| supply.row(|it| wanted.contains(&it.bundle))).collect();
        let places_now: BTreeSet<_> = wanted.iter().map(|bundle| live.place(bundle)).collect();
        let request = json!({
            "action": "build-bundles", "patch": true, "skipUnboundMods": true,
            "library": places.library, "bundles": places_now, "mods": mods, "approvedPairs": plan.rivals,
        });
        // A version that is made ahead is still switched off, and its folder is called otherwise then.
        let mut content = request.clone();
        for own in content["mods"].as_array_mut().into_iter().flatten().filter_map(Value::as_object_mut) {
            own.shift_remove("folder");
        }
        let key = json!([content, bundles, service::patch_conditions(places)?]);
        let key = &store::digest(js::stringify(&key).as_bytes())[..32];
        Ok(Self { bundles, request, folder: reloads(places).join(key), pid })
    }

    fn note(&self) -> Option<Note> {
        let note: Note = self.folder.join("manifest.tsv").exists().then(|| read_json(&self.folder.join(NOTE)))??;
        // Damaged files of the game may be repaired since an earlier session.
        (note.made_for == self.pid || note.skipped_mods.iter().all(SkippedMod::is_left_out)).then_some(note)
    }

    /// Makes the patch unless it is there.
    fn build(&self, places: &Paths, plan: &Plan) -> Result<Note> {
        files::assert_outside_game(&self.folder, places.game.as_deref())?;
        if let Some(note) = self.note() {
            return Ok(note);
        }
        // One that did not come to its end was never handed over.
        if self.folder.exists() {
            files::retry_locked(|| fs::remove_dir_all(&self.folder))?;
        }
        let mut request = self.request.clone();
        request["output"] = json!(self.folder);
        // A patch is made in seconds. The limit only ends tools that hang.
        let limit = Duration::from_secs(60 + 5 * self.bundles.len() as u64);
        self.finish(plan, &service::build_patch(request, Priority::User, limit)?)
    }

    fn finish(&self, plan: &Plan, built: &Value) -> Result<Note> {
        let rows = |name: &str| built[name].as_array().map(Vec::as_slice).unwrap_or_default();
        let note = Note {
            bundles: rows("bundles").len() + rows("removedBundles").len(),
            skipped_mods: Deserialize::deserialize(&built["skippedMods"]).unwrap_or_default(),
            moved: moved(plan, rows("bundles")),
            made_for: self.pid,
        };
        write_new(&self.folder.join(NOTE), &serde_json::to_string(&note)?)?;
        Ok(note)
    }
}

/// What became of a hand-over.
#[derive(Clone, Debug, Default)]
pub struct Handed {
    pub result: ReloadResult,
    /// Mods the tools left out of the patch.
    pub skipped: Vec<SkippedMod>,
    /// The game and the patch it took, to ask how far it is.
    pub sent: Option<(u32, PathBuf)>,
}

/// The bundles that are different from what the game has.
fn differences(plan: &Plan, live: &Live) -> BTreeSet<String> {
    let want = plan.bundles();
    let known = live.made.bundles.keys().chain(live.since.bundles.keys()).map(String::as_str);
    let all: BTreeSet<&str> = known.chain(want.keys().copied()).collect();
    let changed = |bundle: &&str| want.get(bundle).map(String::as_str) != live.digest(bundle);
    all.into_iter().filter(changed).map(str::to_owned).collect()
}

/// Gives the game what changed. Without a running game there is nothing to do.
pub fn hand_over(plan: &Plan, concern: &Concern) -> Result<Handed> {
    let places = service::paths();
    let Some(pid) = runtime::process()? else { return Ok(Handed::default()) };
    files::assert_outside_game(&places.bundle_root, places.game.as_deref())?;
    let mut live = Live::read(&places, pid)?;
    let loose = concern.bundles.contains("");
    let next_start = ReloadResult { next_start: true, ..ReloadResult::default() };
    let want = plan.bundles();
    // Every bundle that is replaced has to be made or found, and the game checks it. Those made again
    // can be the game's own with enlarged pictures, which no Mod has a part in.
    let again = |bundle: &String| concern.again && concern.bundles.contains(bundle);
    let cost = |bundles: &BTreeSet<String>| {
        bundles.iter().filter(|bundle| want.contains_key(bundle.as_str()) || again(bundle)).count()
    };
    let mut wanted = differences(plan, &live);
    if cost(&wanted) > MOST && !live.since.bundles.is_empty() && component::supports("launch-state-v1") {
        // Most of it may be what the game was started with. It still has that at hand.
        let start = Live { made: live.made.clone(), since: Since::default() };
        let left = differences(plan, &start);
        if cost(&left) <= MOST {
            runtime::restore(pid)?;
            (live, wanted) = (start, left);
        }
    }
    let own = || concern.bundles.iter().filter(|bundle| !bundle.is_empty()).cloned();
    if cost(&wanted) > MOST {
        // Other changes wait for the next start. This one goes through on its own.
        wanted = own().filter(|bundle| wanted.contains(bundle)).collect();
    }
    if concern.again {
        wanted.extend(own());
    }
    if cost(&wanted) > MOST {
        return Ok(Handed { result: next_start, ..Handed::default() });
    }
    if wanted.is_empty() {
        let result = if loose { next_start } else { ReloadResult::default() };
        return Ok(Handed { result, ..Handed::default() });
    }
    let patch = Patch::new(&places, plan, pid, &live, &wanted, concern)?;
    let note = patch.build(&places, plan)?;
    let (left_out, damaged): (Vec<_>, Vec<_>) = note.skipped_mods.iter().partition(|it| it.is_left_out());
    let refused: Vec<_> = left_out.iter().filter(|it| concern.needed.contains(&it.r#mod)).collect();
    if let Some(first) = refused.first() {
        let ids = refused.iter().map(|it| it.r#mod.clone()).collect();
        return Err(LeftOut { ids, reason: first.cause().sentence() }.into());
    }
    let mut skipped = live.skipped().clone();
    skipped.retain(|id| !concern.mods.contains(id));
    skipped.extend(left_out.iter().map(|it| it.r#mod.clone()));
    let mut since = live.since;
    since.bundles.extend(patch.bundles.clone());
    since.moved.extend(note.moved.clone());
    since.skipped = Some(skipped);
    write_new(&patch.folder.join(SINCE), &serde_json::to_string(&since)?)?;
    let manifest = patch.folder.join("manifest.tsv");
    let taken = match runtime::reload(pid, &manifest) {
        Ok(status) => status.has_taken(&manifest),
        // A lost answer is recoverable: the runtime names the last patch it took.
        Err(error) => match runtime::status(pid) {
            Ok(status) if status.has_taken(&manifest) => true,
            _ => return Err(error),
        },
    };
    ensure!(taken, t!("arknights.errors.reloadUnavailable"));
    let result = ReloadResult {
        auto_reloaded: true,
        bundle_count: note.bundles,
        next_start: loose,
        game_file_damaged: !damaged.is_empty(),
        ..ReloadResult::default()
    };
    Ok(Handed { result, skipped: note.skipped_mods, sent: Some((pid, manifest)) })
}

/// How far the game is with a patch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    /// It is shown, or something else took its place. `refresh`: a page has to be opened again.
    Shown { refresh: bool },
    /// The game is loading, or draws nothing because it is minimized.
    Waiting,
}

/// Asks the game until it has shown a patch, at most for `patience`.
pub fn settled((pid, manifest): &(u32, PathBuf), patience: Duration) -> Progress {
    let start = Instant::now();
    let mut pause = Duration::from_millis(60);
    loop {
        std::thread::sleep(pause);
        let Ok(status) = runtime::status(*pid) else { return Progress::Shown { refresh: false } };
        // A later patch took its place and answers for itself.
        if !status.has_taken(manifest) {
            return Progress::Shown { refresh: false };
        }
        if status.patch.waiting == 0 {
            return Progress::Shown { refresh: status.patch.left + status.patch.failed > 0 };
        }
        if start.elapsed() > patience {
            return Progress::Waiting;
        }
        pause = (pause * 2).min(Duration::from_millis(if patience > Duration::from_secs(10) { 1500 } else { 400 }));
    }
}

/// Makes a patch ahead for another choice of versions. False when there is nothing to make.
pub(super) fn prepare(plan: &Plan, concern: &Concern) -> Result<bool> {
    let places = service::paths();
    let Some(pid) = runtime::process()? else { return Ok(false) };
    let live = Live::read(&places, pid)?;
    let wanted = differences(plan, &live);
    let missing =
        |bundle: &String| places.game.as_deref().is_some_and(|game| game_bundles::unlisted(game, live.place(bundle)));
    if wanted.is_empty() || wanted.len() > MOST || wanted.iter().any(missing) {
        return Ok(false);
    }
    let patch = Patch::new(&places, plan, pid, &live, &wanted, concern)?;
    if patch.note().is_some() {
        return Ok(false);
    }
    let mut request = patch.request.clone();
    let set = json!({ "id": files::file_name(&patch.folder), "bundles": request["bundles"].take(), "mods": request["mods"].take() });
    request["action"] = "prepare".into();
    request["output"] = json!(reloads(&places));
    request["sets"] = json!([set]);
    let answer = service::build_patch(request, Priority::Background, Duration::from_secs(180))?;
    match answer["sets"].as_array().and_then(|sets| sets.first()) {
        Some(built) => patch.finish(plan, built).map(|_| true),
        None => bail!("{}", answer["failed"][0]["error"].as_str().unwrap_or("the tools prepared nothing")),
    }
}

/// What [`look`] found.
#[derive(Debug)]
pub enum Looked {
    Nothing,
    /// Another operation has the library.
    Later,
    /// So many bundles that a build of the library is the same work.
    Much,
    Bundles {
        /// The bundles with the digests of what goes into them, by the names Mods are bound to.
        seen: BTreeMap<String, Option<String>>,
        /// Their names in the game.
        places: HashSet<String>,
        /// Their pages that are not enlarged yet.
        pages: Value,
    },
}

/// Makes the bundles that are different from those of the library's last build and were not `seen`
/// since. The tools keep them, so that the next build finds them finished.
pub(super) fn look(
    plan: &Plan,
    seen: &BTreeMap<String, Option<String>>,
    work: impl FnOnce(&Value) -> Result<Value>,
) -> Result<Looked> {
    let places = service::paths();
    let Some(made) = made(&places.bundle_root) else { return Ok(Looked::Much) };
    let live = Live { made, since: Since { bundles: seen.clone(), ..Since::default() } };
    let mut wanted = differences(plan, &live);
    if let Some(game) = &places.game {
        wanted.retain(|bundle| !game_bundles::unlisted(game, live.place(bundle)));
    }
    if wanted.is_empty() {
        return Ok(Looked::Nothing);
    }
    if wanted.len() > MOST {
        return Ok(Looked::Much);
    }
    let patch = Patch::new(&places, plan, 0, &live, &wanted, &Concern::default())?;
    let mut request = patch.request;
    let set = json!({ "id": LOOKED, "bundles": request["bundles"].take(), "mods": request["mods"].take() });
    request["action"] = "prepare".into();
    request["output"] = json!(reloads(&places));
    request["sets"] = json!([set]);
    let answer = work(&request);
    let _ = fs::remove_dir_all(reloads(&places).join(LOOKED));
    let answer = answer?;
    let Some(built) = answer["sets"].as_array().and_then(|sets| sets.first()) else {
        bail!("{}", answer["failed"][0]["error"].as_str().unwrap_or("the tools prepared nothing"))
    };
    let names = wanted.iter().map(|bundle| live.place(bundle).to_lowercase()).collect();
    Ok(Looked::Bundles { seen: patch.bundles, places: names, pages: built["missingTextures"].clone() })
}

/// Removes patches that were not used for long. Only while no game runs, which reads them.
pub(super) fn tidy(bundle_root: &Path) {
    let root = bundle_root.join("reloads");
    let children = files::read_folder(&root).unwrap_or_default().into_iter();
    let folders = children.filter(|child| child.kind == Kind::Folder).map(|child| root.join(child.name));
    // Handing a patch over writes into its folder.
    let used = |folder: &Path| {
        let file = fs::metadata(folder.join(SINCE)).or_else(|_| fs::metadata(folder.join(NOTE)));
        file.ok()?.modified().ok()
    };
    let mut found: Vec<(Option<SystemTime>, PathBuf)> = folders.map(|folder| (used(&folder), folder)).collect();
    found.sort_by_key(|(time, _)| std::cmp::Reverse(*time));
    let is_old = |time: &Option<SystemTime>| time.is_none_or(|time| time.elapsed().is_ok_and(|age| age > KEPT_FOR));
    for (at, (time, folder)) in found.iter().enumerate() {
        if at >= KEPT || is_old(time) {
            let _ = fs::remove_dir_all(folder);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::arknights::plan;

    #[test]
    fn moved_bundles_are_found_by_what_went_into_them() {
        let folder = tempfile::tempdir().unwrap();
        let library = paths::resolve(folder.path());
        let own = library.join("operator").join("one");
        fs::create_dir_all(&own).unwrap();
        let row = |file: &str, bundle: &str| {
            fs::write(own.join(file), file).unwrap();
            json!({ "file": file, "target": file, "bundle": bundle })
        };
        let manifest =
            json!({ "schemaVersion": 1, "resources": [row("a.png", "old/a.ab"), row("b.png", "kept/b.ab")] });
        fs::write(own.join(files::RESOURCE_MANIFEST), manifest.to_string()).unwrap();
        let entry = plan::ModEntry { path: own.clone(), name: "operator/one".into() };
        let plan = plan::read(&library, vec![entry], None).unwrap();
        let id = &plan.mods[0].id;
        let rows = [
            json!({ "logical": "new/a.ab", "inputs": [format!("{id}/a.png")] }),
            json!({ "logical": "kept/b.ab", "inputs": [format!("{id}/b.png")] }),
        ];
        assert_eq!(moved(&plan, &rows), BTreeMap::from([("old/a.ab".to_owned(), "new/a.ab".to_owned())]));
    }
}
