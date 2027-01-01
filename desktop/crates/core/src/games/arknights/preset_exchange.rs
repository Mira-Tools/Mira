//! Presets in the form AMR reads and writes, as a file and as text.
//!
//! An item stands for one version of the sender with the parts it is of. This library keeps a
//! version for each part, so that one item can be several versions here. They are found by the hash
//! of the bundle they were imported from; one that only has the same name is offered and not taken.

use std::{
    collections::{HashMap, HashSet},
    io::{Read as _, Write as _},
    sync::{
        LazyLock, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use flate2::{Compression, read::DeflateDecoder, write::DeflateEncoder};
use regex::Regex;

use super::{
    GAME,
    described::is_page,
    filing,
    identity::{self, Known},
    layout, library, placement, plan,
    resource_groups::merged_key,
    service,
};
use crate::{
    desktop::notifications::{ChangeReason, MODS_CHANGED, ModsChanged},
    json_store,
    mods::{metadata, source_links, store},
    prelude::*,
    presets::service::{self as presets, Preset, PresetDraft, PresetMod},
    view::search::normalize,
};

const FORMAT: &str = "arknights-preset";
const TEXT: &str = "AKP1.";
const JSON_LIMIT: usize = 4 << 20;
const PRESET_LIMIT: usize = 50;
const ITEM_LIMIT: usize = 5000;
const PRESET_NAME: usize = 60;
const VERSION_NAME: usize = 120;
/// Fewer versions than this are described without a job in the task list.
const SHORT: usize = 40;

/// A version as the exchange describes it, or with `original` parts that show the game's own.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Item {
    /// As [`identity::exchange_parts`] writes them.
    pub parts: Vec<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub original: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub author: String,
    /// The page it is from, `http` or `https`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub link: String,
    /// The SHA-1 of what AMR keeps of it.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub file: String,
    /// The SHA-1 of the bundle it was imported from.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Shared {
    name: String,
    note: String,
    only: bool,
    items: Vec<Item>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Document {
    format: String,
    version: u32,
    app: String,
    time: String,
    presets: Vec<Shared>,
}

/// Whether the library has what an item names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Presence {
    Here,
    /// Of the same name and part, but not known to be the same.
    Similar,
    /// Some of its parts are not there.
    Missing,
}

/// An item with what was found for it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlannedItem {
    pub item: Item,
    /// The parts it is of, in words.
    pub about: String,
    pub here: Vec<PresetMod>,
    /// With the part of the item each is for.
    pub similar: Vec<(String, PresetMod)>,
    /// The user agreed to take the similar ones.
    pub accepted: bool,
    /// Parts of the item nothing was found for.
    pub missing: Vec<String>,
    /// An entry of a file this manager wrote earlier, which names versions by their folders.
    entry: Option<PresetMod>,
}

impl PlannedItem {
    pub fn presence(&self) -> Presence {
        if !self.missing.is_empty() {
            Presence::Missing
        } else if !self.similar.is_empty() {
            Presence::Similar
        } else {
            Presence::Here
        }
    }
}

/// A preset that is about to be added.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlannedPreset {
    pub name: String,
    pub note: String,
    pub only: bool,
    /// Without the parts that go back to the game.
    pub items: Vec<PlannedItem>,
    /// Those parts, by this manager's keys.
    pub originals: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ImportPlan {
    pub presets: Vec<PlannedPreset>,
}

fn clipped(text: &str, length: usize) -> String {
    text.trim().chars().take(length).collect()
}

/// What else a version is known by.
struct Described {
    title: String,
    package: String,
    author: String,
    link: String,
}

impl Described {
    fn of(known: &Known) -> Self {
        let about = metadata::read_mod_metadata(&known.folder);
        let origin: Map<String, Value> = store::json(&store::owner(&known.folder), filing::ORIGIN).unwrap_or_default();
        let title = Some(about.display_name()).filter(|title| !title.trim().is_empty());
        Self {
            title: title.unwrap_or_else(|| layout::version_label(&known.name.mod_name)).to_owned(),
            package: origin.get("source").and_then(Value::as_str).unwrap_or_default().to_owned(),
            author: about.text("author").to_owned(),
            link: source_links::read_source_url(&about).unwrap_or_default(),
        }
    }

