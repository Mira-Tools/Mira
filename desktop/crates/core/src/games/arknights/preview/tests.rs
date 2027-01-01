//! Opening, unpacking and keeping previews, with tools and a library made up for each test.

use std::{
    fs,
    sync::{Arc, Mutex, mpsc},
    time::{Duration, SystemTime},
};

use super::{
    service::{Folders, Host, Opening, Previews},
    *,
};
use crate::{
    characters::skins::AppearanceSection,
    games::arknights::{
        effective_preview::Merge,
        names::{Names, Outfit},
        quality::Quality,
        resource_groups::PartKind,
        storage,
        story_index::StoryCatalogue,
    },
    task::CancelToken,
};

type Ask = Box<dyn Fn(&Value, Priority) -> Result<Value> + Send + Sync>;

struct Fake {
    folder: tempfile::TempDir,
    ask: Ask,
    outfits: Vec<AppearanceSection>,
    enabled: Mutex<Vec<EnabledMod>>,
    merges: Mutex<Vec<String>>,
    names: Names,
}

impl Fake {
    fn new(ask: impl Fn(&Value, Priority) -> Result<Value> + Send + Sync + 'static) -> Self {
        Self {
            folder: tempfile::tempdir().unwrap(),
            ask: Box::new(ask),
            outfits: Vec::new(),
            enabled: Mutex::default(),
            merges: Mutex::default(),
            names: Names::default(),
        }
    }

    /// Writes a file of a Mod and returns the Mod's folder.
    fn file(&self, mod_name: &str, name: &str, content: &str) -> PathBuf {
        let folder = self.folder.path().join("Mods/Demo").join(mod_name);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(name), content).unwrap();
        folder
    }

    fn with_game(self) -> Self {
        let game = self.game();
        fs::create_dir_all(game.parent().unwrap()).unwrap();
        fs::write(game, "").unwrap();
        self
    }

    fn game(&self) -> PathBuf {
        self.folder.path().join("game/Arknights.exe")
    }
}

impl Host for Fake {
    fn paths(&self) -> Folders {
        let root = self.folder.path().to_owned();
        Folders { library: root.join("Mods"), root, game: Some(self.game()).filter(|game| game.exists()) }
    }
    fn is_supported(&self) -> bool {
        true
    }
    fn mod_folder(&self, _: &str, mod_name: &str) -> Result<PathBuf> {
        let folder = self.folder.path().join("Mods/Demo");
        let found = [mod_name.to_owned(), format!("DISABLED_{mod_name}")].map(|name| folder.join(name));
        found.into_iter().find(|folder| folder.exists()).context("no such Mod")
    }
    fn character_ids(&self, _: &str) -> Vec<String> {
        vec!["char_001_demo".into()]
    }
    fn outfits(&self, _: &str) -> Vec<AppearanceSection> {
        self.outfits.clone()
    }
    fn game_version(&self, _: &Path) -> String {
        "1".into()
    }
    fn ask(&self, request: Value, priority: Priority) -> Result<Value> {
        // The tools refuse this.
        if let (Some(source), Some(output)) = (request["source"].as_str(), request["output"].as_str()) {
            let (source, output) = (Path::new(source), Path::new(output));
            assert!(!source.starts_with(output) && !output.starts_with(source), "{output:?} and {source:?} lie in each other");
        }
        (self.ask)(&request, priority)
    }
    fn is_warm(&self) -> bool {
        true
    }
    fn enabled_mods(&self, bundles: &HashSet<String>) -> Result<Vec<EnabledMod>> {
        let enabled = self.enabled.lock().unwrap().clone();
        Ok(enabled.into_iter().filter(|own| own.parts.iter().any(|part| bundles.contains(&part.bundle))).collect())
    }
    fn merge(&self, merge: Merge<'_>) -> Result<PathBuf> {
        let file = merge.folder.join("merged.ab");
        if !file.exists() {
            self.merges.lock().unwrap().push(merge.bundle.to_owned());
            fs::create_dir_all(merge.folder)?;
            fs::write(&file, "merged")?;
        }
        Ok(file)
    }
    fn quality(&self) -> Quality {
        Quality::default()
    }
    fn original_hd(&self) -> bool {
        false
    }
    fn names(&self) -> Arc<Names> {
        Arc::new(self.names.clone())
    }
}

