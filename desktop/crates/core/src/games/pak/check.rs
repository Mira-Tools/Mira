//! Holds the Mods against the installed game. An update can take the assets away that a Mod replaces, and then the Mod
//! does nothing without a word.
//!
//! The tables of the game (`.utoc`) are encrypted but for the ids in them, which are all this needs. They are read again
//! only when the game changes. What was found for each Mod is remembered, so that a loss can be told from a Mod that
//! brings mostly assets of its own.

use std::{
    collections::{BTreeMap, HashSet},
    fs,
    sync::{Arc, Mutex, PoisonError},
    time::SystemTime,
};

use walkdir::WalkDir;

use super::{DeployedMod, PakClient, contents, details, files, foreign::MOD_FOLDERS};
use crate::{json_store, prelude::*, support::hash};

const ASSETS: &str = "game-assets.bin";
const RESULTS: &str = "mod-check.json";
const MAGIC: &[u8] = b"MIRAPAK1";

/// Where the engine puts a package in the order of loading, going by the name without its extension: `x_P` above `x`,
/// and `x_3_P` above both. Of two packages with the same asset the higher one shows.
fn rank(stem: &str) -> u32 {
    let Some(rest) = patch_stem(stem) else { return 0 };
    let number = rest.rsplit_once('_').and_then(|(_, number)| number.parse::<u32>().ok());
    number.unwrap_or(0).min(i32::MAX as u32) + 1
}

/// The name without the `_P` of a package that goes over others.
fn patch_stem(stem: &str) -> Option<&str> {
    let at = stem.len().checked_sub(2).filter(|at| *at > 0 && stem.is_char_boundary(*at))?;
    stem[at..].eq_ignore_ascii_case("_P").then(|| &stem[..at])
}

/// The same name `lift` places higher.
pub(super) fn raised(stem: &str, lift: u32) -> String {
    match patch_stem(stem) {
        Some(rest) if lift > 0 => {
            let (start, number) = match rest.rsplit_once('_') {
                Some((start, number)) if !start.is_empty() && number.parse::<u32>().is_ok() => (start, rank(stem) - 1),
                _ => (rest, 0),
            };
            format!("{start}_{}_P", number.saturating_add(lift))
        }
        _ => stem.to_owned(),
    }
}

/// The assets of the installed game.
pub(super) struct GameAssets {
    /// Changes with every update.
    signature: String,
    /// In order, each with the rank of the highest package that holds it.
    assets: Vec<(u64, u32)>,
    highest: u32,
}

impl GameAssets {
    fn new(signature: String, mut assets: Vec<(u64, u32)>) -> Self {
        assets.sort_unstable_by(|left, right| left.0.cmp(&right.0).then(right.1.cmp(&left.1)));
        assets.dedup_by_key(|(id, _)| *id);
        let highest = assets.iter().map(|(_, rank)| *rank).max().unwrap_or(0);
        Self { signature, assets, highest }
    }

    fn rank_of(&self, id: u64) -> Option<u32> {
        let place = self.assets.binary_search_by_key(&id, |(id, _)| *id).ok()?;
        Some(self.assets[place].1)
    }

    fn save(&self, file: &Path) -> Result<()> {
        let mut bytes = Vec::with_capacity(80 + self.assets.len() * 12);
        bytes.extend(MAGIC);
        bytes.extend(self.signature.as_bytes());
        for (id, rank) in &self.assets {
            bytes.extend(id.to_le_bytes());
            bytes.extend(rank.to_le_bytes());
        }
        if let Some(folder) = file.parent() {
            fs::create_dir_all(folder)?;
        }
        let part = file.with_extension("tmp");
        fs::write(&part, bytes)?;
        Ok(fs::rename(part, file)?)
    }

    fn load(file: &Path, signature: &str) -> Option<Self> {
        let bytes = fs::read(file).ok()?;
        let records = bytes.strip_prefix(MAGIC)?.strip_prefix(signature.as_bytes())?;
        let read = |record: &[u8]| {
            let (id, rank) = record.split_first_chunk()?;
            Some((u64::from_le_bytes(*id), u32::from_le_bytes(rank.try_into().ok()?)))
        };
        Some(Self::new(signature.to_owned(), records.chunks(12).map(read).collect::<Option<_>>()?))
    }
}

/// The game's folder with `Content` and `Saved`.
fn project(client: &PakClient) -> Option<&Path> {
    client.paks.parent()?.parent()
}

