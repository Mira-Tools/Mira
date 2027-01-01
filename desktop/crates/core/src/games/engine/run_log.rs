//! A record of what the engine did in the last runs of its games, for a report of a fault: the logs of the engine are
//! off unless somebody asks for them.
//!
//! While a game with our engine runs, its control channel is asked now and then for what it counts: first once the player
//! is in the world, then every few minutes, and what was heard last is kept for the end. Only numbers, versions, names of
//! features and kinds of reasons go into the file. What could name a Mod, a file, a character or a key is never read from
//! an answer. A request waits for nobody: with the channel in use the whole look is left out.

use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::Write as _,
    sync::{LazyLock, Mutex, PoisonError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde::de::DeserializeOwned;

use super::{
    Backend, Engine, packs,
    control::{SPEC, control_for},
    pipe::{Answer, Bones},
    said,
};
use crate::{
    games::{
        endfield::control_pipe::{self, Connection, Control, ControlStatus},
        settings,
    },
    install::mi_forks::write_atomic,
    prelude::*,
    support::task::Timer,
};

/// How often it is seen whether a game runs.
const LOOK: Duration = Duration::from_secs(15);
/// Between two looks into a game that is not in the world yet.
const WAIT: Duration = Duration::from_secs(30);
/// From the world to the first line.
const SETTLE: Duration = Duration::from_secs(30);
/// A game that never tells that it is in the world is written down after this.
const PATIENCE: Duration = Duration::from_secs(300);
/// Between the lines.
const EVERY: Duration = Duration::from_secs(300);
/// Between the looks that are only kept for the end. They leave out what goes through every script.
const GLANCE: Duration = Duration::from_secs(60);
const MOST_RUNS: usize = 20;

pub fn file() -> PathBuf {
    paths::data_root().join("Diagnostics").join("engine-runs.jsonl")
}

/// What the camera says. Its place in the world is left out.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Camera {
    enabled: bool,
    ready: bool,
    on: bool,
    beyond: bool,
    keyframes: u32,
    /// Microseconds for one picture.
    #[serde(skip_serializing_if = "Option::is_none")]
    cost: Option<f64>,
    /// What of the game's camera was not seen so far.
    #[serde(skip_serializing)]
    missing: Option<Value>,
}

/// What the movements count, without the works.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Motion {
    enabled: bool,
    phase: String,
    dancing: u32,
    tables: u64,
    draws: u64,
    swaps: u64,
    meshes: u32,
    rigs: u32,
    refused: u32,
    /// The sentence can begin with the name of a work.
    #[serde(skip_serializing)]
    problem: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Cast {
    actors: Vec<Actor>,
}

/// Its skeleton has a key that is the same in every run, so that is not read.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Actor {
    dancing: bool,
    state: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Matches {
    #[serde(skip_serializing)]
    generation: u32,
    remap: bool,
    disabled: Option<String>,
    meshes: u32,
    mesh_hits: u32,
    remapped: u32,
    suspected: u32,
    textures: u32,
    texture_hits: u32,
    bones: Option<Bones>,
    #[serde(skip_serializing)]
    scripts: Vec<Script>,
    #[serde(skip_serializing)]
    next: Option<u32>,
}

/// Of a script only why something in it was left alone.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Script {
    doubt: Option<String>,
}

/// A reason of the engine's without what it can be about: its words up to the first number or name of a file.
fn kind_of(reason: &str) -> String {
    let words = reason.split(|letter: char| !(letter.is_ascii_lowercase() || matches!(letter, ' ' | ',' | '_'))).next();
    let words = words.unwrap_or_default().trim_matches([' ', ',']);
    if words.is_empty() || words.len() > 80 { "other".into() } else { words.into() }
}

fn count(reasons: impl Iterator<Item = String>) -> BTreeMap<String, u32> {
    reasons.fold(BTreeMap::new(), |mut counts, reason| {
        *counts.entry(reason).or_default() += 1;
        counts
    })
}

/// Words of the engine such as the names of features and phases.
fn is_word(text: &str) -> bool {
    (1..=40).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_lowercase() || byte == b'_')
}

/// Answers of one look, each with the milliseconds it took.
struct Look<'a> {
    connection: &'a mut Connection,
    times: Map<String, Value>,
}

