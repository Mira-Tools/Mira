//! Building the game bundles, checking them against a game update, and launching.
//!
//! The work of a launch follows what changed since the last one. Nothing changed: no file is
//! read. A Mod changed: its bundles are built and verified, and nothing else is read, written or
//! linked. Bundles are built in the folder that holds them for that reason; a folder being built
//! in has no manifest and its state says so, until the build is verified. The tools read the files
//! of the library itself.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs,
    io::Read as _,
    sync::{Arc, LazyLock, Mutex, PoisonError},
    time::{Duration, Instant},
};

use regex::Regex;

use super::{
    super::{
        GAME,
        bundle_cache::{self, BuildState, Target},
        catalogue_cache,
        component, cursor, enhance, files, game_bundles,
        launch_option::{self, LaunchOption},
        layout::write_new,
        plan::{self, Plan},
        preview_worker::{self, Priority},
        problems, quality, reload, runtime, skeletons,
        stat::{self, Stat},
        worker::{self, INPUT_CHANGED, Run},
    },
    BindingCheck, Launched, Paths, PreparedLoader, SkippedMod,
    enabled::{current_plan, read_plan},
    follow,
    library::{initialize, paths},
    state::{self, Busy},
};
use crate::{
    mods::store,
    prelude::*,
    support::{
        js,
        logger::{self, Area, Level},
    },
};

const BUILD_STATE: &str = ".qaqr-build-state.json";
const BINDING_CHECK: &str = "binding-check.json";
const GENERATED: &str = ".qaqr-generated";
/// The name of a copy of the Mods an earlier version had not finished.
pub(in super::super) const STAGE: &str = "DISABLE_QAQR_stage_";
/// The code of an error when no game is configured.
pub const GAME_MISSING: &str = "gameMissing";
/// How long a build may go without a word. It has no overall limit, since a large library takes
/// longer than any fixed one on a slow machine.
const SILENCE: Duration = Duration::from_secs(15 * 60);

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// `ArknightsTools.exe`, verified.
pub fn worker_path() -> Result<PathBuf> {
    component::resolve_file(component::WORKER)
}

/// The installed tools, by their program: a catalogue read by other tools is read again.
pub fn tools_stamp() -> String {
    let package = component::package().ok();
    package.and_then(|package| package.manifest["files"][component::WORKER].as_str().map(str::to_owned)).unwrap_or_default()
}

pub fn supports_capability(name: &str) -> bool {
    component::supports(name)
}

/// Whether the enhanced pictures of the game itself are on.
pub fn original_hd() -> bool {
    LaunchOption::OriginalHd.is_enabled()
}

/// Sends one request to `ArknightsTools.exe` and waits for its answer. Tools that stay answer it,
/// apart from builds of the library.
/// The job that makes resources before a start.
pub const BUILD: &str = "arknights-build";

/// Whether the game is being prepared. A switch waits for the end of it.
pub fn is_building() -> bool {
    jobs::list().iter().any(|job| job.kind == BUILD && job.status == jobs::JobStatus::Running)
}

pub fn run_worker(request: &Value, cancel: Option<&CancelToken>) -> Result<Value> {
    let is_build = matches!(request["action"].as_str(), Some("build-bundles" | "prepare"));
    #[cfg(test)]
    let is_build = is_build || worker::fake::answering().is_some();
    if !is_build && cancel.is_none() && component::supports("serve-all-v1") {
        return preview_worker::request(request.clone(), Priority::User);
    }
    ask_worker(request, cancel, None)
}

/// The builder and the loader's subsequent check share one cancel button.
fn job_token(job: &JobHandle) -> CancelToken {
    let token = CancelToken::new();
    let stop = token.clone();
    job.on_cancel(move || stop.cancel());
    token
}

/// What every build is told: where things are kept and how pictures are enlarged.
pub(super) fn complete_build(request: Value) -> Value {
    let places = paths();
    let mut all = json!({
        "runtime": text(&places.root),
        "gamePath": places.game.as_deref().map(text).unwrap_or_default(),
        "quality": quality::read(),
        "originalHD": original_hd(),
        "limits": enhance::limits(),
    });
    if let (Value::Object(all), Value::Object(own)) = (&mut all, request) {
        all.extend(own);
    }
    all
}