/// What the game itself calls its version once it has updated itself.
fn version(client: &PakClient) -> String {
    let text = project(client).and_then(|folder| fs::read_to_string(folder.join(r"Saved\Version\Version.txt")).ok());
    text.map(|text| text.trim().to_owned()).filter(|text| !text.is_empty()).unwrap_or_else(|| client.version.clone())
}

/// The tables of the game and of the updates it downloads itself, without those of Mods.
fn tables(client: &PakClient) -> (Vec<PathBuf>, String) {
    let saved = project(client).map(|folder| folder.join("Saved")).unwrap_or_default();
    let folders = [client.paks.clone(), saved.join("Paks"), saved.join("PersistentDownloadDir")];
    let is_of_mods = |name: &str| MOD_FOLDERS.iter().any(|folder| name.eq_ignore_ascii_case(folder));
    let (mut found, mut signature) = (Vec::new(), String::new());
    for folder in folders {
        let walk = WalkDir::new(folder).into_iter();
        for entry in walk.filter_entry(|entry| !is_of_mods(&entry.file_name().to_string_lossy())).flatten() {
            let is_table = entry.path().extension().is_some_and(|extension| extension.eq_ignore_ascii_case("utoc"));
            let Some(data) = is_table.then(|| entry.metadata().ok()).flatten().filter(fs::Metadata::is_file) else { continue };
            let time = data.modified().ok().and_then(|time| time.duration_since(SystemTime::UNIX_EPOCH).ok());
            let time = time.map_or(0, |time| time.as_millis());
            signature.push_str(&format!("{}|{}|{time}\n", entry.path().display(), data.len()));
            found.push(entry.into_path());
        }
    }
    signature.push_str(&version(client));
    (found, hash::sha256(signature))
}

fn read_tables(files: Vec<PathBuf>, signature: String) -> Result<GameAssets> {
    let readers = files.into_iter().map(|file| {
        move || {
            let rank = file.file_stem().map_or(0, |stem| rank(&stem.to_string_lossy()));
            let ids = contents::table_ids(&file).with_context(|| file.display().to_string())?;
            Ok(ids.into_iter().map(|id| (id, rank)).collect::<Vec<_>>())
        }
    });
    // A table that cannot be read is one the game is just writing.
    let read: Vec<Vec<_>> = task::parallel(readers.collect(), 8).into_iter().collect::<Result<_>>()?;
    Ok(GameAssets::new(signature, read.concat()))
}

static LOADED: Mutex<Option<Arc<GameAssets>>> = Mutex::new(None);

fn loaded() -> Option<Arc<GameAssets>> {
    LOADED.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// The assets of the game as it is now. `state` is the folder they are remembered in.
pub(super) fn game_assets(client: &PakClient, state: &Path) -> Result<Arc<GameAssets>> {
    // Whoever asks meanwhile gets the answer of the first.
    static TURN: Mutex<()> = Mutex::new(());
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    let (tables, signature) = tables(client);
    if let Some(known) = loaded().filter(|known| known.signature == signature) {
        return Ok(known);
    }
    let file = state.join(ASSETS);
    let assets = match GameAssets::load(&file, &signature) {
        Some(assets) => assets,
        None => {
            let started = std::time::Instant::now();
            let assets = read_tables(tables, signature)?;
            info!("[Pak] {} assets of the game read in {} ms", assets.assets.len(), started.elapsed().as_millis());
            if let Err(error) = assets.save(&file) {
                warn!("[Pak] The assets of the game are read again next time: {error:#}");
            }
            assets
        }
    };
    let assets = Arc::new(assets);
    *LOADED.lock().unwrap_or_else(PoisonError::into_inner) = Some(assets.clone());
    Ok(assets)
}

/// How many of the assets in a Mod are in the game.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GameMatch {
    pub found: usize,
    pub total: usize,
    /// It was this many before the game was updated.
    pub before: Option<usize>,
}

impl GameMatch {
    /// The Mod was probably made for another version of the game.
    pub fn is_doubtful(&self) -> bool {
        self.found == 0 || self.before.is_some()
    }
}

/// What was found for a Mod at the last look, by the assets it has, so that it can be renamed and moved.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Seen {
    game: String,
    found: usize,
    before: Option<usize>,
}

type Results = BTreeMap<String, Seen>;

