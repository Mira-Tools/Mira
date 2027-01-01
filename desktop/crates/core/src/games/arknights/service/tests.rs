//! The service with a real library and database. The tools and the game are stand-ins.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    sync::{Arc, Condvar, Mutex},
};

use super::{
    super::{
        GAME, enhance, files, layout, migration,
        launch_option::{self, LaunchOption},
        names::{Names, Outfit},
        plan::{ModIds, Plan},
        problems::{self, ProblemKind},
        quality,
        testing::Library,
        worker::fake::{self, Tools},
    },
    *,
};
use crate::{
    mods::store,
    prelude::*,
};

mod presets;

const SKIN: &str = "skinpack/char_377_gdglow.ab";
const BASE: &str = "chararts/char_377_gdglow.ab";
const OPERATOR: &str = "澄闪";
const ART: &str = "夏卉 FA394 · 立绘";
const BATTLE: &str = "夏卉 FA394 · 战斗小人";
const STAGE: &str = "原皮 · 立绘 · 精二";
const PACK: [(&str, &str); 3] = [
    ("illust_char_377_gdglow_summer#12.png", SKIN),
    ("front_char_377_gdglow_summer#12.png", SKIN),
    ("front_char_377_gdglow_summer#12.skel", SKIN),
];

/// What the stand-ins do, and what they were asked.
#[derive(Default)]
struct Control {
    operator_reads: usize,
    running: bool,
    protocol: u64,
    last_patch: String,
    reject_patch: bool,
    /// The patch is taken but its answer never arrives.
    lose_answer: bool,
    reject_manifest: bool,
    /// How often the runtime does not answer yet.
    silent: usize,
    /// The game has no place for anything.
    no_place: bool,
    /// Files the tools cannot read.
    damaged: BTreeSet<String>,
    /// Bundles of the game that cannot be read.
    spoiled: Vec<String>,
    /// Patches wait at the tools until this is false.
    hold: bool,
    held: usize,
    /// The bundles of every patch.
    patches: Vec<Vec<String>>,
    /// Every build of the library, and every call of the loader.
    builds: Vec<Value>,
    calls: Vec<Vec<String>>,
    /// The tools enlarge pictures.
    enlarges: bool,
    /// The bundles that were looked at after a change, and the pages that were enlarged.
    looks: Vec<Vec<String>>,
    enlarged: Vec<String>,
}

struct Stand(Mutex<Control>, PathBuf, Condvar);

fn text_list(value: &Value) -> Vec<String> {
    Deserialize::deserialize(value).unwrap_or_default()
}

impl Stand {
    /// What each bundle is made of, and the Mods with a damaged file.
    fn plan(&self, request: &Value) -> (Vec<Value>, Vec<Value>) {
        let (damaged, spoiled) = {
            let control = self.0.lock().unwrap();
            (control.damaged.clone(), control.spoiled.clone())
        };
        let mut found: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut skipped = Vec::new();
        let library = PathBuf::from(request["library"].as_str().unwrap());
        for own in request["mods"].as_array().unwrap() {
            let (id, rows) = (own["id"].as_str().unwrap(), own["resources"].as_array().unwrap());
            let file = |row: &Value| row["file"].as_str().unwrap().to_owned();
            for row in rows {
                let path = files::join(&files::join(&library, own["folder"].as_str().unwrap()), &file(row));
                assert!(path.is_file(), "{}", path.display());
            }
            if let Some(bad) = rows.iter().map(file).find(|file| damaged.iter().any(|name| file.ends_with(name.as_str()))) {
                skipped.push(json!({ "mod": id, "code": "badPicture", "error": "cannot be read", "file": bad }));
                continue;
            }
            for row in rows {
                let bundle = row["bundle"].as_str().unwrap();
                if spoiled.iter().any(|name| name == bundle) {
                    skipped.push(json!({ "mod": id, "code": "gameFileDamaged", "error": "BadZipFile", "bundle": bundle }));
                    continue;
                }
                found.entry(row["bundle"].as_str().unwrap().to_owned()).or_default().push(format!("{id}/{}", file(row)));
            }
        }
        let rows = found.into_iter().map(|(logical, inputs)| json!({ "logical": logical, "inputs": inputs }));
        (rows.collect(), skipped)
    }

    /// One page of every bundle, which is another one with other Mods in it.
    fn missing(&self, bundles: &[Value]) -> Value {
        let control = self.0.lock().unwrap();
        let page = |row: &Value| {
            let key = store::digest(row.to_string().as_bytes());
            let bundle = row["logical"].as_str().unwrap();
            (!control.enlarged.contains(&key)).then(|| json!({ "key": key, "bundle": bundle, "mod": "one", "toWidth": 64, "toHeight": 64 }))
        };
        if control.enlarges { bundles.iter().filter_map(page).collect() } else { Value::Null }
    }

    fn build(&self, request: &Value) -> Value {
        if request["dryRun"] == true {
            let missing = self.0.lock().unwrap().no_place;
            let mods = request["mods"].as_array().unwrap().iter().filter(|_| missing);
            let skipped: Vec<_> = mods.map(|own| json!({ "mod": own["id"], "missing": ["x.png"] })).collect();
            return json!({ "success": true, "bundleCount": 0, "skippedMods": skipped });
        }
        let output = PathBuf::from(request["output"].as_str().unwrap());
        fs::create_dir_all(&output).unwrap();
        let (bundles, skipped) = self.plan(request);
        if request["patch"] != true {
            fs::write(output.join("manifest.tsv"), "fixture").unwrap();
            self.0.lock().unwrap().builds.push(request.clone());
            let (count, missing) = (bundles.len(), self.missing(&bundles));
            return json!({ "success": true, "missingTextures": missing, "bundles": bundles, "bundleCount": count, "resourceCount": 3, "skippedMods": skipped });
        }
        let keys = text_list(&request["bundles"]);
        let mut control = self.0.lock().unwrap();
        control.held += 1;
        self.2.notify_all();
        let mut control = self.2.wait_while(control, |control| control.hold).unwrap();
        control.patches.push(keys.clone());
        drop(control);
        let made = |key: &&String| bundles.iter().any(|row| row["logical"] == key.as_str());
        let removed: Vec<_> = keys.iter().filter(|key| !made(key)).map(|key| json!({ "logical": key })).collect();
        fs::write(output.join("manifest.tsv"), "fixture").unwrap();
        json!({ "success": true, "bundles": bundles, "removedBundles": removed, "skippedMods": skipped })
    }

    /// What the tools make of an unconverted bundle: two parts of one outfit. A picture in another
    /// format becomes the first of them.
    fn convert(&self, request: &Value) -> Value {
        let source = Path::new(request["source"].as_str().unwrap());
        let raw = files::inspect(source).unwrap().kind == files::ModKind::Bundle;
        let count = if raw { 2 } else { 1 };
        let folder = Path::new(request["output"].as_str().unwrap()).join("0");
        let place = folder.join("resources").join("0123456789abcdef");
        fs::create_dir_all(&place).unwrap();
        let rows = PACK[..count].iter().map(|(target, bundle)| {
            fs::write(place.join(target), "converted").unwrap();
            json!({ "file": format!("resources/0123456789abcdef/{target}"), "target": target, "bundle": bundle })
        });
        let manifest = json!({ "schemaVersion": 1, "resources": rows.collect::<Vec<_>>() });
        fs::write(folder.join(files::RESOURCE_MANIFEST), manifest.to_string()).unwrap();
        json!({ "success": true, "written": count, "inputs": [{ "folder": "0", "status": "changed", "unmatched": 0, "plans": [] }] })
    }
}