impl Look<'_> {
    fn ask<T: DeserializeOwned>(&mut self, name: &str, command: &str, words: &[&str]) -> Answer<T> {
        let begun = Instant::now();
        let answer = self.connection.request(command, words)?.read(&SPEC);
        let spent = begun.elapsed().as_secs_f64() * 1000. + self.times.get(name).and_then(Value::as_f64).unwrap_or_default();
        self.times.insert(name.into(), ((spent * 10.).round() / 10.).into());
        answer
    }

    fn matches(&mut self) -> Answer<Value> {
        let mut all: Matches = self.ask("matches", "matches", &[])?;
        while let Some(next) = all.next.take() {
            let words = [all.generation.to_string(), next.to_string()];
            let page: Matches = self.ask("matches", "matches", &[&words[0], &words[1]])?;
            all.scripts.extend(page.scripts);
            all.next = page.next.filter(|after| *after > next);
        }
        all.disabled = all.disabled.filter(|word| is_word(word));
        let mut value = json!(all);
        value["scripts"] = all.scripts.len().into();
        value["doubts"] = json!(count(all.scripts.iter().filter_map(|script| script.doubt.as_deref()).map(kind_of)));
        Ok(value)
    }

    fn motion(&mut self, with_cast: bool) -> Answer<Value> {
        let mut motion: Motion = self.ask("motion", "motion", &["status"])?;
        motion.phase.truncate(if is_word(&motion.phase) { 40 } else { 0 });
        let mut value = json!(motion);
        value["problem"] = json!(motion.problem.as_deref().map(said::movement_kind));
        if with_cast && motion.enabled {
            let cast: Cast = self.ask("cast", "motion", &["cast"])?;
            value["cast"] = json!({
                "actors": cast.actors.len(),
                "dancing": cast.actors.iter().filter(|actor| actor.dancing).count(),
                "states": count(cast.actors.iter().map(|actor| match actor.state.split_once(": ") {
                    Some((state, why)) => format!("{}: {}", kind_of(state), kind_of(why)),
                    None => kind_of(&actor.state),
                })),
            });
        }
        Ok(value)
    }

    fn camera(&mut self) -> Answer<Value> {
        let camera: Camera = self.ask("camera", "camera", &[])?;
        let mut value = json!(camera);
        let missing = camera.missing.filter(|_| !camera.ready);
        value["missing"] = match missing {
            Some(Value::String(what)) => kind_of(&what).into(),
            Some(Value::Array(all)) => all.iter().filter_map(Value::as_str).map(kind_of).collect(),
            _ => Value::Null,
        };
        Ok(value)
    }
}

/// Asks for everything the build has, or without `all` for what costs it nothing to tell.
fn look(connection: &mut Connection, all: bool) -> Answer<Map<String, Value>> {
    let mut look = Look { connection, times: Map::new() };
    let status: ControlStatus = look.ask("status", "status", &[])?;
    let features: Vec<String> = status.features.unwrap_or_default().into_iter().filter(|name| is_word(name)).collect();
    let has = |name: &str| features.iter().any(|feature| feature == name);
    let mut line = Map::new();
    let version = status.version.filter(|version| version.bytes().all(|byte| byte.is_ascii_digit() || byte == b'.'));
    line.insert("engine".into(), json!(version));
    for (name, value) in [
        ("ready", json!(status.ready)),
        ("generation", json!(status.generation)),
        ("hidden", json!(status.hidden)),
        ("menuOnly", json!(status.menu_only)),
        ("reloading", json!(status.reloading)),
        ("scripts", json!(status.scripts)),
        ("failures", json!(status.failures)),
    ] {
        line.insert(name.into(), value);
    }
    // Before the Mods are loaded it refuses everything else.
    if status.ready {
        if has("camera") {
            line.insert("camera".into(), look.camera()?);
        }
        if has("motion") {
            line.insert("motion".into(), look.motion(all)?);
        }
        if all && has("matches") {
            line.insert("matches".into(), look.matches()?);
        }
        // Whoever asks for the Mods has the engine find out what belongs to which, a little in each frame. The first
        // switch is quick then. Nothing of the answer is kept.
        if all && has(packs::FEATURE) {
            look.ask::<serde::de::IgnoredAny>("packs", packs::FEATURE, &[])?;
        }
    }
    line.insert("features".into(), json!(features));
    line.insert("ms".into(), look.times.into());
    Ok(line)
}

/// A camera that is understood, or a mesh that a script knows, is only there with a character.
fn is_in_world(line: &Map<String, Value>) -> bool {
    let at = |group: &str, name: &str| line.get(group).and_then(|group| group.get(name));
    at("camera", "ready") == Some(&Value::Bool(true))
        || at("matches", "meshHits").and_then(Value::as_u64).is_some_and(|hits| hits > 0)
        || at("motion", "rigs").and_then(Value::as_u64).is_some_and(|rigs| rigs > 0)
}

/// A game that began to run.
struct Found {
    game_id: String,
    backend: Backend,
    control: Control,
    pid: u32,
}

