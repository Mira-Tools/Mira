//! Converts what an import holds to loose resources the builder takes, against the bundles of the
//! installed game: game bundles, packages of edits, other picture formats, recordings. The
//! original is kept outside the Mods, and the version keeps its identity and metadata.

use std::fs;

use uuid::Uuid;

use super::{
    bundle_selection::is_loadable,
    catalogue_cache,
    causes::{self, Cause},
    files::{self, FileEntry, ReadOptions, WalkOptions, is_disabled},
    identity,
    resource_groups::loose_binding,
    service::{self, Paths},
};
use crate::{mods::store, prelude::*};

pub enum Converted {
    /// It was loose resources already.
    Nothing,
    /// Everything in it is what the game has.
    Identical { fingerprint: String },
    Done {
        /// What was left out of it, in words.
        issue: Option<String>,
    },
}

/// A single file that can be imported by itself: a game bundle under any name, or a package of
/// edits.
pub fn is_importable(file: &Path) -> bool {
    let extension = files::extension(&files::file_name(file));
    files::is_bundle(&extension) || extension == ".emip" || (extension.is_empty() && files::holds_bundle(file))
}

/// Whether the loose files of a package have to go through the tools: recordings that say no
/// bundle, edits, and pictures in another format that are resources by their name. Other pictures
/// beside usable resources only show what the Mod looks like.
pub fn needs_conversion(source: &Path) -> Result<bool> {
    let walked = files::walk(source, WalkOptions::names(), None)?;
    if walked.files.iter().any(|file| files::is_bundle(&file.extension)) {
        // Bundles are converted one by one, after the package was cut.
        return Ok(false);
    }
    let bindings =
        files::read_bindings(source, ReadOptions { listing: Some(&walked.listing), ..ReadOptions::default() })?
            .bindings;
    let has_resources = walked.files.iter().any(|file| matches!(file.extension.as_str(), ".png" | ".skel" | ".atlas"));
    let is_named = |file: &FileEntry| {
        let stem = &file.name[..file.name.len() - file.extension.len()];
        loose_binding(&format!("{stem}.png")).is_some()
    };
    Ok(walked.files.iter().filter(|file| bindings.get(&file.path).is_none()).any(|file| {
        files::is_sound(&file.extension)
            || file.extension == ".emip"
            || (files::is_foreign(&file.extension) && (!has_resources || is_named(file)))
    }))
}

/// Renames that are taken back together when a later step fails.
#[derive(Default)]
struct Moves(Vec<(PathBuf, PathBuf)>);

impl Moves {
    fn rename(&mut self, from: &Path, to: &Path) -> Result<()> {
        if let Some(folder) = to.parent() {
            fs::create_dir_all(folder)?;
        }
        files::rename_directory(from, to)?;
        self.0.push((from.to_path_buf(), to.to_path_buf()));
        Ok(())
    }

    fn undo(&self) -> Result<()> {
        self.0.iter().rev().try_for_each(|(from, to)| files::rename_directory(to, from))
    }
}