/// The assets of a Mod that the game could have, in order. Nothing when none of its packages can be read.
fn asset_ids(folder: &Path) -> Vec<u64> {
    let packages = contents::of_mod(folder);
    let assets = packages.iter().flat_map(|(_, contents)| &contents.assets).filter(|asset| asset.is_package());
    let mut ids: Vec<_> = assets.map(|asset| asset.id).collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

fn key(ids: &[u64]) -> String {
    hash::sha256(ids.iter().flat_map(|id| id.to_le_bytes()).collect::<Vec<_>>())
}

fn compare(ids: &[u64], game: &GameAssets, results: &mut Results) -> Option<GameMatch> {
    if ids.is_empty() {
        return None;
    }
    let found = ids.iter().filter(|id| game.rank_of(**id).is_some()).count();
    let seen = results.entry(key(ids)).or_insert_with(|| Seen { game: game.signature.clone(), found, before: None });
    if seen.game != game.signature {
        // The most it ever was counts, over several updates.
        let before = seen.before.unwrap_or(0).max(seen.found);
        *seen = Seen { game: game.signature.clone(), found, before: (before > found).then_some(before) };
    }
    Some(GameMatch { found, total: ids.len(), before: seen.before })
}

/// How a Mod fits the game, when the game was looked at already.
pub(super) fn of_mod(folder: &Path, state: &Path) -> Option<GameMatch> {
    let mut results = json_store::read(&state.join(RESULTS)).unwrap_or_default();
    compare(&asset_ids(folder), &*loaded()?, &mut results)
}

/// How many places a Mod has to rise so that the game's own updates do not cover it. The packages of a Mod rise
/// together and keep their order.
pub(super) fn lift(folder: &Path, game: &GameAssets) -> u32 {
    let is_covered = contents::of_mod(folder).iter().any(|(package, contents)| {
        // A name without `_P` was not meant to go over anything.
        let rank = rank(&package.name);
        rank > 0 && contents.assets.iter().any(|asset| game.rank_of(asset.id).is_some_and(|of_game| of_game > rank))
    });
    // The launcher may still fetch a few updates between this and the game.
    const SPARE: u32 = 10;
    if is_covered { game.highest + SPARE } else { 0 }
}

/// The answer for the page: what to tell the user once.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PakCheck {
    /// The same for the same findings with the same game.
    pub signature: String,
    pub notice: Option<String>,
}

fn names(mods: &[&DeployedMod]) -> String {
    const SHOWN: usize = 3;
    let shown = mods.iter().take(SHOWN).map(|item| item.name.as_str()).collect::<Vec<_>>().join("、");
    if mods.len() > SHOWN { t!("desktop.pakContents.check.more", names = shown, count = mods.len()) } else { shown }
}