impl Tools for Stand {
    fn capabilities(&self) -> Vec<&'static str> {
        let mut all = vec!["manifest-error-v1", "explicit-resources-v1", "incremental-bundle-build-v10", "launch-state-v1"];
        if self.0.lock().unwrap().enlarges {
            all.extend(["enhance-v1", "texture-store-v1", "texture-hd-v1"]);
        }
        all
    }

    fn native(&self, arguments: &[&str]) -> Result<Value> {
        let mut control = self.0.lock().unwrap();
        control.calls.push(arguments.iter().map(|it| (*it).to_owned()).collect());
        if control.reject_manifest {
            control.reject_manifest = false;
            return Err(coded(super::super::component::INVALID_MANIFEST, "invalid manifest"));
        }
        Ok(json!({ "success": true }))
    }

    fn process(&self) -> Option<u32> {
        self.0.lock().unwrap().running.then_some(123)
    }

    fn runtime(&self, request: &str) -> Result<Value> {
        let mut control = self.0.lock().unwrap();
        if control.silent > 0 {
            control.silent -= 1;
            return Err(coded(super::super::runtime::NO_RUNTIME, "nobody answers"));
        }
        match request {
            "" => {}
            "?launch" => control.last_patch.clear(),
            patch => {
                ensure!(!control.reject_patch, "rejected patch");
                control.last_patch = patch.to_owned();
                ensure!(!control.lose_answer, "lost reply");
            }
        }
        Ok(json!({ "success": true, "protocol": control.protocol, "pid": 123, "lastPatch": control.last_patch,
            "manifest": self.1.join("manifest.tsv"), "patch": { "waiting": 0, "left": 1 } }))
    }

    fn worker(&self, request: &Value) -> Result<Value> {
        if request["action"] == "operator-parts" {
            self.0.lock().unwrap().operator_reads += 1;
            return Ok(json!({"success": true, "operators": {"char_377_gdglow": [SKIN]}}));
        }
        Ok(match request["action"].as_str() {
            Some("build-bundles") => self.build(request),
            Some("prepare") => {
                let sets = request["sets"].as_array().unwrap().iter().map(|set| {
                    let folder = Path::new(request["output"].as_str().unwrap()).join(set["id"].as_str().unwrap());
                    fs::create_dir_all(&folder).unwrap();
                    fs::write(folder.join("manifest.tsv"), "fixture").unwrap();
                    let bundles = self.plan(&json!({ "library": request["library"], "mods": set["mods"] })).0;
                    let missing = self.missing(&bundles);
                    self.0.lock().unwrap().looks.push(text_list(&set["bundles"]));
                    json!({ "id": set["id"], "bundles": [], "removedBundles": [], "missingTextures": missing })
                });
                json!({ "success": true, "sets": sets.collect::<Vec<_>>() })
            }
            Some("enhance") => {
                let keys = request["queue"].as_array().unwrap().iter().map(|page| page["key"].as_str().unwrap().to_owned());
                let keys: Vec<_> = keys.collect();
                self.0.lock().unwrap().enlarged.extend(keys.clone());
                json!({ "success": true, "done": keys, "failed": [] })
            }
            Some("convert") => self.convert(request),
            other => panic!("nobody asked the tools for {other:?} before"),
        })
    }
}

struct Fixture {
    library: Library,
    stand: Arc<Stand>,
    bundles: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        state::wait_for_library();
        enhance::forget_all();
        fake::set(None);
    }
}

impl Fixture {
    /// The library is ready once [`ready`] was called.
    fn new() -> Self {
        let library = Library::new();
        let bundles = library.root.join("PC-Bundles");
        let game = library.root.parent().unwrap().join("game").join("Arknights.exe");
        fs::create_dir_all(game.parent().unwrap()).unwrap();
        fs::write(&game, "not executed").unwrap();
        let outfit = Outfit {
            name_zh: "夏卉 FA394".into(),
            aliases: vec!["char_377_gdglow_summer#12".into()],
            ..Outfit::default()
        };
        let names = Names {
            operators: [("char_377_gdglow".to_owned(), OPERATOR.to_owned())].into(),
            sections: [(OPERATOR.to_owned(), vec![outfit])].into(),
            index: None,
        };
        let stand = Arc::new(Stand(Mutex::new(Control { protocol: 2, ..Control::default() }), bundles.clone(), Condvar::new()));
        fake::set(Some((stand.clone(), Arc::new(names))));
        config::update(|config| {
            config.set("arknightsLegacyDataRoot", &library.root);
            config.set("games", json!([{ "id": GAME, "modFolderPath": library.mods, "gamePath": game }]));
            for field in ["pinnedMods", "modOrders", "markedMods", "modAddedAt"] {
                config.unset(field);
            }
            Ok(())
        })
        .unwrap();
        Self { library, stand, bundles }
    }

    fn started() -> Self {
        let fixture = Self::new();
        ready().unwrap();
        fixture
    }

    fn control<R>(&self, change: impl FnOnce(&mut Control) -> R) -> R {
        change(&mut self.stand.0.lock().unwrap())
    }

    /// A package as an import unpacks it, before it is filed.
    fn unpack(&self, title: &str, resources: &[(&str, &str)], character: &str) -> PathBuf {
        let folder = self.library.mods.join(layout::INCOMING).join(character).join(title);
        let place = folder.join("resources").join(&store::digest(title.as_bytes())[..16]);
        fs::create_dir_all(&place).unwrap();
        let row = |(target, bundle): &(&str, &str)| {
            fs::write(place.join(target), format!("{title}{target}")).unwrap();
            json!({ "file": target, "target": target, "bundle": bundle })
        };
        let manifest = json!({ "schemaVersion": 1, "resources": resources.iter().map(row).collect::<Vec<_>>() });
        fs::write(place.join(files::RESOURCE_MANIFEST), manifest.to_string()).unwrap();
        folder
    }

    fn import(&self, title: &str, resources: &[(&str, &str)], character: &str) -> Vec<ModName> {
        let imported = prepare_imported_mod(&self.unpack(title, resources, character), false).unwrap();
        let name = |folder: &PathBuf| layout::identify(&self.library.mods, folder).unwrap().name;
        imported.installed.iter().map(name).collect()
    }

    /// Both versions of the outfit, called A版 and B版.
    fn import_pair(&self, resources: &[(&str, &str)]) {
        for version in ["A", "B"] {
            self.import(&format!("澄闪 · 夏卉 FA394 · 立绘＋小人（{version}版）"), resources, OPERATOR);
        }
    }

    /// The game runs with what is enabled now.
    fn run(&self) {
        prepare_loader().unwrap();
        self.control(|control| control.running = true);
    }

