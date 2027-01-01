//! Presets, turns and the way back into the running game, with the library of the other tests.

use super::*;
use crate::{
    games::arknights::{
        filing,
        preset_exchange::{self, Presence},
        rotation::{self, Addition},
    },
    presets::service::{
        self as presets, NO_MOD_PRESET_ID, PresetDraft, PresetMod, PresetRequest, preset_activate, preset_create,
        preset_snapshot,
    },
};

const ART_KEY: &str = "skinpack/char_377_gdglow.ab::illustration::char_377_gdglow_summer#12";
const BATTLE_KEY: &str = "skinpack/char_377_gdglow.ab::battle::char_377_gdglow_summer#12";

/// Two versions of the outfit's artwork and battle model, and one of the default artwork.
fn started() -> Fixture {
    let fixture = Fixture::started();
    config::update(|config| {
        config.set("activeGameId", GAME);
        config.set("overlayPresetAutoReloadEnabled", true);
        Ok(())
    })
    .unwrap();
    presets::save_presets(&Default::default(), GAME).unwrap();
    fixture.import_pair(&PACK);
    fixture.import("澄闪 · 原皮 · 立绘（C版）", &[("illust_char_377_gdglow_2.png", BASE)], OPERATOR);
    fixture
}

fn listed(part: &str, version: &str) -> PresetMod {
    PresetMod::new(OPERATOR, format!("{part}›{version}"))
}

fn wear(id: &str) -> presets::PresetResults {
    preset_activate(&PresetRequest { preset_id: id.into(), bind: None }).unwrap()
}

fn sorted<const N: usize>(names: [String; N]) -> Vec<String> {
    let mut names = names.to_vec();
    names.sort();
    names
}

#[test]
fn a_preset_of_chosen_parts_leaves_the_others_alone() {
    let fixture = started();
    let base = named(STAGE, "C版");
    assert_done(use_versions(using(&[named(ART, "A版"), named(BATTLE, "A版"), base])));
    fixture.run();
    let draft = PresetDraft {
        name: "夏日".into(),
        mods: Some(vec![listed(ART, "B版"), listed(ART, "没有")]),
        only: true,
        originals: vec![BATTLE_KEY.into()],
        operator: Some(OPERATOR.into()),
        ..Default::default()
    };
    let set = preset_create(draft.clone()).unwrap();
    assert!(preset_create(draft.clone()).is_err() && preset_create(PresetDraft { operator: None, ..draft }).is_ok());
    let room = presets::preset_displaced(&set.id).unwrap();
    assert_eq!(room.into_iter().collect::<Vec<_>>(), [(OPERATOR.to_owned(), format!("{ART}›A版"))]);
    let done = wear(&set.id);
    assert_eq!((done.enabled, done.disabled, done.missing, done.errors.len()), (1, 2, 1, 0));
    assert_eq!(fixture.on(), sorted([format!("{ART}›B版"), format!("{STAGE}›C版")]));
    assert_eq!(fixture.control(|control| control.patches.len()), 1, "the running game gets it in one patch");
    assert_eq!(presets::load_presets(GAME).active_preset_id, None);
    // Recorded again it is about the same parts, now as they are.
    assert_done(use_versions(using(&[named(BATTLE, "B版")])));
    let saved = preset_snapshot(&PresetRequest { preset_id: set.id, bind: None }).unwrap();
    let parts: Vec<_> = saved.mods.iter().filter_map(PresetMod::part).collect();
    assert_eq!((parts.len(), saved.originals.len()), (3, 0));
    assert!(parts.contains(&ART_KEY) && parts.contains(&BATTLE_KEY));
}

#[test]
fn the_next_version_passes_over_one_that_cannot_be_used() {
    let fixture = started();
    let broken = fixture.folder(ART, "DISABLED_AB");
    fs::create_dir_all(&broken).unwrap();
    fs::write(broken.join("x.ab"), "UnityFS").unwrap();
    store::set(&store::owner(&broken), filing::PART, ART_KEY).unwrap();
    let wanted = NextVersion { part: ART_KEY.into(), original: true, random: false };
    let mut shown = Vec::new();
    for _ in 0..4 {
        next_version(&wanted).unwrap();
        shown.push(fixture.on().pop().unwrap_or_default());
    }
    assert_eq!(shown, [format!("{ART}›A版"), format!("{ART}›B版"), String::new(), format!("{ART}›A版")]);
}