fn id(letter: char) -> String {
    letter.to_string().repeat(16)
}

fn source(mod_name: &str) -> PreviewSource {
    PreviewSource::Mod { character_name: "Demo".into(), mod_name: mod_name.into() }
}

/// Answers a listing with these items, and unpacking with a picture for each.
fn pictures(request: &Value, items: Value) -> Value {
    if request["action"] == "preview-index" {
        return json!({ "success": true, "items": items, "bundles": [], "warnings": [] });
    }
    let output = PathBuf::from(request["output"].as_str().unwrap());
    for id in request["items"].as_array().unwrap() {
        let folder = output.join(id.as_str().unwrap());
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("result.json"), r#"{"image":"image.png","width":1,"height":1}"#).unwrap();
        image::RgbaImage::from_pixel(640, 320, image::Rgba([200, 100, 50, 255])).save(folder.join("image.png")).unwrap();
    }
    json!({ "success": true })
}

fn age(path: &Path, seconds: u64) {
    let file = fs::OpenOptions::new().write(true).open(path).unwrap();
    file.set_modified(SystemTime::now() - Duration::from_secs(seconds)).unwrap();
}

#[test]
fn a_mod_is_listed_once_for_each_state_and_its_items_are_unpacked_once() {
    let (sender, asked) = mpsc::channel();
    let sender = Mutex::new(sender);
    let mut host = Fake::new(move |request, priority| {
        sender.lock().unwrap().send((request["action"].as_str().unwrap().to_owned(), priority)).unwrap();
        let items = json!([
            { "id": id('a'), "kind": "image" }, { "id": id('b'), "kind": "spine", "role": "front", "subject": "char_001_demo_summer#1" },
            { "id": id('c'), "kind": "image", "subject": "char_001_demo_2" }
        ]);
        Ok(pictures(request, items))
    });
    host.outfits = vec![AppearanceSection {
        name_zh: "Summer".into(),
        aliases: vec!["char_001_demo@summer#1".into()],
        ..Default::default()
    }];
    let folder = host.file("DISABLED_Mod", "art.ab", "bundle");
    let previews = Previews::new(host);
    let opened = previews.open(&source("Mod"), Opening::default()).unwrap();
    assert_eq!((opened.items[1].skin.as_str(), opened.items[2].base), ("Summer", true));
    assert_eq!(previews.open(&source("Mod"), Opening::default()).unwrap().key, opened.key);
    let request = ExtractRequest::new(source("Mod"), opened.key.clone(), vec![id('a')]);
    let files = previews.extract(&request).unwrap().remove(&id('a')).unwrap();
    assert!(files.picture().unwrap().path.is_file());
    previews.extract(&request).unwrap();
    assert!(previews.extract(&ExtractRequest { ids: vec!["../outside".into()], ..request.clone() }).is_err());
    let asked: Vec<_> = asked.try_iter().collect();
    assert_eq!(asked, [("preview-index".to_owned(), Priority::User), ("preview-extract".to_owned(), Priority::User)]);
    // A list the last run did not finish writing is asked for again.
    fs::write(previews.root().join(&opened.key).join("index.json"), "{\"items\":").unwrap();
    assert_eq!(previews.open(&source("Mod"), Opening::default()).unwrap(), opened);
    // Switching a Mod on only renames its folder. Another file makes it another Mod.
    fs::rename(&folder, folder.with_file_name("Mod")).unwrap();
    assert_eq!(previews.open(&source("Mod"), Opening::default()).unwrap().key, opened.key);
    previews.host.file("Mod", "art.ab", "another bundle");
    assert!(previews.extract(&request).is_err());
    assert_ne!(previews.open(&source("Mod"), Opening::default()).unwrap().key, opened.key);
}