/// Looks through the library. `mods` are all Mods and whether each is enabled.
pub(super) fn run(client: &PakClient, state: &Path, mods: &[(DeployedMod, bool)]) -> Result<PakCheck> {
    if !client.found || mods.is_empty() {
        return Ok(PakCheck::default());
    }
    let game = game_assets(client, state)?;
    if game.assets.is_empty() {
        // The game is not all there, perhaps about to be installed again.
        return Ok(PakCheck::default());
    }
    let file = state.join(RESULTS);
    let known: Results = json_store::read(&file).unwrap_or_default();
    let mut results = known.clone();
    let readers: Vec<_> = mods.iter().map(|(item, _)| || asset_ids(&item.path)).collect();
    let mut kept = HashSet::new();
    let mut doubtful = Vec::new();
    for ((item, enabled), ids) in mods.iter().zip(task::parallel(readers, 8)) {
        kept.insert(key(&ids));
        if compare(&ids, &game, &mut results).is_some_and(|found| found.is_doubtful()) && *enabled {
            doubtful.push(item);
        }
    }
    results.retain(|key, _| kept.contains(key));
    if results != known {
        json_store::write(&file, &results)?;
    }
    let enabled: Vec<_> = mods.iter().filter(|(_, enabled)| *enabled).map(|(item, _)| item).collect();
    let incomplete = enabled.iter().copied().filter(|item| files::packages(&item.path).iter().any(|package| !package.complete));
    let needy = enabled.iter().copied().filter(|item| details::wanted_spf(&item.path).is_some());
    let findings = [("outdated", doubtful), ("incomplete", incomplete.collect()), ("needsSpf", needy.collect())];
    let lines = findings.into_iter().filter(|(_, mods)| !mods.is_empty()).map(|(key, mods)| {
        t!(format!("desktop.pakContents.check.{key}"), names = names(&mods), version = version(client))
    });
    let lines: Vec<String> = lines.collect();
    if lines.is_empty() {
        return Ok(PakCheck { signature: game.signature.clone(), notice: None });
    }
    let notice = lines.join("\n") + "\n" + &t!("desktop.pakContents.check.where");
    Ok(PakCheck { signature: hash::sha256(format!("{}{notice}", game.signature)), notice: Some(notice) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::{
        pak::contents::{package_id, samples},
        test_files::write,
    };

    #[test]
    fn packages_are_ranked_and_raised_by_the_number_before_the_p() {
        let names = ["pakchunk1-Base-WindowsClient", "Coat_P", "Coat_0_P", "Coat_1_P", "Coat_01_p", "Coat_99_P", "P"];
        assert_eq!(names.map(rank), [0, 1, 1, 2, 2, 100, 0]);
        let raised = |name: &str| raised(name, 34);
        assert_eq!([raised("Coat_P"), raised("Coat_2_P"), raised("5_P")], ["Coat_34_P", "Coat_36_P", "5_34_P"]);
        assert_eq!([raised("Coat"), super::raised("Coat_P", 0)], ["Coat", "Coat_P"]);
        assert!(rank("Coat_34_P") > 34);
    }

    #[test]
    fn an_update_that_takes_assets_away_is_told_once_and_forgotten_when_they_return() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let paks = root.join(r"game\SilverPalace\Content\Paks");
        let client = PakClient { found: true, paks: paks.clone(), version: "1.0.0.0".into(), ..Default::default() };
        let state = root.join("state");
        let id = |name: &str| package_id(&format!("/Game/{name}"));
        let update = |ids: &[u64], number: u32| {
            write(root, "game/SilverPalace/Saved/Version/Version.txt", format!("1.0.0.{number}"));
            write(root, "game/SilverPalace/Saved/PersistentDownloadDir/Paks/a/pakchunk1-A-WindowsClient_6_P.utoc", samples::ids(ids));
        };
        write(&paks, "pakchunk0-WindowsClient.utoc", samples::ids(&[id("base")]));
        // What Mods put there is not the game's.
        write(&paks, "AuroraMods/AU GRP - QAQR/x/Mod_P.utoc", samples::ids(&[id("mine")]));
        for (name, assets) in [("Coat", ["/Game/base", "/Game/coat"]), ("Hat", ["/Game/mine", "/Game/hat"])] {
            write(root, &format!("lib/{name}/{name}_P.pak"), "");
            write(root, &format!("lib/{name}/{name}_P.ucas"), "");
            write(root, &format!("lib/{name}/{name}_P.utoc"), samples::table(&assets));
        }
        let mods = ["Coat", "Hat"].map(|name| {
            let path = root.join("lib").join(name);
            (DeployedMod { character: "甲".into(), name: name.into(), path, ..Default::default() }, name == "Coat")
        });
        let look = || run(&client, &state, &mods).unwrap();
        let of = |name: &str| of_mod(&root.join("lib").join(name), &state).unwrap();

        update(&[id("coat")], 1);
        assert_eq!(look().notice, None, "the other Mod is off");
        assert_eq!(of("Coat"), GameMatch { found: 2, total: 2, before: None });
        assert!(of("Hat").is_doubtful());
        // The update of the game goes over a package without a number, one in the base does not.
        let game = game_assets(&client, &state).unwrap();
        assert_eq!((lift(&mods[0].0.path, &game), lift(&mods[1].0.path, &game)), (17, 0));

        update(&[id("other")], 2);
        let notice = look().notice.unwrap();
        assert!(notice.contains("Coat") && notice.contains("1.0.0.2") && !notice.contains("Hat"), "{notice}");
        assert_eq!(of("Coat"), GameMatch { found: 1, total: 2, before: Some(2) });
        assert_eq!(look(), look());

        update(&[id("coat"), id("new")], 3);
        assert_eq!(look().notice, None);
        assert_eq!(of("Coat").before, None);
        // Another start reads what was saved.
        let (_, signature) = tables(&client);
        assert_eq!(GameAssets::load(&state.join(ASSETS), &signature).unwrap().assets.len(), 3);
    }
}