#[test]
fn what_cannot_be_used_is_left_out_and_the_setting_decides_about_the_game() {
    let fixture = started();
    let broken = fixture.folder(ART, "坏");
    fs::create_dir_all(&broken).unwrap();
    fs::write(broken.join("x.ab"), "UnityFS").unwrap();
    files::rename_directory(&broken, &broken.with_file_name("DISABLED_坏")).unwrap();
    config::update(|config| {
        config.set("overlayPresetAutoReloadEnabled", false);
        Ok(())
    })
    .unwrap();
    assert_done(use_versions(using(&[named(BATTLE, "A版")])));
    fixture.run();
    let mods = vec![listed(ART, "坏"), listed(ART, "B版")];
    let whole = preset_create(PresetDraft { name: "全部".into(), mods: Some(mods), ..Default::default() }).unwrap();
    let done = wear(&whole.id);
    assert_eq!((done.enabled, done.disabled, done.errors.len(), done.note.is_some()), (1, 1, 1, true), "{:?}", done.errors);
    assert!(done.errors[0].contains('坏'));
    assert_eq!(fixture.on(), [format!("{ART}›B版")]);
    assert!(fixture.control(|control| control.patches.is_empty()));
    assert_eq!(presets::load_presets(GAME).active_preset_id, Some(whole.id));
    assert_eq!(wear(NO_MOD_PRESET_ID).disabled, 1);
    assert!(fixture.on().is_empty());
}

#[test]
fn a_shared_preset_finds_its_versions_by_their_bundle_and_offers_those_of_the_same_name() {
    let fixture = started();
    let hash = "ab".repeat(20);
    store::set(&store::owner(&fixture.folder(ART, "A版")), "arknights-source-sha1", hash.as_str()).unwrap();
    let draft = PresetDraft {
        name: "夏日".into(),
        mods: Some(vec![listed(ART, "A版"), listed(BATTLE, "B版")]),
        only: true,
        originals: vec![format!("{BASE}::illustration::char_377_gdglow")],
        ..Default::default()
    };
    let preset = preset_create(draft).unwrap();
    let document = preset_exchange::document(std::slice::from_ref(&preset.id)).unwrap();
    let items = document["presets"][0]["items"].as_array().unwrap();
    assert_eq!((items.len(), &items[0]["source"], items[1].get("source")), (3, &json!(hash), None));
    // A key without a stage stands for all three.
    assert_eq!(items[2]["parts"].as_array().unwrap().len(), 3);
    let mut plan = preset_exchange::import_document(&preset_exchange::to_text(&document).unwrap()).unwrap();
    let presence: Vec<_> = plan.presets[0].items.iter().map(|item| item.presence()).collect();
    assert_eq!(presence, [Presence::Here, Presence::Similar]);
    plan.presets[0].items[1].item.name = "别的".into();
    let before = fixture.on();
    let again = plan.clone();
    let [saved] = &preset_exchange::save(plan).unwrap()[..] else { panic!("one preset") };
    assert_eq!((saved.name.as_str(), saved.mods.len(), saved.wanted.len()), ("夏日", 1, 1));
    assert_eq!((saved.operator.as_deref(), saved.originals.len()), (Some(OPERATOR), 3));
    assert_eq!(fixture.on(), before);
    let [second] = &preset_exchange::save(again).unwrap()[..] else { panic!("one preset") };
    assert_eq!(second.name, "夏日 2");
    presets::preset_delete(&second.id).unwrap();
    // The version that was missing is known once one with its bundle is there.
    assert_eq!(preset_exchange::find_wanted().unwrap(), 0);
    let mut scope = presets::load_presets(GAME);
    scope.presets.iter_mut().for_each(|preset| preset.wanted.iter_mut().for_each(|item| item.source = "cd".repeat(20)));
    presets::save_presets(&scope, GAME).unwrap();
    store::set(&store::owner(&fixture.folder(BATTLE, "B版")), "arknights-source-sha1", "cd".repeat(20).as_str()).unwrap();
    assert_eq!(preset_exchange::find_wanted().unwrap(), 1);
    let found = presets::load_presets(GAME).presets.pop().unwrap();
    assert_eq!((found.mods.len(), found.wanted.len()), (2, 0));
}

#[test]
fn versions_of_one_package_take_turns_together() {
    let fixture = started();
    let _ = fs::remove_file(store::directory().join("arknights-rotation.json"));
    let add = |pool: Option<String>, version: &str| {
        let part = if pool.is_none() { ART_KEY } else { BATTLE_KEY };
        let version = named(if pool.is_none() { ART } else { BATTLE }, version);
        rotation::add(&Addition { pool, version, part: part.into(), together: true }).unwrap()
    };
    let pool = add(None, "A版");
    let pool = add(Some(pool.id), "B版");
    assert_eq!((pool.parts.len(), pool.entries.iter().map(|entry| entry.versions.len()).collect::<Vec<_>>()), (2, vec![2, 2]));
    let pair = |version: &str| sorted([format!("{ART}›{version}"), format!("{BATTLE}›{version}")]);
    rotation::next(Some(&pool.id)).unwrap();
    for _ in 0..3 {
        let before = fixture.on();
        rotation::next(None).unwrap();
        let now = fixture.on();
        assert!(now != before && [pair("A版"), pair("B版")].contains(&now), "{now:?}");
    }
    // What the user picked in between is not picked again, and a start of the game is a turn.
    let wanted = vec![named(ART, "A版"), named(BATTLE, "A版")];
    crate::games::arknights::sets::switch(wanted, Vec::new()).unwrap();
    launch().unwrap();
    assert_eq!(fixture.on(), pair("B版"));
    rotation::remove(&pool.id).unwrap();
}