/// Makes a patch or prepares one, with tools that stay for the next.
pub(in super::super) fn build_patch(request: Value, priority: Priority, limit: Duration) -> Result<Value> {
    #[cfg(test)]
    if worker::fake::answering().is_some() {
        return run_worker(&request, None);
    }
    let built = if component::supports("serve-all-v1") {
        let mut request = complete_build(request);
        request["gameVersion"] = json!(paths().game.as_deref().map(catalogue_cache::key));
        preview_worker::build(request, priority, limit)?
    } else {
        run_worker(&request, None)?
    };
    log_bundle_counts(&built, None);
    Ok(built)
}

/// What a patch depends on beside the Mods in it.
pub(in super::super) fn patch_conditions(places: &Paths) -> Result<Value> {
    let revision = places.game.as_deref().map(game_revision).unwrap_or_default();
    Ok(json!([build_generation()?, revision, enhance::revision()]))
}

fn ask_worker(request: &Value, cancel: Option<&CancelToken>, job: Option<&JobHandle>) -> Result<Value> {
    // QAQR-PROGRESS <phase> <done> <total>, one for each bundle.
    static PROGRESS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^QAQR-PROGRESS\t([0-9A-Za-z_]+)\t([0-9]+)\t([0-9]+)$").expect("a valid pattern")
    });
    let build = request["action"] == "build-bundles";
    let request = if build || request["action"] == "prepare" { complete_build(request.clone()) } else { request.clone() };
    #[cfg(test)]
    if let Some(tools) = worker::fake::tools() {
        return worker::read_answer(tools.worker(&request)?);
    }
    // A build of the library reports every bundle. A patch for the running game concerns a few.
    let reporting = build && request["patch"] != true;
    let mut on_line = |line: &str| {
        let Some(job) = job else { return };
        match PROGRESS.captures(line) {
            Some(found) => {
                let phase = JobProgress::phase(format!("downloads.jobs.phases.{}", &found[1]));
                job.progress(phase.of(found[2].parse().unwrap_or(0), found[3].parse().unwrap_or(0)));
            }
            None => job.log(line),
        }
    };
    let answer = worker::run(Run {
        program: &worker_path()?,
        measure: match (build, reporting, request["dryRun"].as_bool()) {
            (false, _, _) => None,
            (_, _, Some(true)) => Some("bindings"),
            (_, true, _) => Some("build"),
            _ => Some("reload"),
        },
        arguments: &[],
        input: js::stringify(&request),
        timeout: if reporting { SILENCE } else { Duration::from_secs(180) },
        reporting,
        // The index of a full build lists every input and page of all bundles.
        max_output: if build { 256 << 20 } else { 8 << 20 },
        cancel,
        on_line: Some(&mut on_line),
    })?;
    if answer.output.iter().all(u8::is_ascii_whitespace) {
        static MISSING: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r#"ModuleNotFoundError: No module named ['"]([^'"]+)['"]"#).expect("a valid pattern")
        });
        if let Some(missing) = MISSING.captures(&answer.errors) {
            bail!(t!("arknights.errors.workerDependencyMissing", name = &missing[1]));
        }
        let code = answer.code.map_or_else(|| "?".to_owned(), |code| code.to_string());
        bail!(t!("arknights.errors.workerExited", code = code));
    }
    worker::read_answer(serde_json::from_slice(&answer.output)?)
}

/// Ends the tools that still run, when the manager exits. A stopped build keeps its bundles.
pub fn shutdown() {
    enhance::stop();
    worker::stop_all();
    super::super::preview_worker::stop();
}

/// The version of the game's newest bundles, empty when unknown: the newest list of hot updates,
/// as the tools pick it.
pub fn game_version(game: &Path) -> String {
    game_revision(game).0
}

type Revision = (String, Option<String>);

fn game_revision(game: &Path) -> Revision {
    let data = game.parent().unwrap_or(game).join("Arknights_Data");
    let [downloaded, installed] = ["PersistentData/Bundles", "StreamingAssets/AB/Windows"]
        .map(|root| listed_version(&files::join(&data, root).join("hot_update_list.json")).unwrap_or_default());
    if game_bundles::older(&downloaded.0, &installed.0) { installed } else { downloaded }
}