/// Converts a version that holds a game bundle, or the loose files of a package.
pub fn convert(source: &Path, places: &Paths, character_ids: &[String]) -> Result<Converted> {
    let input = files::inspect(source)?;
    let raw = !input.bundles.is_empty();
    if raw {
        let alone = input.bundles.len() == 1 && input.manifests.is_empty() && input.identities.is_empty();
        ensure!(is_disabled(&files::file_name(source)) && alone, t!("arknights.errors.splitUnbound"));
    } else if !needs_conversion(source)? {
        return Ok(Converted::Nothing);
    }
    let game = places.game.as_deref().filter(|game| game.exists());
    let game = game.with_context(|| t!("arknights.preview.errors.noGame"))?;
    let changed = || crate::error::anyhow!(t!("desktop.arknights.errors.inputChanged"));
    let snapshot = files::source_snapshot(source, WalkOptions::default())?;
    let fingerprint = snapshot.fingerprint;
    let id = Uuid::new_v4().to_string();
    let stage = Stage(places.root.join(format!("conversion-{id}")));
    let kept = Path::new("OriginalBundles").join(&id);
    let original = places.root.join(&kept);
    files::assert_outside_game(&stage.0, Some(game))?;
    files::assert_outside_game(&original, Some(game))?;
    ensure!(!files::inside(&original, source) && !stage.0.exists(), t!("arknights.errors.invalidPath"));
    let mut request = json!({
        "action": "convert", "source": source, "gamePath": game, "gameVersion": catalogue_cache::key(game),
        "output": stage.0, "characterIds": character_ids,
    });
    if let (Value::Object(all), Value::Object(own)) = (&mut request, serde_json::to_value(&snapshot.managed)?) {
        all.extend(own);
    }
    let answer = service::run_worker(&request, None)?;
    if files::fingerprint(source)? != fingerprint {
        return Err(changed());
    }
    let inputs = answer["inputs"].as_array().map(Vec::as_slice).unwrap_or_default();
    let are = |status: &str| inputs.iter().filter(|input| input["status"] == status).collect::<Vec<_>>();
    let made = are("changed");
    if made.is_empty() {
        if let Some(broken) = are("unreadable").first() {
            causes::log(broken);
            return Err(Cause::of_value(broken).error());
        }
        if !inputs.is_empty() && are("identical").len() == inputs.len() {
            return Ok(Converted::Identical { fingerprint });
        }
        bail!(t!("arknights.errors.autoMatch"));
    }
    let merged = stage.0.join("merged");
    let (output, destination) = (merged.join("resources"), source.join("resources"));
    join_outputs(&stage.0, &made, &merged)?;
    let written = files::assert_loadable(&merged, None)?;
    let bound = written.identities.iter().all(|identity| !identity.bundle.is_empty());
    ensure!(bound, t!("arknights.errors.invalidManifest"));
    ensure!(
        written.resources.iter().all(|file| files::inside(&file.path, &output)),
        t!("arknights.errors.invalidManifest")
    );
    let owner = store::owner(source);
    let mut moves = Moves::default();
    let stored = store::transaction(|| {
        // What was converted is kept; notes and pictures of the package stay where they are.
        let consumed = files::walk(source, WalkOptions::names(), None)?.files.into_iter().filter(|file| {
            let extension = file.extension.as_str();
            files::is_bundle(extension) || (!raw && (is_loadable(extension) || files::is_foreign(extension)))
        });
        for file in consumed {
            moves.rename(&file.path, &original.join(&file.relative))?;
        }
        if !raw {
            for manifest in &input.manifests {
                if manifest.physical {
                    moves.rename(&manifest.path, &original.join(&manifest.relative))?;
                }
            }
            super::filing::remove_empty_folders(source)?;
        }
        ensure!(!destination.exists(), t!("arknights.errors.invalidPath"));
        store::set(&owner, files::BINDING_FIELD, store::StoreValue::Null)?;
        files::store_bindings(&merged, source)?;
        let plans: Vec<_> = made
            .iter()
            .flat_map(|input| input["plans"].as_array().into_iter().flatten())
            .filter(|plan| plan["comparison"] != "identical")
            .collect();
        // One bundle is named by its file, as before there were packages of several.
        let only =
            input.bundles.first().filter(|_| raw).map(|file| kept.join(&file.relative)).unwrap_or_else(|| kept.clone());
        let conversion = json!({
            "schemaVersion": 1, "kind": if raw { "bundle" } else { "loose" }, "plans": plans, "warnings": answer["warnings"],
            "sourceSha256": fingerprint, "original": only.to_string_lossy(),
        });
        store::set_json(&owner, "conversion", &conversion)?;
        moves.rename(&output, &destination)?;
        files::assert_loadable(source, None)
    });
    if let Err(error) = stored {
        moves.undo()?;
        return Err(error);
    }
    if let Some(bundle) = input.bundles.first().filter(|_| raw)
        && let Err(error) = identity::keep_source_hash(&owner, &original.join(&bundle.relative))
    {
        warn!("the hash of an imported bundle was not kept: {error:#}");
    }
    let unmatched = inputs.iter().filter_map(|input| input["unmatched"].as_u64()).sum::<u64>();
    let mut left: Vec<String> = Vec::new();
    if unmatched > 0 {
        left.push(t!("arknights.errors.autoPartial", count = unmatched));
    }
    for broken in are("unreadable") {
        causes::log(broken);
        // The entry names the bundle of the package it is about.
        let cause = Cause::of_value(broken);
        let source = broken["source"].as_str().filter(|source| cause.names.is_empty() && !source.is_empty());
        let names = source.map_or(cause.names.clone(), |source| vec![files::file_name(Path::new(source))]);
        left.push(Cause { names, ..cause }.sentence());
    }
    Ok(Converted::Done { issue: (!left.is_empty()).then(|| left.join("\n")) })
}

/// The tools give each bundle a folder of its own. A version has one set of resources, which
/// filing cuts by part afterwards.
fn join_outputs(stage: &Path, made: &[&Value], merged: &Path) -> Result<()> {
    let (mut resources, mut assets) = (Vec::new(), Map::new());
    let target = merged.join("resources");
    fs::create_dir_all(&target)?;
    for input in made {
        let folder = stage.join(input["folder"].as_str().with_context(|| t!("arknights.errors.workerFailed"))?);
        ensure!(files::inside(&folder, stage), t!("arknights.errors.invalidPath"));
        let manifest = fs::read(folder.join(files::RESOURCE_MANIFEST))?;
        let manifest: Value = serde_json::from_slice(&manifest)?;
        resources.extend(manifest["resources"].as_array().cloned().unwrap_or_default());
        for (bundle, hints) in manifest["bundleAssets"].as_object().into_iter().flatten() {
            assets.insert(bundle.clone(), hints.clone());
        }
        for child in files::read_folder(&folder.join("resources"))? {
            files::rename_directory(&folder.join("resources").join(&child.name), &target.join(&child.name))?;
        }
    }
    let manifest = json!({ "schemaVersion": 1, "resources": resources, "bundleAssets": assets });
    fs::write(merged.join(files::RESOURCE_MANIFEST), manifest.to_string())?;
    Ok(())
}

/// A folder that is gone at the end, whatever happened.
pub(super) struct Stage(pub PathBuf);

impl Drop for Stage {
    fn drop(&mut self) {
        if self.0.exists() {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}