/// Nothing while another loader, like EFMR, goes into the game in place of this engine.
fn active_game() -> Option<Found> {
    let game_id = settings::active_game_id();
    let control = control_for(&game_id)?;
    let pid = control.process()?;
    let backend = Engine::of(&game_id)?.backend;
    Some(Found { game_id, backend, control: control.in_process(pid), pid })
}

struct Run {
    /// Milliseconds since 1970, which names the run.
    id: u64,
    found: Found,
    began: Instant,
    /// When the player was first seen in the world.
    world: Option<Instant>,
    looked: Option<Instant>,
    /// The last line that holds everything.
    written: Option<Instant>,
    /// What was heard last and is not in the file, with when that was.
    last: Option<(Instant, Map<String, Value>)>,
    /// What only a full look tells, for the last line.
    matches: Option<Value>,
    missed: BTreeMap<&'static str, u32>,
}

struct Recorder {
    file: PathBuf,
    find: Box<dyn Fn() -> Option<Found> + Send>,
    is_running: fn(u32) -> bool,
    run: Option<Run>,
}

impl Recorder {
    fn append(&self, line: &Value) {
        let write = || -> Result<()> {
            if let Some(folder) = self.file.parent() {
                fs::create_dir_all(folder)?;
            }
            // One call, so a line is never half there.
            let text = format!("{line}\n");
            Ok(File::options().create(true).append(true).open(&self.file)?.write_all(text.as_bytes())?)
        };
        if let Err(error) = write() {
            debug!("[Engine] the record of this run: {error:#}");
        }
    }

    /// Leaves room for one more run, without lines that were cut off.
    fn trim(&self) {
        let Ok(text) = fs::read_to_string(&self.file) else { return };
        let run = |line: &str| serde_json::from_str::<Value>(line).ok()?.get("run")?.as_u64();
        let lines: Vec<(u64, &str)> = text.lines().filter_map(|line| Some((run(line)?, line))).collect();
        let mut runs: Vec<u64> = lines.iter().map(|(run, _)| *run).collect();
        runs.sort_unstable();
        runs.dedup();
        let first = runs.get((runs.len() + 1).saturating_sub(MOST_RUNS)).copied().unwrap_or_default();
        let kept: String = lines.iter().filter(|(run, _)| *run >= first).map(|(_, line)| format!("{line}\n")).collect();
        if kept != text
            && let Err(error) = write_atomic(&self.file, Some(kept.as_bytes()))
        {
            debug!("[Engine] the record of earlier runs: {error:#}");
        }
    }

    fn begin(&mut self, found: Found, now: Instant) {
        self.trim();
        let id = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
        self.append(&json!({
            "run": id, "kind": "start", "at": chrono::Local::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, false),
            "game": found.game_id, "backend": found.backend, "mira": env!("CARGO_PKG_VERSION"),
        }));
        self.run = Some(Run {
            id,
            found,
            began: now,
            world: None,
            looked: None,
            written: None,
            last: None,
            matches: None,
            missed: BTreeMap::new(),
        });
    }

    /// Writes down what was heard last. `left` says that this program ends before the game.
    fn end(&mut self, now: Instant, left: bool) {
        let Some(mut run) = self.run.take() else { return };
        if let Some((at, mut line)) = run.last.take() {
            if let (None, Some(matches)) = (line.get("matches"), run.matches.take()) {
                line.insert("matches".into(), matches);
            }
            self.append(&run.line("last", at, line));
        }
        let end = json!({ "world": run.world.map(|world| (world - run.began).as_secs()), "left": left, "missed": run.missed });
        let Value::Object(end) = end else { return };
        self.append(&run.line("end", now, end));
    }

    fn tick(&mut self, now: Instant) {
        let Some(run) = &mut self.run else {
            if let Some(found) = (self.find)() {
                self.begin(found, now);
            }
            return;
        };
        if !(self.is_running)(run.found.pid) {
            return self.end(now, false);
        }
        if let Some(line) = run.look(now) {
            self.append(&line);
        }
    }
}

impl Run {
    fn line(&self, kind: &str, at: Instant, rest: Map<String, Value>) -> Value {
        let mut line = Map::new();
        line.insert("run".into(), self.id.into());
        line.insert("kind".into(), kind.into());
        line.insert("s".into(), at.saturating_duration_since(self.began).as_secs().into());
        line.extend(rest);
        line.into()
    }

