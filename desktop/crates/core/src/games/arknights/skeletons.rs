//! Compares the models of the enabled Mods with the game's own. A model without an animation the
//! game plays, or with one of another length, works in previews and is noticed only in battle.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
};

use super::{
    catalogue_cache,
    layout::write_new,
    plan::{Plan, Supply},
    preview_worker::{self, Priority},
    problems, service,
};
use crate::prelude::*;

const SAVED: &str = "model-findings.json";
/// Mods asked about at once, so that an import need not wait long for its turn.
const AT_ONCE: usize = 20;

/// What was found for the files a Mod had then. Empty texts for one that fits.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Found {
    shares: BTreeMap<String, String>,
    differences: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Saved {
    /// The game's resources it was compared with.
    game: String,
    mods: BTreeMap<String, Found>,
}

fn read() -> Saved {
    let file = service::paths().root.join(SAVED);
    fs::read(file).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

/// What is different about the models of each Mod of the plan, by its id.
pub(super) fn differences(plan: &Plan) -> BTreeMap<String, Vec<String>> {
    let saved = read();
    let current = |supply: &&std::sync::Arc<Supply>| {
        saved.mods.get(&supply.id).filter(|found| found.shares == supply.shares && !found.differences.is_empty())
    };
    plan.mods.iter().filter_map(|supply| Some((supply.id.clone(), current(&supply)?.differences.clone()))).collect()
}

/// Looks at the models that were not compared yet, behind everything else the tools do.
pub(super) fn check(plan: std::sync::Arc<Plan>) {
    static BUSY: task::Solo = task::Solo::new();
    if !service::supports_capability("skeleton-check-v1") {
        return;
    }
    task::detach("arknights-models", move || {
        let Some(_busy) = BUSY.begin() else { return };
        if let Err(error) = compare(&plan) {
            debug!("Arknights models: {error:#}");
        }
    });
}

fn compare(plan: &Plan) -> Result<()> {
    let places = service::paths();
    let Some(game) = places.game.as_deref() else { return Ok(()) };
    let version = catalogue_cache::key(game);
    let mut saved = read();
    if saved.game != version {
        saved = Saved { game: version.clone(), ..Saved::default() };
    }
    let ids: BTreeSet<&str> = plan.mods.iter().map(|supply| supply.id.as_str()).collect();
    saved.mods.retain(|id, _| ids.contains(id.as_str()));
    let is_known = |supply: &Supply| saved.mods.get(&supply.id).is_some_and(|found| found.shares == supply.shares);
    let wanted: Vec<_> = plan
        .mods
        .iter()
        .filter(|supply| !is_known(supply))
        .filter_map(|supply| {
            Some((supply, supply.row(|it| it.target.ends_with(".skel") || it.target.ends_with(".json"))?))
        })
        .collect();
    for group in wanted.chunks(AT_ONCE) {
        let versions: Vec<_> = group
            .iter()
            .map(|(supply, row)| json!({ "id": supply.id, "source": supply.entry.path, "bindings": row["resources"] }))
            .collect();
        let request =
            json!({ "action": "check-skeletons", "gamePath": game, "gameVersion": version, "versions": versions });
        let answer = preview_worker::request(request, Priority::Background)?;
        for (supply, _) in group {
            let found =
                answer["versions"].as_array().into_iter().flatten().find(|found| found["id"] == supply.id.as_str());
            let differences = found.map(describe).unwrap_or_default();
            saved.mods.insert(supply.id.clone(), Found { shares: supply.shares.clone(), differences });
        }
        write_new(&places.root.join(SAVED), &serde_json::to_string(&saved)?)?;
    }
    if !wanted.is_empty() {
        problems::announce();
    }
    Ok(())
}

/// Only what shows in the game. Bones and slots are often left out on purpose.
fn describe(found: &Value) -> Vec<String> {
    let mut texts = BTreeSet::new();
    for model in found["models"].as_array().into_iter().flatten().filter(|model| model["status"] == "differs") {
        let names = |field: &str, name: Option<&str>| -> Vec<String> {
            let rows = model[field].as_array().into_iter().flatten();
            let names = rows.filter_map(|row| name.map_or(row, |name| &row[name]).as_str());
            names.map(str::to_owned).collect::<BTreeSet<_>>().into_iter().collect()
        };
        let list = |names: Vec<String>| names.join(&t!("common.listSeparator"));
        let (missing, events, lengths) = (
            names("missingAnimations", None),
            names("missingEvents", Some("animation")),
            names("durations", Some("animation")),
        );
        if !missing.is_empty() {
            texts.insert(t!("desktop.arknights.problems.missingAnimations", names = list(missing)));
        }
        if !events.is_empty() {
            texts.insert(t!("desktop.arknights.problems.missingEvents", names = list(events)));
        }
        if !lengths.is_empty() {
            texts.insert(t!("desktop.arknights.problems.otherLengths", names = list(lengths)));
        }
    }
    texts.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_the_game_shows_is_worth_a_word() {
        let model = |more: Value| {
            let mut model = json!({ "target": "front_x.skel", "status": "differs", "missingBones": ["C_Weapon"], "missingSlots": 3 });
            model.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            json!({ "id": "a", "models": [model] })
        };
        assert!(describe(&model(json!({}))).is_empty());
        let texts = describe(&model(json!({
            "missingAnimations": ["Skill_2"], "durations": [{ "animation": "Attack", "game": 1.0, "mod": 1.3 }],
        })));
        assert!(texts.len() == 2 && texts.iter().any(|text| text.contains("Skill_2")), "{texts:?}");
    }
}
