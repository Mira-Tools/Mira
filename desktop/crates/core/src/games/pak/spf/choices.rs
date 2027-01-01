//! What a player chose in Mods, as something that can be kept and given back: with an outfit, with a preset, or as it was
//! before a reset. It goes by the entries of `state.ini`, which stay the same when a Mod is renamed, moved or updated.

use std::{collections::BTreeMap, sync::Arc};

use super::{
    control::ProgramControls,
    manifest::{self, ControlSort, Controls, DeclaredControl},
    state::{self, SavedState},
};
use crate::{
    games::endfield::control_pipe::Control,
    json_store,
    mods::store,
    prelude::*,
    support::js,
};

/// Values by their entry: `$glow`, `speed.sway`.
pub type Values = BTreeMap<String, f64>;
/// The values of Mods by the ids of their manifests, in lower case.
pub type Choices = BTreeMap<String, Values>;

pub(crate) const SPEED: &str = "speed.";

/// A control in the running game.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Live {
    Group { index: u32, states: usize },
    Value { index: u32 },
    Speed { index: u32 },
}

struct Matched<'a> {
    declared: &'a DeclaredControl,
    live: Live,
    value: f64,
    default: f64,
}

/// Finds the controls SPF lists in the manifest, by what both save them under. An earlier SPF does not tell that, so its
/// controls go by their labels, and by their order where it shows other ones, as it does for words it translated.
fn pair<'a, T>(
    listed: &'a [T],
    name: impl Fn(&T) -> (String, &str),
    declared: impl Iterator<Item = &'a DeclaredControl>,
) -> Vec<(&'a T, &'a DeclaredControl)> {
    let mut left: Vec<&DeclaredControl> = declared.collect();
    let mut pairs = Vec::new();
    let mut unnamed = Vec::new();
    for item in listed {
        let (entry, label) = name(item);
        if !entry.is_empty() {
            // One the manifest does not have came with a change that is not loaded yet.
            if let Some(place) = left.iter().position(|control| control.entry.eq_ignore_ascii_case(&entry)) {
                pairs.push((item, left.remove(place)));
            }
            continue;
        }
        match left.iter().position(|control| control.labels.iter().any(|name| name == label)) {
            Some(place) => pairs.push((item, left.remove(place))),
            None => unnamed.push(item),
        }
    }
    if unnamed.len() == left.len() {
        pairs.extend(unnamed.into_iter().zip(left));
    }
    pairs
}

fn matched<'a>(program: &'a ProgramControls, declared: &'a [DeclaredControl]) -> Vec<Matched<'a>> {
    let of = |sort: ControlSort| declared.iter().filter(move |control| control.sort == sort);
    let groups = pair(&program.groups, |group| (group.variable.clone(), &group.label), of(ControlSort::Group)).into_iter();
    let groups = groups.map(|(group, declared)| Matched {
        live: Live::Group { index: group.index, states: group.states.len() },
        value: group.state as f64,
        default: group.default.map_or(declared.default, |state| state as f64),
        declared,
    });
    let values = pair(&program.values, |value| (value.variable.clone(), &value.label), of(ControlSort::Value)).into_iter();
    let values = values.map(|(value, declared)| Matched {
        live: Live::Value { index: value.index },
        value: value.value,
        default: value.default.unwrap_or(declared.default),
        declared,
    });
    let entry = |id: &str| if id.is_empty() { String::new() } else { format!("{SPEED}{id}") };
    let animations = pair(&program.animations, |animation| (entry(&animation.id), &animation.label), of(ControlSort::Animation)).into_iter();
    let speeds = animations.filter_map(|(animation, declared)| {
        let live = Live::Speed { index: animation.index };
        Some(Matched { live, value: animation.speed?, default: 1., declared })
    });
    groups.chain(values).chain(speeds).collect()
}

/// Everything that is chosen now, in the running game or as it is saved.
pub(crate) struct Chosen {
    state: Arc<SavedState>,
    later: Choices,
    programs: Vec<ProgramControls>,
}

