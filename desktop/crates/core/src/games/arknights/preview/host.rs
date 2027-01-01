//! What previews take from the rest of the manager.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
};

use super::{service::{Folders, Host, Manager}, *};
use crate::{
    characters::skins::{self, AppearanceSection},
    games::arknights::{
        appearance, catalogue_cache,
        bundle_selection::{self, Loadable},
        effective_preview::{self, Merge},
        files,
        names::Names,
        preview_worker,
        quality::{self, Quality},
        service as library,
    },
};

impl Host for Manager {
    fn paths(&self) -> Folders {
        let library::Paths { root, library, game, .. } = library::paths();
        Folders { root, library, game }
    }
    fn is_supported(&self) -> bool {
        library::supports_capability("preview-raw-models-v1")
    }
    fn mod_folder(&self, character_name: &str, mod_name: &str) -> Result<PathBuf> {
        library::resolve_mod(character_name, mod_name)
    }
    fn character_ids(&self, character_name: &str) -> Vec<String> {
        library::character_ids(character_name)
    }
    fn outfits(&self, character_name: &str) -> Vec<AppearanceSection> {
        skins::official_sections(character_name, library::GAME)
    }
    fn game_version(&self, game: &Path) -> String {
        catalogue_cache::key(game)
    }
    fn ask(&self, request: Value, priority: Priority) -> Result<Value> {
        preview_worker::request(request, priority)
    }
    fn is_warm(&self) -> bool {
        preview_worker::is_running()
    }
    fn enabled_mods(&self, bundles: &HashSet<String>) -> Result<Vec<EnabledMod>> {
        enabled_mods(bundles)
    }
    fn merge(&self, merge: Merge<'_>) -> Result<PathBuf> {
        effective_preview::merge(merge)
    }
    fn quality(&self) -> Quality {
        quality::read()
    }
    fn original_hd(&self) -> bool {
        library::original_hd()
    }
    fn names(&self) -> Arc<Names> {
        library::names()
    }
}

/// The enabled Mods that replace something in these bundles, by the bindings builds use.
pub fn enabled_mods(bundles: &HashSet<String>) -> Result<Vec<EnabledMod>> {
    let known = library::known_supplies();
    let entries = library::enabled_entries()?;
    let held: HashSet<String> = bundles.iter().flat_map(|bundle| voices::in_any_language(bundle)).collect();
    let found = entries.into_iter().filter(|entry| appearance::may_hold(&entry.path, &held)).filter_map(|entry| {
        let mut parts = match known.get(&entry.path) {
            Some(supply) => {
                let extensions: Vec<_> = supply.resources.iter().map(|own| files::extension(&own.file)).collect();
                let resources: Vec<_> = supply
                    .resources
                    .iter()
                    .zip(&extensions)
                    .map(|(own, extension)| Loadable {
                        bundle: &own.bundle,
                        target: &own.target,
                        extension,
                        appearance_aliases: &own.appearance_aliases,
                    })
                    .collect();
                bundle_selection::describe_bundles(&resources, true)
            }
            // A Mod that cannot be read says nothing about what is on screen.
            None => bundle_selection::available(&entry.path, Some(bundles)).ok()?.bundles,
        };
        parts.retain(|part| bundles.contains(&part.bundle));
        let (character_name, mod_name) = entry.name.split_once('/')?;
        let (character_name, mod_name) = (character_name.to_owned(), mod_name.to_owned());
        (!parts.is_empty()).then_some(EnabledMod { entry, character_name, mod_name, parts })
    });
    Ok(found.collect())
}

/// The parts the game has of each operator, by id. Read once per version of the game.
pub fn operator_catalogue() -> Arc<HashMap<String, Vec<String>>> {
    type Catalogue = HashMap<String, Vec<String>>;
    static KNOWN: Mutex<Option<(String, Arc<Catalogue>)>> = Mutex::new(None);
    let Some(game) = library::paths().game.filter(|game| game.is_file()) else { return Arc::default() };
    let version = catalogue_cache::key(&game);
    // Held while the tools read, so that callers at the same time share the answer.
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, catalogue)) = known.as_ref().filter(|known| known.0 == version) {
        return catalogue.clone();
    }
    let file = catalogue_cache::file(&game, "operator-parts-v1.json").ok();
    if let Some(saved) = file.as_deref().and_then(|file| catalogue_cache::load::<Catalogue>(file, &version)) {
        let catalogue = Arc::new(saved);
        *known = Some((version, catalogue.clone()));
        return catalogue;
    }
    let request = json!({ "action": "operator-parts", "gamePath": game, "gameVersion": version });
    let answer = if library::supports_capability("preview-operator-parts-v1") {
        preview_worker::request(request, Priority::Prefetch)
    } else {
        library::run_worker(&request, None)
    };
    let operators = answer.and_then(|answer| {
        let data = &answer["operators"];
        let catalogue = Catalogue::deserialize(data)?;
        ensure!(catalogue_cache::key(&game) == version, "the game changed while its operators were read");
        if !catalogue.is_empty()
            && let Some(file) = file
            && let Err(error) = catalogue_cache::save(&file, &version, data)
        {
            warn!("the operator catalogue was not kept: {error:#}");
        }
        Ok(catalogue)
    });
    let catalogue = match operators {
        Ok(data) if !data.is_empty() => Arc::new(data),
        Ok(_) => return Arc::default(),
        Err(error) => {
            warn!("the parts of the operators were not read: {error:#}");
            return Arc::default();
        }
    };
    *known = Some((version, catalogue.clone()));
    catalogue
}