#[test]
fn unpacking_names_the_same_work_once_whatever_the_selection_order() {
    let host = Fake::new(|request, _| {
        if request["action"] == "preview-index" {
            return Ok(json!({ "items": [] }));
        }
        assert_eq!(request["items"], json!([id('a'), id('b')]));
        Ok(json!({ "results": { id('a'): { "model": "a.json" }, id('b'): { "image": "b.png" } } }))
    });
    host.file("Art", "art.ab", "unchanged");
    let previews = Previews::new(host);
    let key = previews.open(&source("Art"), Opening::default()).unwrap().key;
    for ids in [vec![id('b'), id('a'), id('b')], vec![id('a'), id('b')]] {
        let results = previews.extract(&ExtractRequest::new(source("Art"), &key, ids)).unwrap();
        assert_eq!(results[&id('a')].model.as_deref(), Some("a.json"));
        assert_eq!(results[&id('b')].image.as_deref(), Some("b.png"));
    }
}

/// A Mod of whole models and pictures is read where it lies, without the tools.
#[test]
fn a_loose_mod_is_listed_drawn_and_followed_without_the_tools() {
    let asked = Arc::new(Mutex::new(0));
    let count = asked.clone();
    let host = Fake::new(move |request, _| {
        *count.lock().unwrap() += 1;
        bail!("nobody asks the tools: {request}")
    });
    let skeleton = json!({
        "skeleton": { "spine": "3.8.99" }, "bones": [{ "name": "root" }],
        "slots": [{ "name": "body", "bone": "root", "attachment": "a" }],
        "skins": [{ "name": "default", "attachments": { "body": { "a": { "width": 80, "height": 40 } } } }],
        "animations": { "Idle": {} }
    });
    let folder = host.file("Mod", "front_char_001_demo_summer#1.skel", &skeleton.to_string());
    host.file("Mod", "front_char_001_demo_summer#1.atlas", "page.png\nsize: 8,8\na\nbounds: 0,0,8,8\n");
    let picture = |name: &str, color: [u8; 4]| image::RgbaImage::from_pixel(8, 8, image::Rgba(color)).save(folder.join(name)).unwrap();
    picture("front_char_001_demo_summer#1.png", [255, 0, 0, 255]);
    picture("illust_char_001_demo_2.png", [0, 255, 0, 255]);
    picture("illust_char_001_demo_2[alpha].png", [255, 255, 255, 255]);
    picture("illust_char_001_demo_2b.png", [0, 255, 0, 255]);
    let previews = Previews::new(host);
    let listing = previews.open(&source("Mod"), Opening { comparison: true, ..Default::default() }).unwrap();
    let shown: Vec<_> = listing.items.iter().map(|item| (item.name.as_str(), item.kind, item.role, listing.part_keys[&item.id].as_str())).collect();
    let (figure, art) = ("skinpack/char_001_demo.ab::battle::char_001_demo_summer#1", "chararts/char_001_demo.ab::illustration::char_001_demo_2");
    assert_eq!(shown, [
        ("front_char_001_demo_summer#1", ItemKind::Spine, Some(Role::Front), figure),
        ("illust_char_001_demo_2.png", ItemKind::Image, None, art),
        ("illust_char_001_demo_2b.png", ItemKind::Image, None, art),
    ]);
    assert_eq!((listing.items[1].stage, listing.items[2].companion_of.as_str()), (Some(Stage::Elite2), listing.items[1].id.as_str()));
    assert_eq!(listing.atlas_files.len(), 1, "the page of the model is no picture of its own");
    let cancel = CancelToken::new();
    let Some(ImageSource::File { path, .. }) = previews.still(&source("Mod"), figure, &cancel).unwrap() else { panic!("no picture") };
    let drawn = image::open(path).unwrap().into_rgba8();
    assert!(drawn.get_pixel(drawn.width() / 2, drawn.height() / 2).0[0] > 240);
    let request = ExtractRequest::new(source("Mod"), listing.key.clone(), vec![listing.items[1].id.clone()]);
    let page = previews.extract(&request).unwrap().remove(&listing.items[1].id).unwrap().picture().unwrap();
    assert_eq!((page.path, page.mask.is_some()), (folder.join("illust_char_001_demo_2.png"), true));
    // Switched off it lies somewhere else and is the same.
    let moved = folder.with_file_name("DISABLED_Mod");
    fs::rename(&folder, &moved).unwrap();
    let page = previews.extract(&request).unwrap().remove(&listing.items[1].id).unwrap().picture().unwrap();
    assert_eq!(page.path, moved.join("illust_char_001_demo_2.png"));
    // Pages without their skeleton need the one of the game.
    previews.host.file("Pages", "front_char_001_demo_summer#1.png", "page");
    assert!(previews.open(&source("Pages"), Opening::default()).is_err());
    assert_eq!(*asked.lock().unwrap(), 1);
}