    /// The package says more to someone who does not have the version.
    fn name(&self) -> &str {
        if self.package.is_empty() { &self.title } else { &self.package }
    }
}

fn item_of(known: &Known) -> Option<Item> {
    let parts = identity::exchange_parts(&known.part);
    if parts.is_empty() {
        return None;
    }
    let about = Described::of(known);
    Some(Item {
        parts,
        name: clipped(about.name(), VERSION_NAME),
        author: clipped(&about.author, VERSION_NAME),
        link: if is_page(&about.link) { about.link } else { String::new() },
        source: identity::source_hash(&known.folder).unwrap_or_default(),
        ..Default::default()
    })
}

fn shared(preset: &Preset, items: &HashMap<(String, String), Item>) -> Shared {
    let listed = preset.mods.iter().filter(|item| item.enabled).filter_map(|entry| {
        let known = items.get(&(entry.character_name.clone(), entry.mod_name.clone())).cloned();
        // Of one that is gone its name and part are left.
        known.or_else(|| {
            let parts = identity::exchange_parts(entry.part()?);
            let name = clipped(layout::version_label(&entry.mod_name), VERSION_NAME);
            (!parts.is_empty()).then(|| Item { parts, name, ..Default::default() })
        })
    });
    let originals = preset.originals.iter().map(|key| identity::exchange_parts(key)).filter(|parts| !parts.is_empty());
    let originals = originals.map(|parts| Item { parts, original: true, ..Default::default() });
    let items = listed.chain(preset.wanted.iter().cloned()).chain(originals).take(ITEM_LIMIT);
    Shared {
        name: clipped(&preset.name, PRESET_NAME),
        note: preset.description.clone(),
        only: preset.only,
        items: items.collect(),
    }
}

/// Presets by their ids in the exchange form. Reads the bundles of versions whose hash is not
/// known yet.
pub fn document(ids: &[String]) -> Result<Value> {
    let saved = presets::load_presets(GAME).presets;
    let wanted: Vec<_> = ids.iter().filter_map(|id| saved.iter().find(|preset| preset.id == *id)).collect();
    ensure!(!wanted.is_empty(), t!("desktop.ark.sets.nothingToShare"));
    ensure!(wanted.len() <= PRESET_LIMIT, t!("desktop.ark.sets.tooLarge"));
    let named: HashSet<(&str, &str)> =
        wanted.iter().flat_map(|preset| &preset.mods).map(|item| (item.character_name.as_str(), item.mod_name.as_str())).collect();
    let versions: Vec<_> = presets::arknights_versions()?
        .into_iter()
        .filter(|((character, name), _)| named.contains(&(character.as_str(), name.as_str())))
        .collect();
    let cancel = CancelToken::new();
    let total = versions.len() as u64;
    let describe = |job: Option<&JobHandle>| {
        let done = AtomicU64::new(0);
        let work = versions.iter().map(|(name, known)| {
            let (done, cancel) = (&done, &cancel);
            move || {
                let item = if cancel.is_canceled() { None } else { item_of(known) };
                let count = done.fetch_add(1, Ordering::Relaxed) + 1;
                if let Some(job) = job {
                    job.progress(JobProgress::phase("desktop.ark.sets.sharing").of(count, total));
                }
                Some((name.clone(), item?))
            }
        });
        task::parallel(work.collect(), plan::threads()).into_iter().flatten().collect::<HashMap<_, _>>()
    };
    let items = if versions.len() < SHORT {
        describe(None)
    } else {
        jobs::track(JobSpec::new("arknights-presets", "desktop.ark.sets.sharing").cancel(&cancel), |job| {
            let items = describe(Some(job));
            cancel.check()?;
            Ok(items)
        })?
    };
    let document = Document {
        format: FORMAT.into(),
        version: 1,
        app: format!("{} {}", crate::APP_NAME, env!("CARGO_PKG_VERSION")),
        time: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        presets: wanted.into_iter().map(|preset| shared(preset, &items)).collect(),
    };
    Ok(serde_json::to_value(document)?)
}