impl Chosen {
    pub fn now(root: &Path, control: &Control) -> Self {
        let listed = if control.is_running() { control.list().ok() } else { None };
        let programs = listed.map(|listed| listed.list.programs).unwrap_or_default();
        Self { state: state::read(root), later: read_later(root), programs }
    }

    fn program(&self, id: &str) -> Option<&ProgramControls> {
        self.programs.iter().find(|program| program.id.eq_ignore_ascii_case(id))
    }

    fn of_manifest(&self, Controls { mod_id, controls }: &Controls) -> Values {
        let Some(program) = self.program(mod_id) else {
            let saved = || self.state.get(mod_id).map(|saved| saved.values.iter().cloned().collect());
            return self.later.get(mod_id).cloned().or_else(saved).unwrap_or_default();
        };
        let mut values: Values = self.state.get(mod_id).map(|saved| saved.values.iter().cloned().collect()).unwrap_or_default();
        // SPF saves a second after a change.
        for found in matched(program, controls) {
            if found.value == 1. && found.declared.entry.starts_with(SPEED) {
                values.remove(&found.declared.entry);
            } else {
                values.insert(found.declared.entry.clone(), found.value);
            }
        }
        values
    }

    /// Every manifest of a Mod is in it, one without choices empty, so that it can be given back.
    pub fn of(&self, folder: &Path) -> Choices {
        let found = manifest::controls(folder);
        found.iter().map(|manifest| (manifest.mod_id.clone(), self.of_manifest(manifest))).collect()
    }

    /// The choices that differ from the author's, in words.
    pub fn in_words(&self, folder: &Path) -> Vec<ChosenItem> {
        let of_manifest = |manifest: Controls| {
            let values = self.of_manifest(&manifest);
            let word = |control: &DeclaredControl| {
                let value = values.get(&control.entry).copied().filter(|value| *value != control.default)?;
                let text = match control.sort {
                    ControlSort::Group => control.states.get(value as usize)?.clone(),
                    ControlSort::Value => js::number((value * 100.).round() / 100.),
                    ControlSort::Animation => format!("{}×", js::number((value * 100.).round() / 100.)),
                };
                Some(ChosenItem { label: control.labels[0].clone(), value: text })
            };
            manifest.controls.iter().filter_map(word).collect::<Vec<_>>()
        };
        manifest::controls(folder).into_iter().flat_map(of_manifest).collect()
    }
}

/// A control and what was chosen for it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChosenItem {
    pub label: String,
    pub value: String,
}

/// What became of choices that were given back.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Given {
    /// Mods that have them now.
    pub done: usize,
    /// Mods that are not in the running game and get them before its next start.
    pub waiting: usize,
}

/// Gives the Mods of these folders what was chosen in them before. What the choices do not name goes back to the author's.
pub(crate) fn give(root: &Path, control: &Control, mods: &[(PathBuf, Choices)]) -> Result<Given> {
    if !control.is_running() {
        let choices: Choices = mods.iter().flat_map(|(_, choices)| choices.clone()).collect();
        state::set_values(root, &choices)?;
        keep_for_later(root, |later| later.retain(|id, _| !choices.contains_key(id)))?;
        return Ok(Given { done: mods.len(), waiting: 0 });
    }
    let listed = control.list()?.list;
    let mut given = Given::default();
    let mut later = Choices::new();
    for (folder, choices) in mods {
        let manifests = manifest::controls(folder);
        let mut missing = false;
        for (id, values) in choices {
            let declared = manifests.iter().find(|manifest| manifest.mod_id == *id);
            let program = listed.programs.iter().find(|program| program.id.eq_ignore_ascii_case(id));
            let (Some(declared), Some(program)) = (declared, program) else {
                // One without controls has nothing to wait for.
                if declared.is_some_and(|declared| !declared.controls.is_empty()) {
                    missing = true;
                    later.insert(id.clone(), values.clone());
                }
                continue;
            };
            change_live(control, listed.generation.unwrap_or_default(), program, &declared.controls, values)?;
        }
        *(if missing { &mut given.waiting } else { &mut given.done }) += 1;
    }
    if !later.is_empty() {
        keep_for_later(root, |known| known.extend(later))?;
    }
    Ok(given)
}