#[test]
fn a_missing_file_kept_as_an_error_is_unpacked_again_through_a_rename() {
    let (sender, asked) = mpsc::channel();
    let sender = Mutex::new(sender);
    let host = Fake::new(move |request, _| {
        if request["action"] == "preview-index" {
            return Ok(json!({ "items": [{ "id": id('a'), "kind": "image" }, { "id": id('b'), "kind": "image" }] }));
        }
        assert_eq!(request["items"], json!([id('b')]));
        let folder = PathBuf::from(request["source"].as_str().unwrap());
        let output = PathBuf::from(request["output"].as_str().unwrap());
        assert!(!output.join(id('b')).join("result.json").exists());
        sender.lock().unwrap().send(folder.file_name().unwrap().to_string_lossy().into_owned()).unwrap();
        if folder.ends_with("DISABLED_Art") {
            fs::rename(&folder, folder.with_file_name("Art")).unwrap();
            bail!("Source moved");
        }
        Ok(json!({ "results": { id('b'): { "image": "image.png" } } }))
    });
    host.file("DISABLED_Art", "art.ab", "unchanged");
    let previews = Previews::new(host);
    let key = previews.open(&source("Art"), Opening::default()).unwrap().key;
    for (id, result) in [(id('a'), json!({ "image": "kept.png" })), (id('b'), json!({ "error": "[Errno 2] No such file or directory" }))] {
        let folder = previews.root().join(&key).join(id);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("result.json"), result.to_string()).unwrap();
    }
    let results = previews.extract(&ExtractRequest::new(source("Art"), key, vec![id('a'), id('b')])).unwrap();
    assert_eq!(asked.try_iter().collect::<Vec<_>>(), ["DISABLED_Art", "Art"]);
    assert_eq!(results[&id('a')].image.as_deref(), Some("kept.png"));
    assert_eq!(results[&id('b')].image.as_deref(), Some("image.png"));
}

#[test]
fn covers_and_hovering_never_remove_what_is_on_screen_or_being_written() {
    let gate = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
    let waiting = gate.clone();
    let host = Fake::new(move |request, _| {
        if request["action"] != "preview-index" && request["source"].as_str().is_some_and(|folder| folder.ends_with("pending")) {
            let open = waiting.0.lock().unwrap();
            drop(waiting.1.wait_while(open, |open| !*open).unwrap());
        }
        Ok(pictures(request, json!([{ "id": id('a'), "kind": "image" }])))
    })
    .with_game();
    let picked = host.file("picked", "bundle.ab", "bundle").join("bundle.ab");
    let mut previews = Previews::new(host);
    previews.limit = 20 << 10;
    let previews = previews;
    let open = |name: &str, priority| {
        previews.host.file(name, "note.ab", name);
        previews.open(&source(name), Opening { priority, ..Default::default() }).unwrap().key
    };
    let key = open("pending", Priority::Prefetch);
    let request = ExtractRequest::new(source("pending"), key, vec![id('a')]);
    std::thread::scope(|scope| {
        let writing = scope.spawn(|| previews.extract(&request).unwrap());
        let mut shown = Vec::new();
        let game = PreviewSource::Game { character_name: "Demo".into(), effective: false };
        previews.host.file("shown", "note.ab", "shown");
        for source in [source("shown"), game, PreviewSource::File { path: picked.clone() }] {
            let key = previews.open(&source, Opening::default()).unwrap().key;
            let request = ExtractRequest::new(source, key.clone(), vec![id('a')]);
            shown.push(previews.extract(&request).unwrap()[&id('a')].picture().unwrap().path);
            age(&previews.root().join(&key).join("index.json"), 1000);
        }
        for at in 0..80 {
            open(&format!("other-{at}"), if at % 2 == 0 { Priority::Prefetch } else { Priority::Background });
        }
        // A folder that was renamed to be removed can stay a moment while another program reads it.
        let kept = fs::read_dir(previews.root()).unwrap().flatten();
        let kept: Vec<_> = kept.filter(|entry| !entry.file_name().to_string_lossy().starts_with('.')).collect();
        let bytes: u64 = kept.iter().map(|entry| storage::size(&entry.path())).sum();
        assert!((5..80).contains(&kept.len()) && bytes <= previews.limit, "{} results take {bytes}", kept.len());
        *gate.0.lock().unwrap() = true;
        gate.1.notify_all();
        assert!(writing.join().unwrap()[&id('a')].picture().unwrap().path.is_file());
        assert!(shown.iter().all(|file| file.is_file()));
        // The versions of a part are on screen together: the Mods opened last stay too.
        for at in 0..8 {
            open(&format!("version-{at}"), Priority::User);
        }
        open("card", Priority::Background);
        assert!(shown[0].is_file());
        for at in 8..16 {
            open(&format!("version-{at}"), Priority::User);
        }
        open("next-card", Priority::Background);
        assert!(!shown[0].exists(), "a Mod opened long ago can go");
        assert!(shown[1..].iter().all(|file| file.is_file()), "the game and a picked file are other views");
    });
}