/// Writes presets into a file. What is more than one may hold goes into further ones beside it.
pub fn write(file: &Path, ids: &[String]) -> Result<()> {
    ensure!(!ids.is_empty(), t!("desktop.ark.sets.nothingToShare"));
    for (at, ids) in ids.chunks(PRESET_LIMIT).enumerate() {
        let name = file.file_stem().unwrap_or_default().to_string_lossy();
        let place = if at == 0 { file.to_path_buf() } else { file.with_file_name(format!("{name} {}.json", at + 1)) };
        json_store::write_pretty(&place, &document(ids)?)?;
    }
    Ok(())
}

/// The same on one line, for a message or the clipboard.
pub fn to_text(document: &Value) -> Result<String> {
    let json = serde_json::to_string(document)?;
    ensure!(json.len() <= JSON_LIMIT, t!("desktop.ark.sets.tooLarge"));
    let mut packed = DeflateEncoder::new(Vec::new(), Compression::best());
    packed.write_all(json.as_bytes())?;
    Ok(format!("{TEXT}{}", URL_SAFE_NO_PAD.encode(packed.finish()?)))
}

/// The JSON in a text: all of it, or packed somewhere among other words.
fn json_in(text: &str) -> Result<String> {
    static PACKED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"AKP1\.([A-Za-z0-9_-]{8,})").expect("a valid pattern"));
    let text = text.trim_start_matches('\u{feff}').trim();
    if text.starts_with('{') {
        ensure!(text.len() <= JSON_LIMIT, t!("desktop.ark.sets.tooLarge"));
        return Ok(text.to_owned());
    }
    let found = PACKED.captures(text).with_context(|| t!("desktop.ark.sets.notShared"))?;
    let broken = || t!("desktop.ark.sets.broken");
    let packed = URL_SAFE_NO_PAD.decode(&found[1]).ok().with_context(broken)?;
    let mut json = Vec::new();
    let read = DeflateDecoder::new(packed.as_slice()).take(JSON_LIMIT as u64 + 1).read_to_end(&mut json);
    ensure!(json.len() <= JSON_LIMIT, t!("desktop.ark.sets.tooLarge"));
    read.ok().with_context(broken)?;
    String::from_utf8(json).ok().with_context(broken)
}

/// Reads the exchange form. What is not as it should be is dropped.
fn read(value: Value) -> Result<Document> {
    let mut document: Document = serde_json::from_value(value).ok().with_context(|| t!("desktop.ark.sets.broken"))?;
    ensure!(!document.presets.is_empty(), t!("desktop.ark.sets.notShared"));
    let fits = document.presets.len() <= PRESET_LIMIT && document.presets.iter().all(|preset| preset.items.len() <= ITEM_LIMIT);
    ensure!(fits, t!("desktop.ark.sets.tooLarge"));
    let hash = |text: &mut String| {
        if text.len() == 40 && text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            text.make_ascii_lowercase();
        } else {
            text.clear();
        }
    };
    for preset in &mut document.presets {
        preset.name = clipped(&preset.name, PRESET_NAME);
        preset.note = clipped(&preset.note, 300);
        for item in &mut preset.items {
            item.parts.retain(|part| identity::part_key(part).is_some());
            item.name = clipped(&item.name, VERSION_NAME);
            item.author = clipped(&item.author, VERSION_NAME);
            if !is_page(&item.link) {
                item.link.clear();
            }
            hash(&mut item.file);
            hash(&mut item.source);
        }
        preset.items.retain(|item| !item.parts.is_empty());
    }
    Ok(document)
}

/// What parts are called, by their keys.
pub fn part_names(keys: &[String]) -> Vec<String> {
    let names = service::names();
    let name = |key: &String| {
        let place = placement::place(key, &names, "");
        place.part.map_or_else(|| place.item.clone(), |part| format!("{} · {part}", place.item))
    };
    keys.iter().map(name).collect()
}

/// The parts of an item in words.
fn about(item: &Item) -> String {
    let keys: Vec<_> = item.parts.iter().filter_map(|part| identity::part_key(part)).collect();
    part_names(&keys).join(&t!("common.listSeparator"))
}