    /// Looks into the game when it is time to. The answer is a line for the file.
    fn look(&mut self, now: Instant) -> Option<Value> {
        let since = |then: Option<Instant>| then.map_or(Duration::MAX, |then| now.saturating_duration_since(then));
        let is_settled = self.world.is_some_and(|world| now - world >= SETTLE) || now - self.began >= PATIENCE;
        let is_due = is_settled && since(self.written) >= EVERY;
        let pause = if self.world.is_some() || self.written.is_some() { GLANCE } else { WAIT };
        if !is_due && since(self.looked) < pause {
            return None;
        }
        self.looked = Some(now);
        // Whether the player is in the world shows in everything.
        let all = is_due || self.world.is_none();
        let answer = self.found.control.session_if_free(|connection| look(connection, all));
        let line = match answer.map_err(|error| error.failure.code()).and_then(|line| line.ok_or("busy")) {
            Ok(line) => line,
            Err(why) => {
                *self.missed.entry(why).or_default() += 1;
                return None;
            }
        };
        if self.world.is_none() && is_in_world(&line) {
            self.world = Some(now);
        }
        if let Some(matches) = line.get("matches") {
            self.matches = Some(matches.clone());
        }
        if !is_due {
            self.last = Some((now, line));
            return None;
        }
        (self.written, self.last) = (Some(now), None);
        Some(self.line("sample", now, line))
    }
}

static RECORDER: LazyLock<Mutex<Recorder>> = LazyLock::new(|| {
    Mutex::new(Recorder { file: file(), find: Box::new(active_game), is_running: control_pipe::is_running, run: None })
});

/// Follows the active game for as long as this program runs.
pub fn start() {
    Timer::every("engine-runs", LOOK, || RECORDER.lock().unwrap_or_else(PoisonError::into_inner).tick(Instant::now())).forget();
}