    fn on(&self) -> Vec<String> {
        let versions = layout::all_versions(&self.library.mods).unwrap();
        let mut names: Vec<_> = versions.into_iter().filter(|it| it.enabled).map(|it| it.mod_name).collect();
        names.sort();
        names
    }

    fn folder(&self, part: &str, version: &str) -> PathBuf {
        layout::character_root(&self.library.mods, OPERATOR).join(part).join(version)
    }

    /// Whether a build takes a version now.
    fn is_planned(&self, part: &str, version: &str) -> bool {
        current_plan().unwrap().supply(&ModIds::load(&self.library.mods).of(&self.folder(part, version))).is_some()
    }

    fn patches(&self) -> Vec<Vec<String>> {
        self.control(|control| control.patches.clone())
    }
}

fn named(part: &str, version: &str) -> ModName {
    ModName::new(OPERATOR, format!("{part}›{version}"))
}

fn toggle(name: &ModName, enable: bool) -> ToggleRequest {
    let ModName { character_name, mod_name } = name.clone();
    ToggleRequest { character_name, mod_name, enable, auto_reload: true }
}

fn using(names: &[ModName]) -> UseVersions {
    UseVersions { r#use: names.to_vec(), ..UseVersions::default() }
}

fn assert_done(outcome: Result<UseOutcome>) {
    assert!(matches!(outcome.unwrap(), UseOutcome::Done { reload_error: None, .. }));
}

fn assert_confirm(outcome: Result<UseOutcome>) -> (String, Vec<SwitchedVersion>) {
    match outcome.unwrap() {
        UseOutcome::Confirm { approval, conflicts } => (approval, conflicts),
        done => panic!("no question: {done:?}"),
    }
}

#[test]
fn independent_skins_of_a_summon_are_used_together_and_only_real_overlaps_are_asked_about() {
    let fixture = Fixture::started();
    const BUNDLE: &str = "skinpack/token_10003_cgbird_bird.ab";
    let add = |title: &str, skin: &str| {
        let targets = ["png", "skel", "atlas"].map(|kind| format!("token_10003_cgbird_bird_{skin}#1.{kind}"));
        fixture.import(title, &targets.each_ref().map(|target| (target.as_str(), BUNDLE)), "其他").remove(0)
    };
    let (witch, summer, other) = (add("挽歌", "witch"), add("流辉", "sightseer"), add("另一份挽歌", "witch"));
    let others = vec![witch.clone(), summer.clone(), other.clone()];
    let pick = |choice: Option<&ModName>, approval: Option<&str>| {
        let approval = approval.map(str::to_owned);
        use_part(UsePart { choice: choice.cloned(), others: others.clone(), expected: None, approval })
    };
    let active = |names: &[&ModName]| {
        let mut names: Vec<_> = names.iter().map(|name| name.mod_name.clone()).collect();
        names.sort();
        assert_eq!(fixture.on(), names);
    };
    assert_done(pick(Some(&witch), None));
    assert_done(pick(Some(&summer), None));
    active(&[&witch, &summer]);
    fixture.run();
    let (approval, conflicts) = assert_confirm(pick(Some(&other), None));
    assert_eq!(conflicts, [SwitchedVersion { name: witch.clone(), enabled: true }]);
    active(&[&witch, &summer]);
    assert!(fixture.control(|control| control.patches.is_empty()), "no patch before the answer");
    assert_done(pick(Some(&other), Some(&approval)));
    active(&[&other, &summer]);
    assert_eq!(fixture.control(|control| control.patches.clone()), [[BUNDLE]]);
    // An approval is for the set it was given for.
    let (stale, _) = assert_confirm(pick(Some(&witch), None));
    assert_done(use_part(UsePart { others: vec![other.clone()], ..UsePart::default() }));
    assert!(pick(Some(&witch), Some(&stale)).is_err());
    active(&[&summer]);
    assert_done(use_versions(using(&[summer.clone(), witch.clone()])));
    active(&[&witch, &summer]);
    assert_done(pick(None, None));
    active(&[]);
    let (approval, conflicts) = assert_confirm(use_versions(using(&others)));
    assert_eq!(conflicts, [SwitchedVersion { name: witch.clone(), enabled: false }]);
    active(&[]);
    assert_done(use_versions(UseVersions { approval: Some(approval), ..using(&others) }));
    active(&[&summer, &other]);
}

#[test]
fn operator_parts_survive_restarts_and_follow_a_replaced_list_with_the_same_version() {
    use super::super::{catalogue_cache, preview::operator_catalogue};

    let fixture = Fixture::new();
    let game = paths().game.unwrap();
    let root = game.with_file_name("Arknights_Data").join("PersistentData/Bundles");
    fs::create_dir_all(&root).unwrap();
    let list = root.join("hot_update_list.json");
    fs::write(&list, r#"{"versionId":"1","abInfos":[]}"#).unwrap();
    let file = catalogue_cache::file(&game, "operator-parts-v1.json").unwrap();
    let old = catalogue_cache::key(&game);
    catalogue_cache::save(&file, &old, &json!({"char_377_gdglow": [BASE]})).unwrap();
    assert_eq!(operator_catalogue()["char_377_gdglow"], [BASE]);
    assert_eq!(fixture.stand.0.lock().unwrap().operator_reads, 0);
    fs::write(&list, json!({"versionId": "1", "abInfos": [{"name": SKIN}]}).to_string()).unwrap();
    assert_eq!(operator_catalogue()["char_377_gdglow"], [SKIN]);
    assert_eq!(operator_catalogue()["char_377_gdglow"], [SKIN]);
    assert_eq!(fixture.stand.0.lock().unwrap().operator_reads, 1);
    assert!(catalogue_cache::load::<Value>(&file, &old).is_none());
    let saved = catalogue_cache::load::<Value>(&file, &catalogue_cache::key(&game)).unwrap();
    assert_eq!(saved["char_377_gdglow"], json!([SKIN]));
}

#[test]
fn missing_import_is_kept_out_of_bulk_use_until_the_game_lists_it_again() {
    let fixture = Fixture::started();
    let game = paths().game.unwrap();
    let root = game.parent().unwrap().join("Arknights_Data/StreamingAssets/AB/Windows");
    fs::create_dir_all(&root).unwrap();
    let list = root.join("hot_update_list.json");
    let write = |names: &[&str]| {
        let ab = names.iter().map(|name| json!({"name": name})).collect::<Vec<_>>();
        fs::write(&list, json!({"versionId": "test", "abInfos": ab}).to_string()).unwrap();
    };
    write(&[BASE]);
    fixture.control(|control| control.no_place = true);
    let item = fixture.unpack("missing", &PACK[..1], OPERATOR);
    let filed = prepare_imported_mod(&item, false).unwrap();
    assert_eq!(filed.unavailable, filed.installed);
    assert_eq!(filed.installed.len(), 1);
    assert!(filed.installed[0].exists());
    let names = describe_versions(&filed.installed);
    assert!(use_versions(using(&names)).is_err());
    assert!(fixture.on().is_empty());
    write(&[BASE, "skinpack/char_377_gdglow.aa11bb.ab"]);
    fixture.control(|control| control.no_place = false);
    assert_done(use_versions(using(&names)));
    assert_eq!(fixture.on().len(), 1);
}

#[test]
fn an_import_is_cut_by_part_and_a_raw_bundle_is_converted_and_filed_by_what_it_holds() {
    let fixture = Fixture::started();
    let mut names = fixture.import("澄闪 · 夏卉 FA394 · 立绘＋小人（A版）", &PACK, OPERATOR);
    names.sort();
    assert_eq!(names, [named(BATTLE, "A版"), named(ART, "A版")]);
    let raw = fixture.library.mods.join(layout::INCOMING).join("其他").join("下载的包");
    fs::create_dir_all(&raw).unwrap();
    fs::write(raw.join("char_377_gdglow.ab"), "UnityFS").unwrap();
    let imported = prepare_imported_mod(&raw, false).unwrap().installed;
    let mut names: Vec<_> = describe_versions(&imported).into_iter().map(|it| it.mod_name).collect();
    names.sort();
    assert_eq!(names, [format!("{BATTLE}›下载的包"), format!("{ART}›下载的包")]);
    let conversion: Value = store::json(&store::owner(&imported[0]), "conversion").unwrap();
    let original = fixture.library.root.join(conversion["original"].as_str().unwrap());
    assert_eq!(fs::read_to_string(original).unwrap(), "UnityFS");
    // A picture in another format goes through the tools too. Notes beside it stay.
    let loose = fixture.library.mods.join(layout::INCOMING).join("其他").join("另一种格式");
    fs::create_dir_all(&loose).unwrap();
    fs::write(loose.join("illust_char_377_gdglow_summer#12.webp"), "RIFF").unwrap();
    fs::write(loose.join("readme.txt"), "作者").unwrap();
    let imported = prepare_imported_mod(&loose, false).unwrap().installed;
    assert_eq!(describe_versions(&imported)[0].mod_name, format!("{ART}›另一种格式"));
    assert_eq!(fs::read_to_string(imported[0].join("readme.txt")).unwrap(), "作者");
    assert_eq!(files::inspect(&imported[0]).unwrap().identities[0].bundle, SKIN);
    assert!(fixture.on().is_empty());
    let mut top: Vec<_> = fs::read_dir(&fixture.library.mods).unwrap().map(|it| it.unwrap().file_name()).collect();
    top.retain(|name| *name != "干员" && !layout::is_category_folder(&name.to_string_lossy()));
    assert_eq!(top, [layout::MARKER]);
    assert!(toggle_mod(&toggle(&named(ART, "没有"), true)).is_err());
    // What cannot be filed leaves nothing behind.
    let empty = fixture.library.mods.join(layout::INCOMING).join("其他").join("空的");
    fs::create_dir_all(&empty).unwrap();
    fs::write(empty.join("说明.md"), "").unwrap();
    assert!(prepare_imported_mod(&empty, false).is_err() && !empty.exists());
}

#[test]
fn switching_a_version_on_takes_the_part_and_the_running_game_gets_that_bundle_alone() {
    let fixture = Fixture::started();
    let picture = [("illust_char_377_gdglow_2.png", BASE)];
    fixture.import_pair(&[&PACK[..], &picture].concat());
    assert_done(use_versions(using(&[named(ART, "A版"), named(BATTLE, "A版"), named(STAGE, "A版")])));
    let before = [named(STAGE, "A版"), named(BATTLE, "A版"), named(ART, "A版")].map(|name| name.mod_name);
    assert_eq!(fixture.on(), before);
    fixture.run();
    let result = toggle_mod(&toggle(&named(STAGE, "B版"), true)).unwrap();
    assert_eq!(result.displaced, [format!("{STAGE}›A版")]);
    assert!(result.auto_reloaded && result.refresh_required && result.reload_error.is_none());
    assert_eq!(fixture.control(|control| control.patches.clone()), [[BASE]]);
    let after = [named(STAGE, "B版"), named(BATTLE, "A版"), named(ART, "A版")].map(|name| name.mod_name);
    assert_eq!(fixture.on(), after);
    assert!(fixture.is_planned(STAGE, "B版") && !fixture.is_planned(STAGE, "A版"));
    assert_eq!(known_supplies().len(), 3);
    // A page that still shows the older state is refused.
    let others = vec![named(STAGE, "A版"), named(STAGE, "B版")];
    let pick = |expected: Option<BTreeMap<String, bool>>, approval| {
        use_part(UsePart { choice: Some(others[0].clone()), others: others.clone(), expected, approval })
    };
    assert!(pick(Some([(others[0].id(), true)].into()), None).is_err());
    // A failed live patch puts every folder back.
    fixture.control(|control| control.reject_patch = true);
    let (approval, _) = assert_confirm(pick(None, None));
    assert!(pick(None, Some(approval)).is_err());
    assert_eq!(fixture.on(), after);
    assert!(fixture.is_planned(STAGE, "B版"));
    // A single switch stays, and says that the game did not take it.
    let result = toggle_mod(&toggle(&others[1], false)).unwrap();
    assert_eq!(result.reload_error.as_deref(), Some("rejected patch"));
    fixture.control(|control| control.reject_patch = false);
    assert_done(use_part(UsePart { others, ..UsePart::default() }));
    assert_eq!(fixture.on(), [named(BATTLE, "A版"), named(ART, "A版")].map(|name| name.mod_name));
}

#[test]
fn another_choice_of_languages_makes_exactly_those_recordings_again() {
    let fixture = Fixture::started();
    let place = paths().game.unwrap().with_file_name("Arknights_Data").join("PersistentData/Bundles/audio/sound_beta_2");
    for folder in ["voice", "voice_custom"] {
        fs::create_dir_all(place.join(folder)).unwrap();
        fs::write(place.join(folder).join("char_377_gdglow.1f2e3d.ab"), "").unwrap();
    }
    let of = |folder: &str| format!("audio/sound_beta_2/{folder}/char_377_gdglow.ab");
    let chinese = of("voice_cn");
    let voices = fixture.import("澄闪 · 语音", &[("CN_001.wav", &chinese), ("CN_002.wav", &chinese)], OPERATOR);
    let art = fixture.import("澄闪 · 夏卉 FA394 · 立绘", &PACK[..1], OPERATOR);
    assert_eq!((voices.len(), art.len()), (1, 1));
    assert_done(use_versions(using(&[voices[0].clone(), art[0].clone()])));
    fixture.run();
    let plan = current_plan().unwrap();
    let row_of = |plan: &Plan| {
        let folder = resolve_mod(OPERATOR, &voices[0].mod_name).unwrap();
        plan.supply(&ModIds::load(&fixture.library.mods).of(&folder)).unwrap().row(|_| true).unwrap()
    };
    let heard = |plan: &Plan| -> Vec<String> {
        let mut bundles: Vec<_> = plan.bundles().into_keys().filter(|own| own.starts_with("audio/")).map(str::to_owned).collect();
        bundles.sort();
        bundles
    };
    // Nobody has the language they were made for, so every other one is heard in them.
    assert_eq!(heard(&plan), [of("voice"), of("voice_custom")]);
    let row = row_of(&plan);
    assert_eq!((row["resources"].as_array().unwrap().len(), &row["resources"][0]["bundle"]), (2, &json!(chinese)));
    assert!(row.get("voiceFolders").is_none());
    let one = ["voice".to_owned()];
    choose_voices(&voices[0], Some(&one)).unwrap();
    assert_eq!(fixture.patches(), [[of("voice_custom")]], "the other language has them already");
    let plan = current_plan().unwrap();
    assert_eq!(heard(&plan), [of("voice")]);
    assert_eq!(row_of(&plan)["voiceFolders"], json!(one));
    // Switched off, the language that had them gets its own back.
    assert_done(use_versions(UseVersions { release: voices.clone(), ..UseVersions::default() }));
    assert_eq!(fixture.patches().last().unwrap(), &[of("voice")]);
}

#[test]
fn a_batch_is_deployed_once_and_a_failing_switch_does_not_stop_the_others() {
    let fixture = Fixture::started();
    fixture.import_pair(&PACK);
    let mut batch = ToggleBatch::default();
    for version in ["A版", "没有", "B版"] {
        batch.stage(toggle(&named(ART, version), true));
    }
    let done = batch.commit();
    assert_eq!(done.results.iter().map(Result::is_ok).collect::<Vec<_>>(), [true, false, true]);
    assert_eq!(done.results[2].as_ref().unwrap().displaced, [format!("{ART}›A版")]);
    assert_eq!(fixture.on(), [format!("{ART}›B版")]);
    assert_eq!(done.changed.len(), 3);
    assert!(toggle_mod(&toggle(&named(ART, "B版"), true)).unwrap().already_in_state);
    // Of a set what can be used is, and the rest is listed.
    let set = SwitchSet { r#use: vec![named(ART, "A版"), named(BATTLE, "A版"), named(ART, "没有")], only: true, ..SwitchSet::default() };
    let done = switch_set(set).unwrap();
    assert_eq!((done.missing, done.changed.len()), (vec![named(ART, "没有")], 3));
    assert_eq!(fixture.on(), [format!("{BATTLE}›A版"), format!("{ART}›A版")]);
    fixture.control(|control| control.damaged.clear());
    let raw = fixture.folder(ART, "DISABLED_B版");
    fs::write(raw.join("char_377_gdglow.ab"), "UnityFS").unwrap();
    let done = switch_set(SwitchSet { r#use: vec![named(ART, "B版")], release: vec![named(BATTLE, "A版")], ..SwitchSet::default() }).unwrap();
    assert_eq!((done.left_out.len(), &done.left_out[0].version), (1, &named(ART, "B版")));
    assert_eq!(fixture.on(), [format!("{ART}›A版")]);
}

#[test]
fn an_older_library_is_brought_over_with_its_presets_and_dates() {
    let fixture = Fixture::new();
    let title = |version: &str| format!("澄闪 · 夏卉 FA394 · 立绘＋小人（{version}版）");
    fixture.library.add(&format!("{OPERATOR}/{}", title("A")), &PACK);
    fixture.library.add(&format!("{OPERATOR}/DISABLED_{}", title("B")), &PACK);
    let presets = paths::profile_dir().join("presets.json");
    let entry = |version: &str, keys: Value| json!({ "characterName": OPERATOR, "modName": title(version), "enabled": true, "bundleKeys": keys });
    let battle = format!("{SKIN}::battle::char_377_gdglow_summer#12");
    let preset = json!({ "id": "one", "name": "混搭", "mods": [entry("A", Value::Null), entry("B", json!([battle]))] });
    crate::json_store::write(&presets, &json!({ "presetsByGame": { "arknights": { "presets": [preset] } } })).unwrap();
    let former = format!("{OPERATOR}/{}", title("A"));
    config::update(|config| {
        config.set("modAddedAt", json!({ "game:arknights": { former.clone(): 42 } }));
        Ok(())
    })
    .unwrap();
    initialize();
    ready().unwrap();
    assert_eq!(fixture.on(), [format!("{BATTLE}›A版"), format!("{ART}›A版")]);
    let dates = config::read(|config| config.value("modAddedAt")["game:arknights"].clone());
    assert_eq!(dates[format!("{OPERATOR}/{ART}›A版")], 42);
    assert_eq!(dates[&former], Value::Null);
    let presets: Value = crate::json_store::read(&presets).unwrap();
    let mods = presets["presetsByGame"]["arknights"]["presets"][0]["mods"].as_array().unwrap();
    let mut mods: Vec<_> = mods.iter().map(|it| it["modName"].as_str().unwrap().to_owned()).collect();
    mods.sort();
    assert_eq!(mods, [format!("{BATTLE}›B版"), format!("{ART}›A版")]);
    assert!(status().layout.backup.unwrap().bytes > 0);
    assert!(change_layout_backup(BackupAction::Remove).unwrap().is_none());
    assert!(status().layout.backup.is_none());
    assert!(!migration::is_needed(&fixture.library.mods));
}

#[test]
fn a_renamed_version_keeps_its_place_in_the_lists_wherever_it_was_renamed() {
    let fixture = Fixture::started();
    fixture.import("澄闪 · 夏卉 FA394 · 立绘＋小人（A版）", &PACK, OPERATOR);
    assert_done(use_versions(using(&[named(ART, "A版"), named(BATTLE, "A版")])));
    config::update(|config| {
        config.set("pinnedMods", json!({ OPERATOR: [format!("{ART}›A版"), format!("{BATTLE}›A版")] }));
        Ok(())
    })
    .unwrap();
    let renamed = rename_version(&named(ART, "A版"), "红/色").unwrap();
    assert_eq!(renamed.mod_name, format!("{ART}›红_色"));
    let metadata: Value = store::json(&store::owner(&renamed.path), "metadata").unwrap();
    assert_eq!(metadata["displayName"], "红/色");
    fs::rename(fixture.folder(BATTLE, "A版"), fixture.folder(BATTLE, "我的 Chibi")).unwrap();
    assert!(tend());
    assert!(!tend());
    assert_eq!(fixture.on(), [format!("{BATTLE}›我的 Chibi"), format!("{ART}›红_色")]);
    assert!(fixture.is_planned(ART, "红_色") && fixture.is_planned(BATTLE, "我的 Chibi"));
    let pinned = config::read(|config| config.value("pinnedMods")[OPERATOR].clone());
    assert_eq!(pinned, json!([format!("{ART}›红_色"), format!("{BATTLE}›我的 Chibi")]));
}

#[test]
fn a_reload_keeps_unrelated_bundles_and_survives_a_lost_answer() {
    let fixture = Fixture::started();
    fixture.import("澄闪 · 夏卉 FA394 · 立绘（A版）", &PACK[..1], OPERATOR);
    let other = fixture.import("澄闪 · 原皮 · 立绘（C版）", &[("illust_char_377_gdglow_2.png", BASE)], OPERATOR).remove(0);
    let art = named(ART, "A版");
    assert!(reload_mod(&art).is_err(), "the game does not run");
    assert_done(use_versions(using(&[art.clone(), other])));
    fixture.run();
    fixture.control(|control| control.lose_answer = true);
    let result = reload_mod(&art).unwrap();
    assert!(result.auto_reloaded && result.refresh_required);
    assert_eq!((result.bundle_count, fixture.patches()), (1, vec![vec![SKIN.to_owned()]]));
    fixture.control(|control| control.lose_answer = false);
    let patch = PathBuf::from(fixture.control(|control| control.last_patch.clone()));
    assert!(patch.exists(), "the runtime still reads an accepted patch");
    // Nothing is different, so nothing is sent.
    assert!(!reload_changed().unwrap().auto_reloaded);
    // An edit outside of the manager is found, and only its bundle is made.
    let file = files::inspect(&fixture.folder(ART, "A版")).unwrap().resources[0].path.clone();
    fs::write(file, "another picture").unwrap();
    assert!(reload_changed().unwrap().auto_reloaded);
    assert_eq!(fixture.patches().len(), 2);
    // Back and forth between two states needs the tools once for each.
    assert_done(use_part(UsePart { others: vec![art.clone()], ..UsePart::default() }));
    assert_done(use_versions(using(&[art.clone()])));
    assert_done(use_part(UsePart { others: vec![art.clone()], ..UsePart::default() }));
    assert_eq!(fixture.patches().len(), 3);
    // An old runtime gets none.
    fixture.control(|control| control.protocol = 1);
    assert!(reload_mod(&art).is_err());
}

#[test]
fn a_large_change_waits_for_the_next_start_and_never_goes_one_by_one() {
    let fixture = Fixture::started();
    let names: Vec<ModName> = (0..130)
        .map(|number| {
            let (target, bundle) = (format!("bg_{number}.png"), format!("avg/bg/bg_{number}.ab"));
            fixture.import(&format!("背景 {number}"), &[(&target, &bundle)], "其他").remove(0)
        })
        .collect();
    assert_done(use_versions(using(&names)));
    fixture.run();
    // Taking everything away costs little and goes live.
    let pause = switch_set(SwitchSet { only: true, ..SwitchSet::default() }).unwrap();
    assert!(pause.reload.auto_reloaded && pause.changed.len() == 130);
    // Back to what the game was started with: it still has that.
    let resume = switch_set(SwitchSet { r#use: names.clone(), ..SwitchSet::default() }).unwrap();
    assert!(resume.reload_error.is_none() && !resume.reload.next_start);
    assert_eq!((fixture.patches().len(), fixture.control(|control| control.last_patch.clone())), (1, String::new()));
    // The game was started without them, so each would have to be made.
    switch_set(SwitchSet { only: true, ..SwitchSet::default() }).unwrap();
    fixture.control(|control| control.running = false);
    fixture.run();
    let count = fixture.patches().len();
    let all = switch_set(SwitchSet { r#use: names.clone(), ..SwitchSet::default() }).unwrap();
    assert!(all.reload.next_start && !all.reload.auto_reloaded);
    assert_eq!((fixture.patches().len(), fixture.on().len()), (count, 130));
    // A single switch still reaches the game, alone.
    assert_done(use_part(UsePart { others: vec![names[7].clone()], ..UsePart::default() }));
    let outcome = toggle_mod(&toggle(&names[7], true)).unwrap();
    assert!(outcome.auto_reloaded);
    assert_eq!(fixture.patches().last().unwrap(), &["avg/bg/bg_7.ab"]);
}

#[test]
fn switches_made_while_a_patch_is_built_go_together_as_the_next_one() {
    let fixture = Fixture::started();
    let names: Vec<ModName> = (0..4)
        .map(|number| {
            let (target, bundle) = (format!("bg_{number}.png"), format!("avg/bg/bg_{number}.ab"));
            fixture.import(&format!("背景 {number}"), &[(&target, &bundle)], "其他").remove(0)
        })
        .collect();
    fixture.run();
    fixture.control(|control| control.hold = true);
    std::thread::scope(|scope| {
        let first = scope.spawn(|| toggle_mod(&toggle(&names[0], true)));
        let waiting = fixture.stand.0.lock().unwrap();
        drop(fixture.stand.2.wait_while(waiting, |control| control.held == 0).unwrap());
        let others: Vec<_> = names[1..].iter().map(|name| scope.spawn(|| toggle_mod(&toggle(name, true)))).collect();
        // The pages show the choice although the game has not taken it.
        while fixture.on().len() < 4 || live::waiting() < 3 {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        fixture.control(|control| control.hold = false);
        fixture.stand.2.notify_all();
        for done in std::iter::once(first).chain(others) {
            assert!(done.join().unwrap().unwrap().auto_reloaded);
        }
    });
    let patches = fixture.patches();
    assert_eq!(patches.iter().map(Vec::len).collect::<Vec<_>>(), [1, 3]);
}

#[test]
fn a_damaged_mod_is_listed_and_holds_up_nobody_else() {
    let fixture = Fixture::started();
    fixture.import_pair(&[&PACK[..], &[("illust_char_377_gdglow_2.png", BASE)]].concat());
    assert_done(use_versions(using(&[named(ART, "A版"), named(BATTLE, "A版"), named(STAGE, "A版")])));
    // Deleted in Explorer, unconverted, and damaged inside.
    let picture = files::inspect(&fixture.folder(ART, "A版")).unwrap().resources[0].path.clone();
    fs::remove_file(picture).unwrap();
    fixture.control(|control| control.damaged = [PACK[1].0.to_owned()].into());
    let prepared = prepare_loader().unwrap();
    assert!(prepared.notice.unwrap().contains(ART));
    let request = fixture.control(|control| control.builds[0].clone());
    assert_eq!(request["mods"].as_array().unwrap().len(), 2);
    let listed: Vec<_> = problems::list().into_iter().map(|it| (it.version, it.kind)).collect();
    assert_eq!(listed, [(named(ART, "A版"), ProblemKind::Unreadable), (named(BATTLE, "A版"), ProblemKind::Damaged)]);
    // Switching another one works, and choosing the damaged one says why it does not.
    fixture.control(|control| control.running = true);
    assert_done(use_part(UsePart { others: vec![named(STAGE, "A版")], ..UsePart::default() }));
    let (approval, _) = assert_confirm(use_versions(using(&[named(BATTLE, "B版")])));
    let refused = use_versions(UseVersions { approval: Some(approval), ..using(&[named(BATTLE, "B版")]) }).unwrap_err();
    let text = format!("{refused:#}");
    assert!(text.contains("图片已损坏") && !text.contains("cannot be read"), "{text}");
    assert!(fixture.on().contains(&format!("{BATTLE}›A版")), "the folders are back");
}

#[test]
fn a_damaged_file_of_the_game_costs_one_bundle_until_the_game_is_repaired() {
    let fixture = Fixture::started();
    fixture.import_pair(&[("illust_char_377_gdglow_2.png", BASE), PACK[0]]);
    assert_done(use_versions(using(&[named(STAGE, "A版"), named(ART, "A版")])));
    fixture.control(|control| control.spoiled = vec![BASE.to_owned()]);
    let first = prepare_loader().unwrap();
    assert!(first.bundle_count == 1 && first.notice.unwrap().contains("官方启动器"));
    let listed = problems::list();
    assert_eq!((listed.len(), listed[0].kind, listed[0].files.clone()), (1, ProblemKind::GameFile, vec![BASE.to_owned()]));
    // The switch stays, and says why nothing is different on the screen.
    fixture.control(|control| control.running = true);
    let (approval, _) = assert_confirm(use_versions(using(&[named(STAGE, "B版")])));
    let done = use_versions(UseVersions { approval: Some(approval), ..using(&[named(STAGE, "B版")]) }).unwrap();
    let UseOutcome::Done { reload, .. } = done else { panic!("{done:?}") };
    assert!(reload.game_file_damaged && fixture.on().contains(&format!("{STAGE}›B版")));
    // Every start tries again, and the first after the repair is the last to build.
    fixture.control(|control| control.running = false);
    assert!(!prepare_loader().unwrap().cached && !prepare_loader().unwrap().cached);
    fixture.control(|control| control.spoiled.clear());
    let repaired = prepare_loader().unwrap();
    assert!(!repaired.cached && repaired.notice.is_none() && repaired.bundle_count == 2);
    assert!(prepare_loader().unwrap().cached && problems::list().is_empty());
}

#[test]
fn a_repacked_manifest_with_the_same_version_rechecks_once_and_keeps_the_bundle_cache() {
    let fixture = Fixture::started();
    fixture.import_pair(&PACK);
    assert_done(use_versions(using(&[named(ART, "A版")])));
    let root = paths().game.unwrap().with_file_name("Arknights_Data").join("PersistentData/Bundles");
    fs::create_dir_all(&root).unwrap();
    let list = root.join("hot_update_list.json");
    let name = "0123456789abcdef0123456789abcdef.idx";
    let original = json!({"versionId": "same", "abInfos": [{"name": name}], "manifestName": name});
    fs::write(&list, original.to_string()).unwrap();
    assert!(!prepare_loader().unwrap().cached);
    let retained = fixture.bundles.join("unchanged.ab");
    fs::write(&retained, "still reusable").unwrap();
    // Field order and optional metadata alone cannot be reasons to rebuild.
    let reordered = json!({"padding": "x".repeat(300), "manifestName": name, "versionId": "same"});
    fs::write(&list, reordered.to_string()).unwrap();
    assert!(prepare_loader().unwrap().cached);
    fs::write(&list, json!({"manifestName": "fedcba9876543210fedcba9876543210.idx", "versionId": "same"}).to_string()).unwrap();
    assert!(!prepare_loader().unwrap().cached);
    assert!(prepare_loader().unwrap().cached);
    fixture.control(|control| {
        assert_eq!(control.builds.len(), 2);
        assert_eq!(control.builds[0]["output"], control.builds[1]["output"]);
    });
    assert_eq!(fs::read_to_string(retained).unwrap(), "still reusable");
}

#[test]
fn a_launch_does_the_work_of_what_changed() {
    let fixture = Fixture::started();
    fixture.import_pair(&PACK);
    assert_done(use_versions(using(&[named(ART, "A版"), named(BATTLE, "A版")])));
    fixture.control(|control| control.damaged = [PACK[0].0.to_owned()].into());
    let builds = || fixture.control(|control| control.builds.len());
    let first = prepare_loader().unwrap();
    assert!(!first.cached && first.notice.unwrap().contains(ART));
    assert_eq!((builds(), first.bundle_count, first.resource_count), (1, 1, 3));
    let state: Value = serde_json::from_slice(&fs::read(fixture.bundles.join(".qaqr-build-state.json")).unwrap()).unwrap();
    assert_eq!(state["schemaVersion"], 3);
    assert_eq!(state["buildGeneration"], "incremental-bundle-build-v10");
    assert_eq!(state["resourceFingerprint"], current_plan().unwrap().fingerprint());
    assert_eq!(state["skippedMods"][0]["error"], "cannot be read");
    assert!(state.get("building").is_none());
    let request = fixture.control(|control| control.builds[0].clone());
    assert_eq!(request["skipUnboundMods"], true);
    assert_eq!((&request["quality"]["enabled"], &request["quality"]["mode"]), (&json!(true), &json!("quality")));
    assert_eq!(request["library"], json!(fixture.library.mods));
    // Mods that were left out are tried again only for another version of the game.
    fixture.control(|control| control.damaged.clear());
    launch().unwrap();
    let version = paths().game.unwrap().with_file_name("Arknights_Data").join("PersistentData").join("Bundles");
    fs::create_dir_all(&version).unwrap();
    fs::write(version.join("hot_update_list.json"), r#"{"versionId":"26-12-05","x":[]}"#).unwrap();
    let count = builds();
    launch().unwrap();
    assert_eq!(builds(), count + 1);
    // Nothing changed: the loader starts what is there, and no worker runs.
    fixture.control(|control| control.calls.clear());
    let launched = launch().unwrap();
    assert_eq!((builds(), launched.notice), (count + 1, None));
    let calls = fixture.control(|control| control.calls.iter().map(|call| call[0].clone()).collect::<Vec<_>>());
    assert_eq!(calls, ["--launch"]);
    assert!(prepare_loader().unwrap().cached);
    // A build the loader refuses is made again before anything is started.
    fixture.control(|control| control.reject_manifest = true);
    launch().unwrap();
    assert_eq!(builds(), count + 2);
    // Another version in use, another choice of enhancement.
    let (approval, _) = assert_confirm(use_versions(using(&[named(ART, "B版")])));
    assert_done(use_versions(UseVersions { approval: Some(approval), ..using(&[named(ART, "B版")]) }));
    assert!(!prepare_loader().unwrap().cached);
    let change = Some(quality::QualityChange::Global { mode: quality::HdMode::Off });
    quality::state(&quality::QualityRequest { change, ..Default::default() }).unwrap();
    assert!(!prepare_loader().unwrap().cached);
    assert_eq!(builds(), count + 4);
    fixture.control(|control| control.running = true);
    assert!(prepare_loader().is_err());
}

#[test]
fn a_switch_right_after_the_start_waits_for_the_runtime() {
    let fixture = Fixture::started();
    fixture.import_pair(&PACK);
    fixture.run();
    fixture.control(|control| control.silent = 1);
    assert!(use_versions(using(&[named(ART, "A版")])).is_err(), "somebody else started this game");
    assert!(fixture.on().is_empty());
    follow::start(123);
    fixture.control(|control| control.silent = 2);
    assert_done(use_versions(using(&[named(ART, "A版")])));
    assert_eq!((fixture.on().len(), fixture.patches().len()), (1, 1));
}

#[test]
fn a_version_that_was_made_ahead_needs_no_work_when_it_is_used() {
    let fixture = Fixture::started();
    fixture.import_pair(&PACK[..1]);
    assert_done(use_versions(using(&[named(ART, "A版")])));
    fixture.run();
    let part = format!("{SKIN}::illustration::char_377_gdglow_summer#12");
    variants::prepare(&part, &|| false).unwrap();
    let (approval, _) = assert_confirm(use_versions(using(&[named(ART, "B版")])));
    assert_done(use_versions(UseVersions { approval: Some(approval), ..using(&[named(ART, "B版")]) }));
    assert!(fixture.control(|control| !control.last_patch.is_empty()) && fixture.patches().is_empty());
}

#[test]
fn bundles_made_again_have_the_same_limit_as_switches() {
    let fixture = Fixture::started();
    fixture.run();
    let bundles = |count: usize| (0..count).map(|number| format!("skinpack/char_{number}_x.ab")).collect::<Vec<_>>();
    assert!(reload_bundles(bundles(101)).unwrap().next_start && fixture.patches().is_empty());
    assert!(reload_bundles(bundles(100)).unwrap().auto_reloaded);
}

#[test]
fn the_copies_of_earlier_versions_go_also_after_an_interruption() {
    let fixture = Fixture::started();
    let root = paths().root;
    let stage = format!("DISABLE_QAQR_stage_{}", uuid::Uuid::new_v4());
    let folder = |name: &str| root.join(name);
    let copy = |name: &str, mark: bool| {
        fs::create_dir_all(folder(name).join("002a5aec5160509c9fe2")).unwrap();
        fs::write(folder(name).join("002a5aec5160509c9fe2").join("a.png"), "copy").unwrap();
        if mark {
            fs::write(folder(name).join(".qaqr-m4a.json"), r#"{"owner":"qaqr-arknights-v1"}"#).unwrap();
        }
    };
    let gone = |name: &str| crate::support::testing::wait_until(|| !folder(name).exists());
    copy("Resources", false);
    copy("DISABLE_QAQR_previous", true);
    prepare_loader().unwrap();
    gone("DISABLE_QAQR_previous");
    assert!(folder("Resources").join("002a5aec5160509c9fe2").join("a.png").exists(), "not known to be ours");
    // What an interruption left is found at the next start, although nothing is built.
    copy("Resources", true);
    copy(&stage, false);
    crate::support::testing::wait_until(|| {
        assert!(prepare_loader().unwrap().cached);
        !folder("Resources").exists() && !folder(&stage).exists()
    });
    assert!(fixture.library.mods.exists());
    assert!(files::read_folder(&root).unwrap().iter().all(|child| !child.name.starts_with("DISABLE_QAQR")));
}

#[test]
fn another_choice_of_pictures_ends_the_build_that_takes_them_in_and_no_other() {
    let _fixture = Fixture::started();
    let choose = |mode| {
        let change = Some(quality::QualityChange::Global { mode });
        quality::state(&quality::QualityRequest { change, ..Default::default() })
    };
    let _busy = state::Busy::operation().unwrap();
    assert!(choose(quality::HdMode::Fast).is_err());
    let token = CancelToken::new();
    state::with(|state| state.refresh = Some(token.clone()));
    assert_eq!(choose(quality::HdMode::Fast).unwrap().quality.mode, quality::HdMode::Fast);
    assert!(token.is_canceled());
}

/// The tools enlarge, and nothing was chosen yet.
fn enlarging() -> Fixture {
    let fixture = Fixture::started();
    fixture.control(|control| control.enlarges = true);
    fixture.import_pair(&PACK);
    assert_done(use_versions(using(&[named(ART, "A版")])));
    choose(quality::HdMode::Off);
    prepare_loader().unwrap();
    fixture
}

fn choose(mode: quality::HdMode) {
    let change = Some(quality::QualityChange::Global { mode });
    quality::state(&quality::QualityRequest { change, ..Default::default() }).unwrap();
}

/// Everything is enlarged, and the library's build has it.
fn all_done() -> bool {
    let status = enhance::status();
    !status.running && !status.unlisted && !status.preparing && status.left + status.ready == 0 && !state::is_busy()
}

#[test]
fn enlarging_starts_when_it_is_turned_on_also_after_the_store_was_emptied() {
    let fixture = enlarging();
    enhance::set_paused(true).unwrap();
    assert!(fixture.control(|control| control.enlarged.is_empty()));
    choose(quality::HdMode::Quality);
    crate::support::testing::wait_until(|| fixture.control(|control| !control.enlarged.is_empty()) && all_done());
    // One build listed the pages, another one took them in.
    assert_eq!(fixture.control(|control| (control.builds.len(), control.looks.len())), (3, 0));
    // A pause is shown although the pages are not listed yet, and it can be ended.
    enhance::set_paused(true).unwrap();
    launch_option::set_enabled(LaunchOption::OriginalHd, true, &paths().game.unwrap()).unwrap();
    assert!(!enhance::status().waiting.is_some_and(|waiting| waiting == enhance::Waiting::Paused), "turned on by the user");
    crate::support::testing::wait_until(all_done);
    enhance::set_paused(true).unwrap();
    launch_option::set_enabled(LaunchOption::OriginalHd, false, &paths().game.unwrap()).unwrap();
    let status = enhance::status();
    assert_eq!((status.unlisted, status.waiting), (true, Some(enhance::Waiting::Paused)));
    enhance::set_paused(false).unwrap();
    crate::support::testing::wait_until(all_done);
}

#[test]
fn work_that_an_earlier_version_left_paused_goes_on() {
    let fixture = enlarging();
    enhance::set_paused(true).unwrap();
    enhance::forget_all();
    fs::write(paths().root.join("enhance-queue.json"), r#"{"mode":"off","pages":[],"done":0,"fresh":[],"failed":{},"revision":52}"#).unwrap();
    settings_of_quality();
    enhance::resume();
    crate::support::testing::wait_until(|| fixture.control(|control| !control.enlarged.is_empty()) && all_done());
}

/// Turned on in an earlier version, which only saved it.
fn settings_of_quality() {
    crate::games::settings::update_game(GAME, |game| {
        game.set("arknightsQuality", json!({ "enabled": true, "mode": "quality" }));
    })
    .unwrap();
}

#[test]
fn a_switch_has_only_its_own_bundles_looked_at() {
    let fixture = enlarging();
    fixture.import("别的", &[("other.png", "skinpack/char_2_other.ab")], OPERATOR);
    choose(quality::HdMode::Quality);
    crate::support::testing::wait_until(|| fixture.control(|control| !control.enlarged.is_empty()) && all_done());
    let (builds, pages) = fixture.control(|control| (control.builds.len(), control.enlarged.len()));
    let (approval, _) = assert_confirm(use_versions(using(&[named(ART, "B版")])));
    assert_done(use_versions(UseVersions { approval: Some(approval), ..using(&[named(ART, "B版")]) }));
    crate::support::testing::wait_until(|| fixture.control(|control| control.enlarged.len() > pages) && all_done());
    fixture.control(|control| {
        assert_eq!((control.looks.len(), control.looks[0].len(), control.enlarged.len()), (1, 1, pages + 1));
        assert_eq!(control.builds.len(), builds + 1, "the build takes the new page in");
    });
    // What was enlarged before is not done again.
    let (approval, _) = assert_confirm(use_versions(using(&[named(ART, "A版")])));
    assert_done(use_versions(UseVersions { approval: Some(approval), ..using(&[named(ART, "A版")]) }));
    crate::support::testing::wait_until(|| fixture.control(|control| control.looks.len() == 2) && all_done());
    fixture.control(|control| assert_eq!((control.enlarged.len(), control.builds.len()), (pages + 1, builds + 1)));
}