/// What a preset still misses, with the parts of each in words.
pub fn wanted(preset: &Preset) -> Vec<(Item, String)> {
    preset.wanted.iter().map(|item| (item.clone(), about(item))).collect()
}

/// Finds the versions of the library items stand for.
struct Finder {
    versions: HashMap<String, Vec<((String, String), Known)>>,
}

impl Finder {
    fn new() -> Result<Self> {
        let mut versions: HashMap<String, Vec<_>> = HashMap::new();
        for (name, known) in presets::arknights_versions()? {
            versions.entry(known.part.clone()).or_default().push((name, known));
        }
        Ok(Self { versions })
    }

    /// The versions of a part, also those of the older kind that are of all its stages.
    fn of_part(&self, key: &str) -> impl Iterator<Item = &((String, String), Known)> {
        let keys = [Some(key.to_owned()), merged_key(key)];
        keys.into_iter().flatten().filter_map(|key| self.versions.get(&key)).flatten()
    }

    fn resolve(&self, item: Item) -> PlannedItem {
        let mut planned = PlannedItem::default();
        let wanted = normalize(&item.name);
        let is_named = |known: &Known| {
            let about = Described::of(known);
            [about.title, about.package].iter().any(|name| normalize(name) == wanted)
        };
        for part in &item.parts {
            let Some(key) = identity::part_key(part) else { continue };
            // Of several the one in use is meant.
            let mut versions: Vec<_> = self.of_part(&key).collect();
            versions.sort_by_key(|(_, known)| !known.enabled);
            let entry = |((character, name), known): &((String, String), Known)| PresetMod::new(character, name).of_part(&known.part);
            let same = versions.iter().find(|(_, known)| {
                !item.source.is_empty() && identity::source_hash(&known.folder).is_some_and(|hash| hash == item.source)
            });
            if let Some(found) = same {
                planned.here.push(entry(found));
            } else if let Some(found) = versions.iter().find(|(_, known)| !wanted.is_empty() && is_named(known)) {
                planned.similar.push((part.clone(), entry(found)));
            } else {
                planned.missing.push(part.clone());
            }
        }
        let mut seen = HashSet::new();
        planned.here.retain(|entry| seen.insert(entry.mod_name.clone()));
        PlannedItem { about: about(&item), item, ..planned }
    }
}

/// Presets of a file this manager wrote before there was an exchange form.
fn own_file(value: &Value) -> Result<ImportPlan> {
    let foreign = || t!("desktop.ark.sets.notShared");
    ensure!(value["presets"].is_object(), foreign());
    let saved = &value["presets"];
    let by_game = saved["presetsByGame"].as_object();
    let own = match by_game {
        Some(games) => games.get(GAME).with_context(foreign)?,
        None => saved,
    };
    ensure!(by_game.is_some() || value["gameId"].as_str().is_none_or(|game| game == GAME), t!("desktop.ark.sets.otherGame"));
    let known: HashSet<_> = presets::arknights_versions()?.into_iter().map(|(name, _)| name).collect();
    let finder = Finder::new()?;
    let planned = presets::normalize_preset_scope(own, GAME).presets.into_iter().filter(|preset| !preset.is_built_in).map(|preset| {
        let entries = preset.mods.into_iter().filter(|entry| entry.enabled).map(|entry| {
            let name = entry.mod_name.replace(library::SEPARATOR, " · ");
            let item = Item { name, parts: entry.part().map(identity::exchange_parts).unwrap_or_default(), ..Default::default() };
            if known.contains(&(entry.character_name.clone(), entry.mod_name.clone())) {
                PlannedItem { item, about: entry.character_name.clone(), here: vec![entry], ..Default::default() }
            } else {
                let about = entry.character_name.clone();
                PlannedItem { item, about, missing: vec![String::new()], entry: Some(entry), ..Default::default() }
            }
        });
        let wanted = preset.wanted.into_iter().map(|item| finder.resolve(item));
        PlannedPreset {
            items: entries.chain(wanted).collect(),
            name: preset.name,
            note: preset.description,
            only: preset.only,
            originals: preset.originals,
        }
    });
    let plan = ImportPlan { presets: planned.collect() };
    ensure!(!plan.presets.is_empty(), foreign());
    Ok(plan)
}