#[test]
fn a_still_outlives_the_files_it_was_drawn_from() {
    let (sender, asked) = mpsc::channel();
    let sender = Mutex::new(sender);
    let host = Fake::new(move |request, priority| {
        sender.lock().unwrap().send(priority).unwrap();
        Ok(pictures(request, json!([{ "id": id('a'), "kind": "image", "name": "illust_char_001_demo_1.png", "bundle": "chararts/char_001_demo.ab" }])))
    });
    host.file("art", "art.ab", "one");
    let previews = Previews::new(host);
    let part = "chararts/char_001_demo.ab::illustration::char_001_demo_1";
    let cancel = CancelToken::new();
    let still = |part: &str| previews.still(&source("art"), part, &cancel).unwrap();
    let Some(ImageSource::File { path, .. }) = still(part) else { panic!("no picture") };
    let picture = image::open(&path).unwrap();
    assert_eq!((picture.width(), picture.height()), (320, 160));
    assert_eq!(asked.try_iter().collect::<Vec<_>>(), [Priority::Prefetch; 2], "behind what the user looks at");
    let folder = previews.root().join(path.parent().unwrap().file_name().unwrap());
    fs::remove_dir_all(folder).unwrap();
    assert_eq!(still(part).unwrap(), ImageSource::File { path: path.clone(), version: version(&path) });
    assert_eq!(asked.try_iter().count(), 0, "and read without the tools");
    assert_eq!(still("chararts/char_001_demo.ab::illustration::char_001_demo_2"), None, "another part has its own");
    previews.host.file("art", "art.ab", "another");
    let Some(ImageSource::File { path: next, .. }) = still(part) else { panic!("no picture") };
    assert_ne!(next, path, "a changed Mod is drawn anew");
    cancel.cancel();
    fs::remove_file(&next).unwrap();
    assert!(is_canceled(&previews.still(&source("art"), part, &cancel).unwrap_err()), "giving up says nothing about the part");
}

fn version(path: &Path) -> String {
    let modified = fs::metadata(path).unwrap().modified().unwrap();
    modified.duration_since(SystemTime::UNIX_EPOCH).unwrap().as_millis().to_string()
}

fn part(bundle: &str, key: &str, targets: &[&str]) -> BundlePart {
    BundlePart {
        key: key.to_owned(),
        bundle: bundle.to_owned(),
        kind: PartKind::Bundle,
        enabled: true,
        targets: targets.iter().map(|target| (*target).to_owned()).collect(),
        ..Default::default()
    }
}

fn enabled(folder: PathBuf, name: &str, part: BundlePart) -> EnabledMod {
    let entry = ModEntry { path: folder, name: format!("Demo/{name}") };
    EnabledMod { entry, character_name: "Demo".into(), mod_name: name.into(), parts: vec![part] }
}