/// This program ends. A look that is under way is not waited for.
pub fn stop() {
    if let Ok(mut recorder) = RECORDER.try_lock() {
        recorder.end(Instant::now(), true);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::games::{
        endfield::control_pipe::tests::{Answer, FakePipe},
    };

    const SECOND: Duration = Duration::from_secs(1);

    struct Test {
        recorder: Recorder,
        pipe: FakePipe,
        began: Instant,
        _folder: tempfile::TempDir,
    }

    fn test(answer: impl Fn(&str) -> Value + Send + 'static) -> Test {
        let folder = tempfile::tempdir().unwrap();
        let pipe = FakePipe::serve(move |request| {
            Answer::Json(answer(&std::iter::once(&request.command).chain(&request.arguments).map(String::as_str).collect::<Vec<_>>().join(" ")))
        });
        let control = pipe.control(&SPEC);
        let found = move || {
            let pid = std::process::id();
            Some(Found { game_id: "wuthering-waves".into(), backend: Backend::Dx11, control: control.clone().in_process(pid), pid })
        };
        let file = folder.path().join("runs.jsonl");
        let recorder = Recorder { file, find: Box::new(found), is_running: |_| true, run: None };
        Test { recorder, pipe, began: Instant::now(), _folder: folder }
    }

    impl Test {
        fn run(&mut self, seconds: std::ops::RangeInclusive<u32>) {
            for second in seconds.step_by(15) {
                self.pipe.wait_until_free();
                self.recorder.tick(self.began + SECOND * second);
            }
        }
        fn lines(&self) -> Vec<Value> {
            let text = fs::read_to_string(&self.recorder.file).unwrap();
            text.lines().map(|line| serde_json::from_str(line).unwrap()).collect()
        }
        fn kinds(&self) -> Vec<(String, u64)> {
            self.lines().iter().map(|line| (line["kind"].as_str().unwrap().to_owned(), line["s"].as_u64().unwrap_or_default())).collect()
        }
    }

    fn engine(question: &str) -> Value {
        match question {
            "status" => json!({ "ok": true, "version": "1.4.6.99", "ready": true, "generation": 2, "scripts": 31, "failures": 1,
                "features": ["camera", "matches", "motion", "pack", "C:\\secret"] }),
            "pack" => json!({ "ok": true, "generation": 2, "packs": [] }),
            "camera" => json!({ "ok": true, "enabled": true, "ready": false, "missing": ["view", "projection"], "away": 3.2, "cost": 11.4 }),
            "motion status" => json!({ "ok": true, "enabled": true, "phase": "idle", "tables": 51230, "rigs": 2, "refused": 3,
                "problem": "My dance: set.ini cannot be read", "places": [] }),
            "motion cast" => json!({ "ok": true, "actors": [
                { "actor": 1, "rig": "0123456789abcdef", "dancing": true, "state": "ready" },
                { "actor": 2, "rig": null, "dancing": false, "state": "refused: too few bones" },
                { "actor": 3, "rig": null, "dancing": false, "state": "refused: uneven 0.42 left arm" }] }),
            "matches" => json!({ "ok": true, "generation": 2, "meshes": 8, "meshHits": 3, "suspected": 2, "remap": true, "disabled": null,
                "bones": { "agree": 8, "compared": 8, "usable": true }, "next": 1,
                "scripts": [{ "index": 0, "path": "Mods\\Role\\Coat\\mod.ini", "doubt": "bones" }] }),
            "matches 2 1" => json!({ "ok": true, "generation": 2, "next": null, "scripts": [{ "index": 1, "path": "Mods\\x.ini", "doubt": null }] }),
            question => panic!("{question}"),
        }
    }

    #[test]
    fn a_run_is_written_down_now_and_then_and_names_nothing() {
        let mut test = test(engine);
        test.run(0..=720);
        // It is in the world at the first look, and settles for half a minute.
        assert_eq!(test.kinds(), [("start", 0), ("sample", 45), ("sample", 345), ("sample", 645)].map(|(kind, at)| (kind.to_owned(), at)));
        let asked = test.pipe.requests();
        let count = |question: &str| asked.iter().filter(|asked| *asked == question).count();
        assert_eq!((count("matches"), count("motion cast")), (4, 4), "only with a line, and at the first look");
        assert!(count("pack") > 0, "the engine gets ready for a switch");
        assert!(count("status") <= 14, "{asked:?}");
        test.recorder.is_running = |_| false;
        test.run(735..=750);
        let lines = test.lines();
        assert_eq!(lines[4]["kind"], "last");
        assert_eq!((&lines[4]["matches"]["doubts"], &lines[5]["kind"], &lines[5]["world"]), (&json!({ "bones": 1 }), &json!("end"), &json!(15)));
        let sample = &lines[1];
        assert_eq!((&sample["engine"], &sample["features"]), (&json!("1.4.6.99"), &json!(["camera", "matches", "motion", "pack"])));
        assert_eq!((&sample["matches"]["scripts"], &sample["matches"]["meshHits"]), (&json!(2), &json!(3)));
        assert_eq!(sample["camera"]["missing"], json!(["view", "projection"]));
        assert_eq!(sample["motion"]["cast"]["states"], json!({ "ready": 1, "refused: too few bones": 1, "refused: uneven": 1 }));
        assert!(sample["ms"]["matches"].is_number() && sample["motion"]["problem"] == "other");
        let text = fs::read_to_string(&test.recorder.file).unwrap();
        assert!(sample["camera"].get("away").is_none());
        for name in ["Role", "Coat", "mod.ini", "dance", "secret", "0123456789abcdef"] {
            assert!(!text.contains(name), "{name}: {text}");
        }
    }

    #[test]
    fn what_a_build_lacks_is_not_asked_and_a_busy_channel_is_left_alone() {
        let busy = Arc::new(Mutex::new(false));
        let mut test = test({
            let busy = busy.clone();
            move |question| match question {
                "status" if *busy.lock().unwrap() => json!({ "ok": false, "error": "not_ready" }),
                "status" => json!({ "ok": true, "ready": true, "features": ["set"] }),
                question => panic!("{question}"),
            }
        });
        test.run(0..=330);
        // It never tells that it is in the world.
        assert_eq!(test.kinds(), [("start".to_owned(), 0), ("sample".to_owned(), 300)]);
        *busy.lock().unwrap() = true;
        test.run(345..=420);
        test.recorder.end(test.began + SECOND * 421, true);
        let lines = test.lines();
        let end = lines.last().unwrap();
        assert_eq!((&end["left"], &end["world"], end["missed"]["remote"].as_u64().is_some_and(|missed| missed > 0)), (&json!(true), &Value::Null, true));
    }

    #[test]
    fn only_the_last_runs_stay() {
        let mut test = test(engine);
        let old: String = (1..=25).map(|run| format!("{}\n{}\n", json!({ "run": run, "kind": "start" }), json!({ "run": run, "kind": "end" }))).collect();
        fs::write(&test.recorder.file, old + "half a li").unwrap();
        test.run(0..=0);
        let runs: std::collections::BTreeSet<u64> = test.lines().iter().map(|line| line["run"].as_u64().unwrap()).collect();
        assert_eq!((runs.len(), runs.first()), (MOST_RUNS, Some(&7)));
    }

    #[test]
    fn a_reason_keeps_its_kind_alone() {
        let kinds = ["the joint of the left elbow is not clear yet", "uneven 0.42", "Mods\\x", "few_segments", ""].map(kind_of);
        assert_eq!(kinds, ["the joint of the left elbow is not clear yet", "uneven", "other", "few_segments", "other"]);
    }
}