/// Reads presets from the text of a file or from a message and looks for their versions. Nothing
/// is saved yet.
pub fn import_document(text: &str) -> Result<ImportPlan> {
    let broken = || t!("desktop.ark.sets.broken");
    let value: Value = serde_json::from_str(&json_in(text)?).ok().with_context(broken)?;
    if value["format"] != FORMAT {
        return own_file(&value);
    }
    let document = read(value)?;
    let finder = Finder::new()?;
    let planned = document.presets.into_iter().map(|preset| {
        let (originals, items): (Vec<_>, Vec<_>) = preset.items.into_iter().partition(|item| item.original);
        let originals = originals.iter().flat_map(|item| &item.parts).filter_map(|part| identity::part_key(part));
        PlannedPreset {
            originals: originals.collect(),
            items: items.into_iter().map(|item| finder.resolve(item)).collect(),
            name: preset.name,
            note: preset.note,
            only: preset.only,
        }
    });
    Ok(ImportPlan { presets: planned.collect() })
}

/// The operator all of a preset's parts are of. Nothing for one about several things.
fn operator_of(mods: &[PresetMod], keys: &[String]) -> Option<String> {
    static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"char_[0-9]+_[a-z0-9]+").expect("a valid pattern"));
    let (first, others) = mods.split_first()?;
    let name = &first.character_name;
    if layout::is_category_folder(name) || others.iter().any(|other| other.character_name != *name) {
        return None;
    }
    let names = service::names();
    let is_own = |key: &String| ID.find(key).and_then(|id| names.operators.get(id.as_str())) == Some(name);
    keys.iter().all(is_own).then(|| name.clone())
}

/// Adds the presets of a plan under free names. What was not found stays with them and is looked
/// for again when versions are added. Nothing is switched.
pub fn save(plan: ImportPlan) -> Result<Vec<Preset>> {
    let drafts = plan.presets.into_iter().map(|planned| {
        let (mut mods, mut wanted) = (Vec::new(), Vec::new());
        for PlannedItem { item, here, similar, accepted, mut missing, entry, .. } in planned.items {
            mods.extend(here);
            let (taken, left): (Vec<_>, Vec<_>) = similar.into_iter().partition(|_| accepted);
            mods.extend(taken.into_iter().map(|(_, entry)| entry));
            missing.extend(left.into_iter().map(|(part, _)| part));
            match entry {
                Some(entry) => mods.push(entry),
                None if !missing.is_empty() => wanted.push(Item { parts: missing, ..item }),
                None => {}
            }
        }
        let mut seen = HashSet::new();
        mods.retain(|entry| seen.insert((entry.character_name.clone(), entry.mod_name.clone())));
        let parts = mods.iter().filter_map(PresetMod::part).map(str::to_owned);
        let open = wanted.iter().flat_map(|item: &Item| &item.parts).filter_map(|part| identity::part_key(part));
        let keys: Vec<_> = parts.chain(open).chain(planned.originals.iter().cloned()).collect();
        PresetDraft {
            operator: operator_of(&mods, &keys).filter(|_| planned.only),
            name: planned.name,
            description: planned.note,
            mods: Some(mods),
            only: planned.only,
            originals: planned.originals,
            wanted,
        }
    });
    presets::add_presets(GAME, drafts.collect())
}

/// Looks again for what presets from someone else miss. Returns how many versions were found.
pub fn find_wanted() -> Result<usize> {
    let saved = presets::load_presets(GAME).presets;
    if saved.iter().all(|preset| preset.wanted.is_empty()) {
        return Ok(0);
    }
    let finder = Finder::new()?;
    let mut found: HashMap<String, (Vec<PresetMod>, Vec<Item>)> = HashMap::new();
    for preset in saved {
        let (mut mods, mut wanted) = (Vec::new(), Vec::new());
        for item in preset.wanted {
            let planned = finder.resolve(item);
            mods.extend(planned.here);
            let similar = planned.similar.into_iter().map(|(part, _)| part);
            let parts: Vec<_> = planned.missing.into_iter().chain(similar).collect();
            if !parts.is_empty() {
                wanted.push(Item { parts, ..planned.item });
            }
        }
        if !mods.is_empty() {
            found.insert(preset.id, (mods, wanted));
        }
    }
    let count = found.values().map(|(mods, _)| mods.len()).sum();
    if count > 0 {
        presets::update(GAME, |scope| {
            for preset in &mut scope.presets {
                let Some((mods, wanted)) = found.remove(&preset.id) else { continue };
                preset.wanted = wanted;
                let is_new = |entry: &PresetMod| {
                    !preset.mods.iter().any(|known| known.character_name == entry.character_name && known.mod_name == entry.mod_name)
                };
                let added: Vec<_> = mods.into_iter().filter(is_new).collect();
                preset.mods.extend(added);
            }
            Ok(())
        })?;
    }
    Ok(count)
}