fn change_live(
    control: &Control,
    generation: u32,
    program: &ProgramControls,
    declared: &[DeclaredControl],
    values: &Values,
) -> Result<()> {
    let mut commands: Vec<Vec<String>> = Vec::new();
    for found in matched(program, declared) {
        let wanted = values.get(&found.declared.entry).copied().unwrap_or(found.default);
        if (wanted - found.value).abs() < 1e-6 {
            continue;
        }
        let (command, index, value) = match found.live {
            // The Mod was updated since and has fewer states.
            Live::Group { states, .. } if wanted < 0. || wanted >= states as f64 => continue,
            Live::Group { index, .. } => ("group", index, vec![js::number(wanted.trunc())]),
            Live::Value { index } => ("value", index, vec![js::number(wanted)]),
            Live::Speed { index } => ("animate", index, vec!["speed".into(), js::number(wanted)]),
        };
        let words = [command.to_owned(), generation.to_string(), program.index.to_string(), index.to_string()];
        commands.push(words.into_iter().chain(value).collect());
    }
    if commands.is_empty() {
        return Ok(());
    }
    control.session(|connection| {
        for words in &commands {
            let words: Vec<&str> = words.iter().map(String::as_str).collect();
            match connection.request(words[0], &words[1..])?.accepted(control.spec) {
                // The author narrowed the range since.
                Err(error) if matches!(error.remote(), Some("range" | "not_found")) => debug!("[SPF] {}: {error}", program.id),
                reply => drop(reply?),
            }
        }
        Ok(())
    })?;
    Ok(())
}

// Choices of Mods that come into the game with its next start. SPF writes its file while the game runs.

fn later_file(root: &Path) -> PathBuf {
    root.with_file_name("SilverPalace").join("choices-next.json")
}

fn read_later(root: &Path) -> Choices {
    let file = later_file(root);
    if file.is_file() { json_store::read(&file).unwrap_or_default() } else { Choices::new() }
}

fn keep_for_later(root: &Path, change: impl FnOnce(&mut Choices)) -> Result<()> {
    let (file, mut later) = (later_file(root), read_later(root));
    let before = later.clone();
    change(&mut later);
    if later == before {
        return Ok(());
    }
    if later.is_empty() {
        return Ok(std::fs::remove_file(&file)?);
    }
    std::fs::create_dir_all(file.parent().unwrap_or(root))?;
    json_store::write_pretty(&file, &later)
}

/// Before the game starts: the choices that waited for it.
pub(super) fn settle(root: &Path) -> Result<()> {
    let later = read_later(root);
    if later.is_empty() {
        return Ok(());
    }
    state::set_values(root, &later)?;
    keep_for_later(root, Choices::clear)
}

// What there was before a reset.

const BACKUPS: &str = "spf-choices";
const MOST_BACKUPS: usize = 10;

/// The choices of a Mod at a time.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ChoiceBackup {
    /// Milliseconds since 1970.
    pub time: i64,
    pub choices: Choices,
}

impl ChoiceBackup {
    pub fn label(&self) -> String {
        let time = chrono::DateTime::from_timestamp_millis(self.time).unwrap_or_default();
        time.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S").to_string()
    }
    /// How many controls it knows.
    pub fn count(&self) -> usize {
        self.choices.values().map(Values::len).sum()
    }
}

/// The newest first.
pub(crate) fn backups(folder: &Path) -> Vec<ChoiceBackup> {
    store::json(&store::owner(folder), BACKUPS).unwrap_or_default()
}