fn listed_version(file: &Path) -> Option<Revision> {
    static KNOWN: Mutex<Option<HashMap<PathBuf, (Stat, Revision)>>> = Mutex::new(None);
    // The standard lists identify the resource manifest in their first entry.
    static VERSION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"^\s*\{\s*"versionId"\s*:\s*"([^"\\]+)"\s*,\s*"abInfos"\s*:\s*\[\s*\{\s*"name"\s*:\s*"([0-9A-Fa-f]{32}\.idx)""#)
            .expect("a valid pattern")
    });
    let known = || KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    let now = stat::read(file).ok()??;
    if let Some((_, version)) = known().get_or_insert_default().get(file).filter(|(stat, _)| *stat == now) {
        return Some(version.clone());
    }
    let mut input = fs::File::open(file).ok()?;
    let mut head = Vec::with_capacity(256);
    input.by_ref().take(256).read_to_end(&mut head).ok()?;
    // Most lists start with the version. If a client writes its fields in a
    // different order, let serde skip the large file list without storing it.
    let version = if let Some(found) = VERSION.captures(&String::from_utf8_lossy(&head)) {
        (found[1].to_owned(), Some(found[2].to_ascii_lowercase()))
    } else {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Header {
            version_id: Value,
            manifest_name: Option<String>,
        }
        input.read_to_end(&mut head).ok()?;
        let header: Header = serde_json::from_slice(head.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&head)).ok()?;
        (game_bundles::version_text(header.version_id)?, header.manifest_name.map(|name| name.to_ascii_lowercase()))
    };
    known().get_or_insert_default().insert(file.to_path_buf(), (now, version.clone()));
    Some(version)
}

/// What the bundles are built with: the generation of the tools and the choice of enhancements.
fn build_generation() -> Result<String> {
    let base = bundle_cache::build_generation(&component::package()?.manifest);
    let quality = quality::read();
    let custom = quality.mode != quality::HdMode::default()
        || !quality.disabled_operators.is_empty()
        || !quality.disabled_parts.is_empty();
    let stock = if quality.enabled && original_hd() { "+stock" } else { "" };
    let choice = if quality.enabled { json!(quality) } else { json!(false) };
    let signature = store::digest(js::stringify(&choice).as_bytes());
    Ok(if custom { format!("{base}{stock}+{}", &signature[..16]) } else { format!("{base}{stock}") })
}

/// Tools that let a Mod do without the effect textures an update took out of its bundle.
fn partial_bindings() -> bool {
    component::supports("partial-bindings-v1")
}

const MATCHING_FILES: &str = "matching-bundle-files-v1";

/// Says which Mods a build left out, of a single one also why, and whether files of the game are
/// damaged. The list with the reasons is a page of its own.
fn skipped_notice(plan: &Plan, skipped: &[SkippedMod], checked: bool) -> Option<String> {
    let names = problems::names(plan);
    let (left_out, damaged): (Vec<_>, Vec<_>) = skipped.iter().partition(|it| it.is_left_out());
    let mut all: Vec<&str> = plan.refused.iter().map(|refused| refused.entry.name.as_str()).collect();
    all.extend(left_out.iter().map(|it| *names.get(it.r#mod.as_str()).unwrap_or(&it.r#mod.as_str())));
    let mut said = Vec::new();
    if let [name] = all[..] {
        let refused = plan.refused.first().map(|refused| refused.reason.clone());
        let reason = refused.or_else(|| left_out.first().map(|it| it.cause().sentence())).unwrap_or_default();
        said.push(t!("desktop.arknights.problems.one", name = name, reason = reason));
    } else if !all.is_empty() {
        let more = if all.len() > 3 { "…" } else { "" };
        let shown = format!("{}{more}", all[..all.len().min(3)].join(&t!("common.listSeparator")));
        let key = if checked { "arknights.checkedSkippedMods" } else { "arknights.skippedMods" };
        said.push(t!(key, count = all.len(), names = shown));
    }
    let bundles: BTreeSet<_> = damaged.iter().flat_map(|it| it.cause().names).collect();
    if !bundles.is_empty() {
        said.push(t!("desktop.arknights.problems.gameFiles", count = bundles.len()));
    }
    (!said.is_empty()).then(|| said.join("\n"))
}

fn skipped_mods(built: &Value) -> Vec<SkippedMod> {
    Deserialize::deserialize(&built["skippedMods"]).unwrap_or_default()
}

fn has_game(places: &Paths) -> Option<&Path> {
    let named = |game: &&Path| game.file_name().is_some_and(|name| name.eq_ignore_ascii_case("Arknights.exe"));
    places.game.as_deref().filter(named).filter(|game| game.exists())
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedCheck {
    signature: String,
    skipped_mods: Vec<SkippedMod>,
    checked_at: String,
}

impl SavedCheck {
    fn answer(self) -> BindingCheck {
        BindingCheck {
            checked: true,
            notice: super::current_plan().ok().and_then(|plan| skipped_notice(&plan, &self.skipped_mods, true)),
            signature: self.signature,
            skipped_mods: self.skipped_mods,
        }
    }
}

/// A check is made again when the game's bundles or the tools change; a build in between records
/// its own result.
fn binding_signature(game: &Path) -> Result<String> {
    let (version, manifest) = game_revision(game);
    let mut parts = vec![text(game).to_lowercase(), version, build_generation()?];
    parts.extend(manifest);
    if partial_bindings() {
        parts.push("partial".into());
    }
    if component::supports(MATCHING_FILES) {
        parts.push(MATCHING_FILES.into());
    }
    Ok(store::digest(js::stringify(&parts).as_bytes()))
}

fn record_binding_check(root: &Path, signature: String, skipped_mods: Vec<SkippedMod>) -> SavedCheck {
    let state = SavedCheck { signature, skipped_mods, checked_at: plan::now() };
    // One that cannot be written is made again next time.
    if let Ok(text) = serde_json::to_string(&state) {
        let _ = fs::write(root.join(BINDING_CHECK), text);
    }
    state
}

/// After a game update, tries the full build without writing it, to name the Mods the next
/// launch would leave out. It neither waits for nor blocks other operations.
pub fn check_bindings() -> BindingCheck {
    // Whoever asks meanwhile gets the answer of the first.
    static TURN: Mutex<()> = Mutex::new(());
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    try_bindings().unwrap_or_else(|error| {
        warn!("Arknights bindings: {error:#}");
        None
    })
    .map(SavedCheck::answer)
    .unwrap_or_default()
}

fn try_bindings() -> Result<Option<SavedCheck>> {
    let places = paths();
    let Some(game) = has_game(&places) else { return Ok(None) };
    if worker_path().is_err() || !component::supports("binding-check-v1") {
        return Ok(None);
    }
    let signature = binding_signature(game)?;
    let saved = fs::read(places.root.join(BINDING_CHECK)).ok();
    let saved = saved.and_then(|bytes| serde_json::from_slice::<SavedCheck>(&bytes).ok());
    if let Some(saved) = saved.filter(|saved| saved.signature == signature) {
        return Ok(Some(saved));
    }
    if state::is_busy() {
        return Ok(None);
    }
    let plan = read_plan()?;
    if plan.mods.is_empty() {
        return Ok(None);
    }
    let is_same = || Ok::<_, Error>(paths() == places && binding_signature(game)? == signature);
    let target = Target {
        generation: build_generation()?,
        game_path: text(game),
        resource_fingerprint: plan.fingerprint(),
        ..Target::default()
    };
    let mut request = plan.request(&places.library);
    request["action"] = "build-bundles".into();
    request["dryRun"] = true.into();
    if bundle_cache::evaluate(read_state(&places).as_ref(), &target).reusable {
        request["cacheDirectory"] = text(&places.bundle_root).into();
    }
    let job = JobSpec::new("arknights-check", "downloads.jobs.kinds.arknightsCheck");
    let checked = jobs::track(job, |job| ask_worker(&request, Some(&job_token(job)), Some(job)))?;
    if !is_same()? {
        return Ok(None);
    }
    let skipped = skipped_mods(&checked);
    problems::record(&plan, &skipped, &checked["adaptedMods"], true);
    Ok(Some(record_binding_check(&places.root, signature, skipped)))
}

fn read_state(places: &Paths) -> Option<BuildState> {
    let file = places.bundle_root.join(BUILD_STATE);
    files::assert_no_links(&file).ok()?;
    serde_json::from_slice(&fs::read(file).ok()?).ok()
}

/// How many bundles another choice of enlarging makes again, and about how many minutes that
/// takes. Nothing when it makes none.
pub fn rebuild_estimate(mode: quality::HdMode) -> Option<(usize, u64)> {
    const USUAL: u64 = 220;
    let state = read_state(&paths())?;
    let now = quality::read().mode;
    // Between the two modes only bundles with finished pictures change, one after the other.
    let all = (now == quality::HdMode::Off) != (mode == quality::HdMode::Off);
    let count = state.bundle_count.filter(|count| all && *count > 0)?;
    let time = count as u64 * state.bundle_time.unwrap_or(USUAL);
    Some((count, time.div_ceil(60_000)))
}

fn check_bundles(manifest: &Path, cancel: Option<&CancelToken>) -> Result<Value> {
    let manifest = text(manifest);
    let mut arguments = vec!["--check", "--manifest", &manifest];
    if component::supports("incremental-bundle-validation-v1") {
        arguments.push("--changed-only");
    }
    component::run_native_with_cancel(&arguments, cancel)
}

type Start<'a> = &'a dyn Fn(&Path) -> Result<Value>;

/// Builds what a launch needs. The work follows what changed since the last one.
pub fn prepare_loader() -> Result<PreparedLoader> {
    let _busy = Busy::launch()?;
    prepare(None, None).map(|(prepared, _)| prepared)
}

/// Takes in enlarged pictures that were finished since the last build.
pub(in super::super) fn refresh_build() -> Result<()> {
    let _busy = Busy::operation()?;
    let token = CancelToken::new();
    state::with(|state| state.refresh = Some(token.clone()));
    let done = prepare(None, Some(&token));
    state::with(|state| state.refresh = None);
    done.map(drop)
}

/// Lists the pages of what changed since the library's last build, without going through the rest.
pub(in super::super) fn look_at_changes(seen: &BTreeMap<String, Option<String>>) -> Result<reload::Looked> {
    let Ok(_busy) = Busy::operation() else { return Ok(reload::Looked::Later) };
    let token = CancelToken::new();
    state::with(|state| state.refresh = Some(token.clone()));
    let found = current_plan().and_then(|plan| reload::look(&plan, seen, |request| run_worker(request, Some(&token))));
    state::with(|state| state.refresh = None);
    found
}

/// `start`, when given, launches a build that did not change; its answer is returned too. The
/// loader verifies the same manifest for a launch as for a check. `refresh` ends a build that is
/// only made for pictures that were enlarged.
fn prepare(start: Option<Start<'_>>, refresh: Option<&CancelToken>) -> Result<(PreparedLoader, Option<Value>)> {
    let places = paths();
    let game = has_game(&places).ok_or_else(|| coded(GAME_MISSING, t!("arknights.errors.gameMissing")))?;
    ensure!(!runtime::is_running(), t!("arknights.errors.gameRunning"));
    ensure!(component::supports("explicit-resources-v1"), t!("arknights.errors.componentInvalid"));
    initialize();
    if let Err(error) = cursor::settle() {
        // The game starts with its cursor as it is, and the next start tries again.
        warn!("Arknights cursor: {error:#}");
    }
    let mut plan = read_plan()?;
    let (game_version, game_manifest) = game_revision(game);
    let mut target = Target {
        generation: build_generation()?,
        game_path: text(game),
        game_version,
        game_manifest,
        partial_bindings: partial_bindings(),
        matching_bundle_files: component::supports(MATCHING_FILES),
        resource_fingerprint: plan.fingerprint(),
        enhanced: enhance::revision(),
    };
    let previous = places.root.join("PC-Bundles.previous");
    for folder in [&places.bundle_root, &previous] {
        files::assert_outside_game(folder, Some(game))?;
        ensure!(!folder.exists() || folder.join(GENERATED).exists(), t!("arknights.errors.unowned"));
    }
    let manifest = places.bundle_root.join("manifest.tsv");
    let prepared = |plan: &Plan, state: &BuildState, cached: bool| -> Result<PreparedLoader> {
        let skipped_mods = state.skipped_mods.clone().unwrap_or_default();
        Ok(PreparedLoader {
            path: component::resolve_file("loader/ArkLoader.exe")?,
            manifest: manifest.clone(),
            bundle_count: state.bundle_count.unwrap_or(0),
            resource_count: state.resource_count.unwrap_or(0),
            built_count: if cached { 0 } else { state.built_count.unwrap_or(0) },
            notice: skipped_notice(plan, &skipped_mods, false),
            skipped_mods,
            cached,
        })
    };
    let cached = read_state(&places);
    let mut verdict = bundle_cache::evaluate(cached.as_ref(), &target);
    let takes_in = cached.as_ref().is_some_and(|state| state.enhanced != target.enhanced);
    if refresh.is_some() && (takes_in || enhance::is_unlisted()) {
        verdict.unchanged = false;
    }
    if let Some(state) = cached.as_ref().filter(|_| verdict.unchanged) {
        // New loaders tell a failed verification, after which a build is safe, from an error after
        // the launch began.
        let start = start.filter(|_| component::supports("manifest-error-v1"));
        let result = start.map_or_else(|| check_bundles(&manifest, None), |start| start(&manifest));
        match result {
            Ok(answer) => {
                logger::event(
                    Area::Mod,
                    Level::Info,
                    t!("desktop.arknights.cachedStats"),
                    json!({
                        "game": GAME, "reusedBundles": state.bundle_count, "builtBundles": 0,
                        "verifiedFiles": answer["verifiedFiles"], "verifiedBytes": answer["verifiedBytes"],
                    }),
                );
                bundle_cache::discard(&[vec![previous], bundle_cache::leftover_builds(&places.root)].concat());
                retire_copies(&places);
                return Ok((prepared(&plan, state, true)?, start.map(|_| answer)));
            }
            Err(error) if start.is_some() && error_code(&error) != Some(component::INVALID_MANIFEST) => {
                return Err(error);
            }
            Err(_) => {}
        }
    }
    // A matching state reaches this point only if the loader refused its manifest.
    let reasons = rebuild_reasons(cached.as_ref(), &target, verdict.unchanged);
    logger::event(
        Area::Mod,
        Level::Info,
        t!("desktop.arknights.buildStarted"),
        json!({ "game": GAME, "reasons": reasons, "cacheCompatible": verdict.reusable }),
    );
    let title = if refresh.is_some() { "desktop.arknights.hd.takingIn" } else { "downloads.jobs.kinds.arknightsBuild" };
    let job = JobSpec::new(if refresh.is_some() { "arknights-refresh" } else { BUILD }, title);
    let state = jobs::track(job, |job| {
        let token = job_token(job);
        if let Some(refresh) = refresh {
            let stop = token.clone();
            refresh.on_cancel(move || stop.cancel());
        }
        let built = build(&places, &plan, &target, verdict.reusable, &previous, job, &token);
        if built.as_ref().err().and_then(error_code) != Some(INPUT_CHANGED) {
            return built;
        }
        // A Mod was edited meanwhile. What is there now is built, and what is finished stays.
        plan = read_plan()?;
        target.resource_fingerprint = plan.fingerprint();
        build(&places, &plan, &target, true, &previous, job, &token)
    })
    .inspect_err(|error| {
        logger::event(
            Area::Mod,
            Level::Warn,
            t!("desktop.arknights.buildFailed"),
            json!({ "game": GAME, "reasons": reasons, "error": error.to_string() }),
        )
    })?;
    Ok((prepared(&plan, &state, false)?, None))
}

fn rebuild_reasons(state: Option<&BuildState>, target: &Target, rejected: bool) -> Vec<&'static str> {
    let Some(state) = state else { return vec!["noBuildState"] };
    if rejected {
        return vec!["manifestRejected"];
    }
    if state.building {
        return vec!["interruptedBuild"];
    }
    let mut reasons = Vec::new();
    if state.build_generation.as_deref() != Some(target.generation.as_str()) {
        reasons.push("builderOrQualityChanged");
    }
    if state.game_path != target.game_path {
        reasons.push("gamePathChanged");
    }
    if state.game_version.as_deref().unwrap_or_default() != target.game_version || state.game_manifest != target.game_manifest {
        reasons.push("gameUpdated");
    }
    if state.resource_fingerprint.as_deref() != Some(target.resource_fingerprint.as_str()) {
        reasons.push("modsChanged");
    }
    if state.enhanced != target.enhanced {
        reasons.push("picturesEnlarged");
    }
    if state.skipped_mods.iter().flatten().any(|skipped| !skipped.is_left_out()) {
        reasons.push("gameFilesDamaged");
    }
    if reasons.is_empty() {
        reasons.push("retrySkippedMods");
    }
    reasons
}

fn build(
    places: &Paths,
    plan: &Arc<Plan>,
    target: &Target,
    reusable: bool,
    previous: &Path,
    job: &JobHandle,
    token: &CancelToken,
) -> Result<BuildState> {
    let root = &places.bundle_root;
    let before = read_state(places).and_then(|state| state.bundle_time);
    // Bundles of another generation are of no use to this one.
    if !reusable && root.exists() {
        files::retry_locked(|| fs::remove_dir_all(root))?;
    }
    fs::create_dir_all(root)?;
    fs::write(root.join(GENERATED), "arknights-bundles-v1")?;
    let write_state = |state: &BuildState| write_new(&root.join(BUILD_STATE), &serde_json::to_string(state)?);
    write_state(&BuildState { bundle_time: before, ..bundle_cache::started(target) })?;
    let mut request = plan.request(&places.library);
    request["action"] = "build-bundles".into();
    request["output"] = text(root).into();
    request["skipUnboundMods"] = true.into();
    // A build stopped from the task list is taken up where it stopped by the next one, as after a quit.
    let began = Instant::now();
    let built = ask_worker(&request, Some(token), Some(job))?;
    job.progress(JobProgress::phase("desktop.arknights.verifyingBundles"));
    let (version, manifest) = game_revision(Path::new(&target.game_path));
    let same = build_generation()? == target.generation
        && version == target.game_version
        && manifest == target.game_manifest;
    ensure!(same, t!("desktop.arknights.errors.gameChanged"));
    let skipped = skipped_mods(&built);
    let index = json!({ "schemaVersion": 1, "bundles": built["bundles"], "skippedMods": skipped });
    write_new(&root.join("bundle-index.json"), &index.to_string())?;
    let _ = fs::remove_file(root.join("bundle-index.partial.jsonl"));
    reload::record_build(root, plan, &built)?;
    let checked = check_bundles(&root.join("manifest.tsv"), Some(token))?;
    let count = |name: &str| built[name].as_u64().unwrap_or(0) as usize;
    let made = count("bundleCount").saturating_sub(count("reusedBundleCount"));
    let state = BuildState {
        built_count: Some(made),
        // Of a few bundles the time is that of looking for them.
        bundle_time: (made >= 50).then(|| began.elapsed().as_millis() as u64 / made as u64).or(before),
        ..bundle_cache::record(target, count("bundleCount"), count("resourceCount"), skipped.clone())
    };
    write_state(&state)?;
    log_bundle_counts(&built, Some(&checked));
    problems::record(plan, &skipped, &built["adaptedMods"], true);
    enhance::receive(&built);
    skeletons::check(plan.clone());
    bundle_cache::discard(&[vec![previous.to_path_buf()], bundle_cache::leftover_builds(&places.root)].concat());
    reload::tidy(root);
    retire_copies(places);
    // The next check makes its own when this cannot be recorded.
    if let Ok(signature) = binding_signature(Path::new(&target.game_path)) {
        record_binding_check(&places.root, signature, skipped);
    }
    Ok(state)
}

/// Earlier versions built from a copy of the enabled Mods. Once there is a build made without it,
/// the copy is of no use. Only a folder that carries the manager's own mark is removed.
///
/// The mark is among the first files to go. So the folder takes the name of an unfinished copy
/// before that: what is left when the manager ends meanwhile is known by it and goes at the next
/// start, and an earlier version, which refuses a `Resources` without the mark, makes its own again.
fn retire_copies(places: &Paths) {
    static LEFTOVER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:Resources|DISABLE_QAQR_(?:previous|stage_[0-9a-f-]{36}))$").expect("a valid pattern")
    });
    static WORK: task::Solo = task::Solo::new();
    let is_ours = |folder: &Path| {
        let marker = fs::read(folder.join(".qaqr-m4a.json")).ok();
        let marker = marker.and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
        files::assert_no_links(folder).is_ok()
            && (marker.is_some_and(|marker| marker["owner"] == "qaqr-arknights-v1")
                || files::file_name(folder).starts_with(STAGE))
    };
    let children = files::read_folder(&places.root).unwrap_or_default().into_iter();
    let folders: Vec<_> = children
        .filter(|child| child.kind == stat::Kind::Folder && LEFTOVER.is_match(&child.name))
        .map(|child| places.root.join(child.name))
        .filter(|folder| is_ours(folder))
        .collect();
    if folders.is_empty() {
        return;
    }
    // Tens of thousands of files take a while, and nobody has to wait for it.
    task::detach("arknights-old-copies", move || {
        let Some(_work) = WORK.begin() else { return };
        for folder in &folders {
            let done = take_away(folder);
            let level = if done.is_ok() { Level::Info } else { Level::Warn };
            let error = done.err().map(|error| error.to_string());
            logger::event(Area::Mod, level, t!("desktop.arknights.oldCopiesRemoved"), json!({ "game": GAME, "path": folder, "error": error }));
        }
    });
}

/// Removes a copy of the Mods under the name of an unfinished one. Links in it go, not what they
/// point at.
fn take_away(folder: &Path) -> std::io::Result<()> {
    let aside = if files::file_name(folder).starts_with(STAGE) {
        folder.to_path_buf()
    } else {
        let aside = folder.with_file_name(format!("{STAGE}{}", uuid::Uuid::new_v4()));
        files::retry_locked(|| fs::rename(folder, &aside))?;
        aside
    };
    files::retry_locked(|| fs::remove_dir_all(&aside))
}

fn log_bundle_counts(built: &Value, checked: Option<&Value>) {
    let total = built["bundleCount"].as_u64().unwrap_or(0);
    let reused = built["reusedBundleCount"].as_u64().unwrap_or(0);
    let mut details = json!({
        "game": GAME, "bundles": total, "reusedBundles": reused, "builtBundles": total.saturating_sub(reused),
        "rebuildReasons": built["rebuildReasons"], "filesHashed": built["filesRead"],
        "version": env!("CARGO_PKG_VERSION"), "buildStats": built["buildStats"],
    });
    let title = if let Some(checked) = checked {
        details["verifiedFiles"] = checked["verifiedFiles"].clone();
        details["verifiedBytes"] = checked["verifiedBytes"].clone();
        t!("desktop.arknights.buildStats")
    } else {
        t!("desktop.arknights.reloadStats")
    };
    logger::event(Area::Mod, Level::Info, title, details);
}

/// Builds what changed and starts the game through the loader.
pub fn launch() -> Result<Launched> {
    super::super::rotation::before_launch();
    let began = Instant::now();
    let _busy = Busy::launch()?;
    // Enlarging pictures and the game would share one card.
    enhance::yield_to_game();
    let options = launch_option::arguments()?;
    let start = |manifest: &Path| {
        let manifest = text(manifest);
        let mut arguments = vec!["--launch", "--manifest", &manifest];
        arguments.extend(options.iter().map(String::as_str));
        component::run_native(&arguments)
    };
    let (prepared, launched) = prepare(Some(&start), None)?;
    let answer = launched.map_or_else(|| start(&prepared.manifest), Ok)?;
    let pid = answer["pid"].as_u64().and_then(|pid| u32::try_from(pid).ok());
    if let Some(pid) = pid {
        follow::start(pid);
    }
    let launched =
        Launched { pid, notice: prepared.notice, built: prepared.built_count, seconds: began.elapsed().as_secs() };
    follow::LAUNCHED.emit(launched.clone());
    Ok(launched)
}