/// Looks for missing versions whenever something was added to the library.
pub fn follow_library() {
    static LISTENING: Mutex<Option<Subscription>> = Mutex::new(None);
    static WAITING: Mutex<Option<task::Timer>> = Mutex::new(None);
    let look = || {
        if let Err(error) = find_wanted() {
            warn!("Arknights presets: {error:#}");
        }
    };
    let changed = move |change: &ModsChanged| {
        if change.game_id == GAME && change.reason == ChangeReason::Other {
            // An import adds many versions one after another.
            let timer = task::Timer::after("arknights-presets", Duration::from_secs(2), look);
            *WAITING.lock().unwrap_or_else(PoisonError::into_inner) = Some(timer);
        }
    };
    LISTENING.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert_with(|| MODS_CHANGED.listen(changed));
}

#[cfg(test)]
mod tests {
    use super::*;

    const ART: &str = "chararts/char_002_amiya.ab|art:char_002_amiya_2";

    fn packed(value: &Value) -> String {
        to_text(value).unwrap()
    }

    #[test]
    fn a_text_is_found_among_other_words_and_read_back() {
        let item = json!({ "parts": [ART, "C:/x.ab|*"], "name": "制冰机合集", "link": "javascript:x", "source": "AB".repeat(20), "file": "no hash", "later": 1 });
        let original = json!({ "parts": ["chararts/char_002_amiya.ab|battle:char_002_amiya"], "original": true });
        let document = json!({ "format": FORMAT, "version": 1, "presets": [{ "name": " 夏日 ", "only": true, "items": [item, original, { "parts": [] }] }] });
        let text = format!("看看这个：{}，一共 2 个", packed(&document));
        let read = read(serde_json::from_str(&json_in(&text).unwrap()).unwrap()).unwrap();
        let [preset] = &read.presets[..] else { panic!("one preset") };
        assert_eq!((preset.name.as_str(), preset.only, preset.items.len()), ("夏日", true, 2));
        let item = Item { parts: vec![ART.into()], name: "制冰机合集".into(), source: "ab".repeat(20), ..Default::default() };
        assert_eq!(preset.items[0], item);
        assert!(preset.items[1].original);
    }

    #[test]
    fn foreign_broken_and_oversized_texts_are_refused() {
        for text in ["", "hello", "AKP1.short", "AKP2.abcdefghijkl"] {
            assert_eq!(json_in(text).unwrap_err().to_string(), t!("desktop.ark.sets.notShared"), "{text}");
        }
        assert_eq!(json_in("AKP1.abcdefghijkl").unwrap_err().to_string(), t!("desktop.ark.sets.broken"));
        // A few kilobytes can unpack to far more than is read.
        let mut bomb = DeflateEncoder::new(Vec::new(), Compression::best());
        bomb.write_all(&vec![b' '; JSON_LIMIT + 1]).unwrap();
        let bomb = format!("{TEXT}{}", URL_SAFE_NO_PAD.encode(bomb.finish().unwrap()));
        assert_eq!(json_in(&bomb).unwrap_err().to_string(), t!("desktop.ark.sets.tooLarge"));
        let many = json!({ "format": FORMAT, "version": 1, "presets": vec![json!({ "name": "x" }); PRESET_LIMIT + 1] });
        assert!(read(many).is_err());
        assert!(read(json!({ "format": FORMAT, "presets": "x" })).is_err());
    }
}