#[test]
fn the_game_browser_shows_merged_bundles_until_the_mod_is_switched_off() {
    const BUNDLE: &str = "chararts/char_001_demo.ab";
    let host = Fake::new(|request, _| {
        let merged = request["source"].is_string();
        let own = id(if merged { 'b' } else { 'a' });
        if request["action"] == "preview-index" {
            let item = json!({ "id": own, "source": BUNDLE, "name": "char_001_demo_1", "kind": "image", "type": "Sprite" });
            return Ok(json!({ "items": [item], "bundles": [BUNDLE] }));
        }
        assert_eq!(request["items"], json!([own]));
        Ok(json!({ "results": { own: { "image": if merged { "merged.png" } else { "original.png" } } } }))
    })
    .with_game();
    let folder = host.file("Art", "illust_char_001_demo_1.png", "override");
    let own = enabled(folder, "Art", part(BUNDLE, &format!("{BUNDLE}::illustration::char_001_demo_1"), &[]));
    host.enabled.lock().unwrap().push(own);
    let previews = Previews::new(host);
    let show = |effective| {
        let source = PreviewSource::Game { character_name: "Demo".into(), effective };
        let listing = previews.open(&source, Opening::default()).unwrap();
        let mut results = previews.extract(&ExtractRequest::new(source, listing.key, vec![id('a')])).unwrap();
        (results.remove(&id('a')).unwrap().image.unwrap(), listing.replacements)
    };
    assert_eq!(show(false), ("original.png".into(), None));
    let (image, replacements) = show(true);
    assert_eq!(image, "merged.png");
    assert_eq!(replacements.unwrap()[&id('a')][0].mod_name, "Art");
    assert_eq!(show(true).0, "merged.png");
    previews.host.enabled.lock().unwrap().clear();
    assert_eq!(show(true).0, "original.png");
    assert_eq!(previews.host.merges.lock().unwrap().as_slice(), [BUNDLE]);
}

#[test]
fn only_the_changed_look_of_a_summon_is_marked_and_named_like_its_outfit() {
    const BUNDLE: &str = "skinpack/token_10014_bstalk_crab.ab";
    let look = |name: &str| PreviewItem {
        id: name.into(),
        source: BUNDLE.into(),
        name: format!("token_10014_bstalk_crab_{name}#4"),
        kind: ItemKind::Spine,
        role: Some(Role::Other),
        ..Default::default()
    };
    let mut items = vec![look("unveiling"), look("snow")];
    let own = enabled(PathBuf::new(), "Snow", part(BUNDLE, BUNDLE, &["token_10014_bstalk_crab_snow_4.skel"]));
    let changes = items::replacements(&items, &[BUNDLE.to_owned()], &[own]);
    assert_eq!((changes["snow"].len(), changes["unveiling"].len()), (1, 0));
    let merged = [PreviewItem { id: "merged".into(), ..look("snow") }];
    let places = crate::games::arknights::effective_preview::match_items(items.iter(), &merged);
    assert_eq!((places.get("snow"), places.get("unveiling")), (Some(&"merged"), None));
    let outfit = Outfit { name_zh: "未完成的礼物".into(), aliases: vec!["char_452_bstalk_snow#4".into()], ..Default::default() };
    let names = Names {
        operators: [("char_452_bstalk".into(), "豆苗".into())].into(),
        sections: [("豆苗".into(), vec![outfit])].into(),
        index: Some(Arc::new(StoryCatalogue::default())),
    };
    items::name_members(&mut items, &names);
    assert_eq!((items[1].title.as_str(), items[0].title.as_str()), ("未完成的礼物", ""));
}

#[test]
fn skeletons_use_the_key_of_their_outfit_whatever_they_are_called_inside() {
    let bundle = "chararts/char_107_liskam.ab";
    let key = |name: &str, role| preview_key(&PreviewItem { kind: ItemKind::Spine, name: name.into(), role: Some(role), ..Default::default() }, bundle);
    for role in [Role::Front, Role::Back, Role::Battle] {
        assert_eq!(key("char_107_liskarm", role), format!("{bundle}::battle::char_107_liskam"));
    }
    assert_eq!(key("build_char_107_liskam", Role::Build), format!("{bundle}::base::char_107_liskam"));
}