/// Keeps what is chosen in a Mod now. False when there is nothing, or the newest backup has it already.
pub(crate) fn back_up(folder: &Path, choices: Choices) -> Result<bool> {
    let mut kept = backups(folder);
    if choices.values().all(BTreeMap::is_empty) || kept.first().is_some_and(|newest| newest.choices == choices) {
        return Ok(false);
    }
    let time = chrono::Utc::now().timestamp_millis().max(kept.first().map_or(0, |newest| newest.time + 1));
    kept.insert(0, ChoiceBackup { time, choices });
    kept.truncate(MOST_BACKUPS);
    store::set_json(&store::owner(folder), BACKUPS, &kept)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::{
        endfield::control_pipe::{
            Overrides,
            tests::{Answer, FakePipe},
        },
        pak::spf::control::SPEC,
        test_files::write,
    };
    use std::fs;

    const MANIFEST: &str = "[Mod]\nid=Coat\n[ToggleGroupSleeves]\nlabel=袖子\nlabel.en=Sleeves\nstate.0.label=显示\nstate.1.label=隐藏\nstate.2.label=短\n\
        [ToggleGroup Belt]\nid=Low Belt\nvariable=$belt\ndefault=1\n[ParameterGlow]\nvariable=$Glow\nlabel=发光\npublic=1\ndefault=0.5\n\
        [ParameterInner]\nvariable=$inner\n[MorphSmile]\nchannel=Smile\nlabel=微笑\n[AnimationSway]\nlabel=摇摆\n";

    fn stopped(root: &Path) -> Control {
        Control::with(&SPEC, root, Overrides { process: Some(None), ..Default::default() })
    }

    fn values(text: &[(&str, f64)]) -> Values {
        text.iter().map(|(name, value)| ((*name).to_owned(), *value)).collect()
    }

    #[test]
    fn controls_are_known_by_what_spf_saves_them_under() {
        let folder = tempfile::tempdir().unwrap();
        write(folder.path(), "mod.ini", MANIFEST);
        let found = manifest::controls(folder.path());
        let entries: Vec<_> = found[0].controls.iter().map(|control| (control.entry.as_str(), control.default)).collect();
        assert_eq!(entries, [("$group_sleeves", 0.), ("$belt", 1.), ("$morph_smile", 0.), ("$glow", 0.5), ("speed.sway", 1.)]);
        assert_eq!((found[0].controls[0].states.len(), found[0].controls[1].states.len()), (3, 2));
    }

    #[test]
    fn without_the_game_choices_are_read_and_written_in_the_file() {
        let folder = tempfile::tempdir().unwrap();
        let (root, coat) = (folder.path().join("SPF"), folder.path().join("coat"));
        write(&coat, "mod.ini", MANIFEST);
        write(&root, "state.ini", "[State.coat]\nkeys_enabled=false\n$group_sleeves=1\n$glow=0.5\n$hidden=3\nspeed.sway=1.5\nkey.group:sleeves=F9\n");
        let control = stopped(&root);
        let now = Chosen::now(&root, &control);
        let kept = now.of(&coat);
        assert_eq!(kept["coat"], values(&[("$group_sleeves", 1.), ("$glow", 0.5), ("$hidden", 3.), ("speed.sway", 1.5)]));
        let words: Vec<_> = now.in_words(&coat).into_iter().map(|item| format!("{}={}", item.label, item.value)).collect();
        assert_eq!(words, ["袖子=隐藏", "摇摆=1.5×"]);

        let other = Choices::from([("coat".into(), values(&[("$group_sleeves", 2.), ("key.x", 1.)]))]);
        assert_eq!(give(&root, &control, &[(coat.clone(), other)]).unwrap(), Given { done: 1, waiting: 0 });
        assert_eq!(fs::read_to_string(root.join("state.ini")).unwrap(), "[State.coat]\nkeys_enabled=false\n$group_sleeves=2\nkey.group:sleeves=F9\n");
        give(&root, &control, &[(coat.clone(), kept.clone())]).unwrap();
        assert_eq!(Chosen::now(&root, &control).of(&coat), kept);
    }

    #[test]
    fn controls_of_one_name_go_by_what_spf_saves_them_under() {
        let folder = tempfile::tempdir().unwrap();
        let text = "[Mod]\nid=Coat\n[ToggleGroupA]\nlabel=袖子\n[ToggleGroupB]\nlabel=袖子\n[AnimationSway]\nlabel=摇摆\n";
        write(folder.path(), "mod.ini", text);
        let program: ProgramControls = serde_json::from_value(json!({ "index": 0, "id": "Coat",
            "groups": [{ "index": 1, "label": "袖子", "state": 1, "states": ["a", "b"], "variable": "$group_b" },
                { "index": 0, "label": "袖子", "state": 0, "states": ["a", "b"], "variable": "$group_a" },
                { "index": 2, "label": "新的", "state": 1, "states": ["a", "b"], "variable": "$group_new" }],
            "animations": [{ "index": 0, "id": "Sway", "label": "Swaying", "speed": 2 }] }))
        .unwrap();
        let declared = manifest::controls(folder.path());
        let found = matched(&program, &declared[0].controls);
        let found: Vec<_> = found.iter().map(|found| (found.declared.entry.as_str(), found.value)).collect();
        assert_eq!(found, [("$group_b", 1.), ("$group_a", 0.), ("speed.sway", 2.)]);
    }

    #[test]
    fn a_running_game_gets_what_differs_and_the_rest_waits_for_its_next_start() {
        let pipe = FakePipe::serve(|request| {
            Answer::Json(match request.command.as_str() {
                "status" => json!({ "ok": true, "ready": true, "generation": 4 }),
                // The panel speaks English, and a translation stands for the belt.
                "list" => json!({ "ok": true, "generation": 4, "programs": [{ "index": 2, "id": "Coat",
                    "groups": [{ "index": 0, "label": "Sleeves", "state": 1, "states": ["a", "b", "c"], "default": 0 },
                        { "index": 1, "label": "Belt (translated)", "state": 0, "states": ["a", "b"], "default": 1 }],
                    "values": [{ "index": 7, "label": "微笑", "type": "float", "value": 0.25, "default": 0 },
                        { "index": 3, "label": "发光", "type": "float", "value": 0.5, "default": 0.5 }],
                    "animations": [{ "index": 0, "label": "摇摆", "speed": 1 }] }] }),
                "value" => json!({ "ok": false, "error": "range" }),
                _ => json!({ "ok": true }),
            })
        });
        let folder = tempfile::tempdir().unwrap();
        let (root, coat, hat) = (folder.path().join("SPF"), folder.path().join("coat"), folder.path().join("hat"));
        write(&coat, "mod.ini", MANIFEST);
        write(&hat, "mod.ini", "[Mod]\nid=Hat\n[ToggleGroupHat]\n");
        write(&root, "state.ini", "[State.coat]\nspeed.sway=2\n$hidden=3\n");
        let control = Control::with(&SPEC, &root, pipe.overrides());
        let now = Chosen::now(&root, &control).of(&coat);
        let seen = [("$group_sleeves", 1.), ("$belt", 0.), ("$morph_smile", 0.25), ("$glow", 0.5), ("$hidden", 3.)];
        assert_eq!(now["coat"], values(&seen));
        pipe.requests();

        let wanted = Choices::from([("coat".into(), values(&[("$group_sleeves", 2.), ("$glow", 0.5), ("speed.sway", 1.5)]))]);
        let for_hat = Choices::from([("hat".into(), values(&[("$group_hat", 1.)]))]);
        let given = give(&root, &control, &[(coat.clone(), wanted), (hat.clone(), for_hat.clone())]).unwrap();
        assert_eq!(given, Given { done: 1, waiting: 1 });
        // What the choices do not name goes back to the author's: the belt and the smile.
        assert_eq!(pipe.requests()[2..], ["group 4 2 0 2", "group 4 2 1 1", "value 4 2 7 0", "animate 4 2 0 speed 1.5"]);
        drop(pipe);

        let control = stopped(&root);
        assert_eq!(Chosen::now(&root, &control).of(&hat), for_hat);
        settle(&root).unwrap();
        assert!(!later_file(&root).exists());
        assert!(fs::read_to_string(root.join("state.ini")).unwrap().contains("[State.hat]\n$group_hat=1\n"));
    }
}
