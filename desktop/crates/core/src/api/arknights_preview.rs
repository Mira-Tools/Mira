//! Previews, covers, comparisons and the subjects of the Arknights library.
//!
//! What the pages compute from these answers is in [`crate::games::arknights::view`].

use std::{collections::HashMap, sync::Arc};

use crate::{
    characters::images::ImageSource,
    dialogs::{self, FileFilter, PickOptions},
    games::arknights::{
        GAME, comparison_window, game_bundles, layout::ModName, preview,
        service::{self, ReloadResult},
        story_index, subjects, thumbnails, voices,
    },
    mods::store,
    prelude::*,
};

pub use crate::games::arknights::{
    appearance::{
        AppearanceScope, ContentType, Form, LibraryMod, PackageMode, ResourceScope, ScanStats, Subject, SubjectCategory,
    },
    comparison_window::{
        ComparedContent, ComparedItem, ComparedSound, ComparedVersion, Comparison, ComparisonInfo, ComparisonRequest, FileDifference,
        PartDifference, Plate, PreviewGroup, ReviewHost, Similarity, set_review_host,
    },
    preview::{
        enlarged::{Enlarged, Wanted},
        Expression, ExtractRequest, FaceBox, ItemCategory, ItemFiles, ItemKind, ObjectType, PortraitVariant, PreviewItem, PreviewListing,
        PreviewSource, Priority, Replacement, Replacements, Role,
    },
    resource_groups::{BundlePart, PartKind, Stage},
    story_index::{GameNames, Story, StoryCatalogue, StoryKind, StoryRef},
    subjects::{Library, LibraryRead},
    voices::Languages,
};

pub fn arknights_preview_open(source: &PreviewSource) -> Result<PreviewListing> {
    operation_log::run("arknights:preview-open", (), || preview::open(source))
}

pub fn arknights_preview_extract(request: &ExtractRequest) -> Result<HashMap<String, ItemFiles>> {
    operation_log::run("arknights:preview-extract", (), || preview::extract(request))
}

/// The enlarged versions of pictures a preview shows, see [`preview::enlarged`].
pub fn arknights_preview_enlarged(wanted: &[Wanted], mode: super::arknights::HdMode) -> Result<Vec<Enlarged>> {
    operation_log::run("arknights:preview-enlarged", (), || preview::enlarged::find(wanted, mode))
}

/// See [`preview::still`]. Cancel it when the row leaves the screen.
pub fn arknights_preview_still(source: &PreviewSource, part: &str, cancel: &task::CancelToken) -> Result<Option<ImageSource>> {
    operation_log::run("arknights:preview-still", (), || preview::still(source, part, cancel))
}

/// Starts the tools for a page of an operator, or lists a Mod the pointer rests on.
pub fn arknights_preview_warm(source: Option<&PreviewSource>) {
    match source {
        Some(source) => preview::prefetch(source),
        None => preview::warm(),
    }
}

/// The languages of the game on this computer, and what the user chose for versions that hold
/// recordings.
#[derive(Clone, Debug, Default)]
pub struct Voices {
    pub languages: Arc<Languages>,
    /// By version, only where something was chosen.
    pub chosen: HashMap<ModName, Vec<String>>,
}

pub fn arknights_voices(versions: &[ModName]) -> Voices {
    let chosen = versions.iter().filter_map(|own| {
        let folder = service::resolve_mod(&own.character_name, &own.mod_name).ok()?;
        Some((own.clone(), voices::chosen(&folder)?))
    });
    Voices { chosen: chosen.collect(), languages: voices::installed() }
}

/// Chooses the languages the recordings of a version are heard in, or goes back to the usual
/// rule.
pub fn arknights_choose_voices(version: &ModName, folders: Option<&[String]>) -> Result<ReloadResult> {
    let input = json!({ "version": version, "folders": folders });
    operation_log::run("arknights:choose-voices", input, || service::choose_voices(version, folders))
}

/// How loud sounds of previews are, from 0 to 1. Kept when one is given.
pub fn arknights_preview_volume(volume: Option<f32>) -> f32 {
    const FIELD: &str = "arknightsPreviewVolume";
    if let Some(volume) = volume {
        if let Err(error) = store::set(GAME, FIELD, f64::from(volume.clamp(0., 1.))) {
            warn!("the volume of previews was not kept: {error:#}");
        }
        return volume.clamp(0., 1.);
    }
    let kept = store::get(GAME, FIELD).ok().flatten().and_then(|value| value.as_number());
    kept.map_or(0.8, |volume| (volume as f32).clamp(0., 1.))
}

/// Draws the covers of a character next.
pub fn arknights_preview_prioritize(character_name: &str) {
    thumbnails::prioritize(character_name);
}

/// Asks for a bundle file to look into with [`PreviewSource::File`].
pub fn arknights_preview_pick_file() -> Option<PathBuf> {
    let extensions = ["ab", "bundle", "unity3d"].map(str::to_owned).to_vec();
    dialogs::pick_file(&PickOptions {
        filters: vec![FileFilter { name: "AssetBundle".into(), extensions }],
        ..Default::default()
    })
}

/// Prepares a comparison for a window the page opens.
pub fn arknights_open_comparison(request: ComparisonRequest) -> Result<Comparison> {
    operation_log::run("arknights:open-comparison", (), || Comparison::open(request))
}

pub fn arknights_group_previews(key: &str, versions: &[ComparedVersion]) -> Result<Vec<PreviewGroup>> {
    operation_log::run("arknights:group-previews", json!({ "key": key }), || {
        comparison_window::group_previews(key, versions)
    })
}

/// The library by subjects, `refreshCharacters({ arknightsSubjects: true, ... })`.
pub fn arknights_library(what: LibraryRead<'_>) -> Result<Library> {
    subjects::read(what)
}

/// The cover of a Mod for a category page, `refreshCharacters({ cover, coverKey, storyId })`.
pub fn arknights_subject_cover(
    character_name: &str,
    mod_name: &str,
    key: &str,
    story_id: Option<&str>,
) -> Result<Option<ImageSource>> {
    subjects::cover(character_name, mod_name, key, story_id)
}

/// The game's stories and names. Waits for the tools the first time after an update.
pub fn arknights_stories() -> Arc<StoryCatalogue> {
    story_index::read()
}

/// The bundles the game lists below a folder, all of them for an empty prefix.
pub fn arknights_game_bundles(prefix: &str) -> Vec<String> {
    service::paths().game.map_or_else(Vec::new, |game| game_bundles::game_bundles(&game, prefix))
}
