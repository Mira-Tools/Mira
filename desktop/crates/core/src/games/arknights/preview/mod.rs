//! What a Mod or the game holds, listed and unpacked for showing.
//!
//! Mods that are made of whole models and pictures are read where they lie. For everything else
//! the tools write a list, the files of models as they are, pictures and sounds. Each source's
//! results stay in a folder of `Preview` named after its files' identities, so a changed Mod gets
//! a new one; the newest are kept. Pictures are as the Mod or the game has them: how they look
//! enlarged is a question of its own, see [`enlarged`].

pub mod enlarged;
mod flights;
mod host;
mod items;
mod loose;
mod service;
mod source;
mod stills;
#[cfg(test)]
mod tests;

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use super::{
    appearance::Form,
    resource_groups::{BundlePart, Stage},
    view::spine::{self, ModelFiles, Page, SpineModel},
    voices,
};
pub use super::preview_worker::Priority;
pub use self::{host::{enabled_mods, operator_catalogue}, items::preview_key};
pub(super) use self::items::is_mask;
use self::service::{Opening, PREVIEWS};
use super::plan::ModEntry;
use crate::{characters::images::ImageSource, prelude::*};

/// Where a preview reads from.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum PreviewSource {
    /// A Mod of the library.
    Mod { character_name: String, mod_name: String },
    /// An operator's own resources in the game.
    Game {
        character_name: String,
        /// Shows what the game shows with the enabled Mods instead of the original.
        #[serde(default)]
        effective: bool,
    },
    /// One of the game's bundles by its logical path.
    Bundle {
        bundle: String,
        #[serde(default)]
        effective: bool,
    },
    /// A bundle file the user picked.
    File { path: PathBuf },
}

impl PreviewSource {
    /// Whether the page shows the game as the enabled Mods change it.
    pub fn is_effective(&self) -> bool {
        matches!(self, Self::Game { effective: true, .. } | Self::Bundle { effective: true, .. })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ItemKind {
    #[default]
    Image,
    /// A Spine model.
    Spine,
    /// A story portrait with its faces.
    Portrait,
    Audio,
    Text,
}

impl ItemKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Spine => "spine",
            Self::Portrait => "portrait",
            Self::Audio => "audio",
            Self::Text => "text",
        }
    }
}

/// What a picture or a model shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ItemCategory {
    Dynamic,
    Illustration,
    Chibi,
    StoryPortrait,
    Cg,
    Background,
    Enemy,
    Summon,
    Effect,
    ThemePreview,
    ThemeIcon,
    #[serde(other)]
    Other,
}

impl ItemCategory {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Dynamic => "dynamic",
            Self::Illustration => "illustration",
            Self::Chibi => "chibi",
            Self::StoryPortrait => "storyPortrait",
            Self::Cg => "cg",
            Self::Background => "background",
            Self::Enemy => "enemy",
            Self::Summon => "summon",
            Self::Effect => "effect",
            Self::ThemePreview => "themePreview",
            Self::ThemeIcon => "themeIcon",
            Self::Other => "other",
        }
    }
}

/// What a Spine model is in the game.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Role {
    /// The moving artwork.
    Dynamic,
    /// The entrance of the moving artwork.
    Entrance,
    /// The moving picture in a squad.
    Portrait,
    Front,
    Back,
    /// A battle model that has only one side.
    Battle,
    /// The model in the base.
    Build,
    #[serde(other)]
    Other,
}

impl Role {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Dynamic => "dynamic",
            Self::Entrance => "entrance",
            Self::Portrait => "portrait",
            Self::Front => "front",
            Self::Back => "back",
            Self::Battle => "battle",
            Self::Build => "build",
            Self::Other => "other",
        }
    }

    /// A small figure, whose names of animations follow the game's own.
    pub const fn is_chibi(self) -> bool {
        matches!(self, Self::Front | Self::Back | Self::Battle | Self::Build)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ObjectType {
    Sprite,
    Texture2D,
    AudioClip,
    TextAsset,
    #[serde(other)]
    Other,
}

/// One thing to show.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PreviewItem {
    pub id: String,
    pub kind: ItemKind,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub category: Option<ItemCategory>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<Role>,
    /// The outfit or thing the item is of, as the game's files spell it.
    pub subject: String,
    /// The file below the Mod, or the bundle.
    pub source: String,
    /// The game bundle a Mod's file replaces.
    pub bundle: String,
    /// The type of an object inside a bundle.
    #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
    pub object: Option<ObjectType>,
    /// One of a bundle's own objects.
    pub bundle_object: bool,
    /// The picture or model of an outfit's special art.
    pub special: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub form: Option<Form>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stage: Option<Stage>,
    /// A name to show instead of the file's.
    pub title: String,
    /// Seconds of a sound.
    pub length: f64,
    /// The item this one is the cropped copy of.
    pub companion_of: String,
    /// The bundle whose particles use the texture.
    pub effect_bundle: String,
    /// The name of the outfit, empty for the default look and when unknown.
    pub skin: String,
    /// It belongs to the default look.
    pub base: bool,
    /// A raw texture, shown because the bundle has nothing better.
    pub texture_only: bool,
}

/// A Mod that replaces something of the game.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Replacement {
    pub character_name: String,
    pub mod_name: String,
    /// The part it replaces, where that is known.
    pub key: Option<String>,
}

/// By item, or by bundle where the Mods do not say which item they replace. An empty list for an
/// item means it is untouched although its bundle is not.
pub type Replacements = HashMap<String, Vec<Replacement>>;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Warning {
    /// `bundleUnreadable` and others.
    pub code: String,
    #[serde(flatten)]
    pub details: Map<String, Value>,
}

/// Everything a source holds.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PreviewListing {
    /// Identifies the contents. [`extract`] fails when they changed since.
    pub key: String,
    pub items: Vec<PreviewItem>,
    pub bundles: Vec<String>,
    pub atlas_files: Vec<String>,
    pub warnings: Vec<Warning>,
    /// Ids of the items that make the best cover, best first. Tools before 2.0 do not rank them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub card_items: Option<Vec<String>>,
    /// The part of the game each item belongs to.
    pub part_keys: HashMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replacements: Option<Replacements>,
}

impl PreviewListing {
    pub fn item(&self, id: &str) -> Option<&PreviewItem> {
        self.items.iter().find(|item| item.id == id)
    }

    /// Whether an item belongs to a part, or to the bundle `part` names.
    pub fn in_part(&self, item: &PreviewItem, part: &str) -> bool {
        // Recordings are a version of every language they are heard in.
        let speaker = |key: &str| voices::split(key).map(|(_, file)| file.to_owned());
        self.part_keys.get(&item.id).is_some_and(|key| {
            key == part || key.split("::").next() == Some(part) || speaker(key).is_some_and(|own| Some(own) == speaker(part))
        })
    }

    pub fn unreadable_bundles(&self) -> usize {
        self.warnings.iter().filter(|warning| warning.code == "bundleUnreadable").count()
    }
}

/// The files of one unpacked item. Which fields are set depends on its kind.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ItemFiles {
    /// The folder the names below are in.
    #[serde(skip)]
    pub directory: PathBuf,
    /// A picture or a model of a loose Mod, whose files are shown where they lie.
    #[serde(skip)]
    pub page: Option<Page>,
    #[serde(skip)]
    pub parts: Option<Arc<ModelFiles>>,
    /// Why the item cannot be shown.
    pub error: Option<String>,
    pub image: Option<String>,
    /// The coverage of the picture, where the game keeps it apart.
    pub mask: Option<String>,
    /// What the picture is, for finding its enlarged version.
    pub from: Option<Value>,
    pub width: u32,
    pub height: u32,
    /// The description of a Spine model, see [`ItemFiles::model_files`].
    pub model: Option<String>,
    pub model_version: Option<u32>,
    pub origins: Origins,
    pub variants: Vec<PortraitVariant>,
    pub face_version: Option<u32>,
    pub audio: Option<String>,
    /// `fsb5` or `unknown`: a sound in a form that cannot be played.
    pub unsupported: Option<String>,
    pub length: f64,
    pub text: Option<String>,
    /// The text file holds only the start.
    pub truncated: bool,
    pub binary: bool,
    /// The binary data is a skeleton.
    pub spine: bool,
    pub size: u64,
}

impl ItemFiles {
    pub fn path(&self, name: &str) -> PathBuf {
        self.directory.join(name)
    }
    /// The picture of an item that is one.
    pub fn picture(&self) -> Option<Page> {
        let image = self.image.as_deref();
        self.page.clone().or_else(|| image.map(|image| self.page_of(image, self.mask.as_deref(), self.from.as_ref())))
    }

    /// A picture among the unpacked files.
    fn page_of(&self, image: &str, mask: Option<&str>, from: Option<&Value>) -> Page {
        Page { path: self.path(image), mask: mask.map(|mask| self.path(mask)), from: from.cloned(), ..Page::default() }
    }

    /// A figure of a story portrait, or one of its faces.
    pub fn figure(&self, variant: &PortraitVariant) -> Page {
        self.page_of(&variant.image, variant.mask.as_deref(), variant.from.as_ref())
    }

    pub fn expression(&self, own: &Expression) -> Page {
        self.page_of(&own.image, own.mask.as_deref(), own.from.as_ref())
    }

    /// What stands for the item in a list: its picture, or the figure of a portrait.
    pub fn cover(&self) -> Option<Page> {
        self.picture().or_else(|| self.variants.first().map(|variant| self.figure(variant)))
    }

    /// The item as a small picture: a model in its first pose, or the artwork itself. Nothing for
    /// what cannot be seen.
    pub fn draw(&self, side: u32, enlarge: bool) -> Result<Option<image::RgbaImage>> {
        if self.parts.is_some() || self.model.is_some() {
            return spine::draw_model(SpineModel::open(&*self.model_files()?)?, side, enlarge).map(Some);
        }
        self.cover().map(|page| spine::shrink(&page, side)).transpose()
    }

    /// The files of an item that is a model.
    pub fn model_files(&self) -> Result<Arc<ModelFiles>> {
        if let Some(parts) = &self.parts {
            return Ok(parts.clone());
        }
        let name = self.model.as_deref().context("The item is no model")?;
        ModelFiles::read(&self.path(name)).map(Arc::new)
    }
}

/// Whether pieces of a model come from the game because the Mod has none.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Origins {
    pub skeleton: String,
    pub atlas: String,
    pub pages: Vec<String>,
}

impl Origins {
    pub fn borrowed(&self) -> bool {
        self.skeleton == "game" || self.atlas == "game" || self.pages.iter().any(|page| page == "game")
    }
}

/// A figure of a story portrait and the faces it can have.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PortraitVariant {
    pub image: String,
    pub mask: Option<String>,
    pub from: Option<Value>,
    pub width: u32,
    pub height: u32,
    pub expressions: Vec<Expression>,
    /// Where a face goes, in pixels of the figure.
    pub face: FaceBox,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Expression {
    pub number: u32,
    pub image: String,
    pub mask: Option<String>,
    pub from: Option<Value>,
    /// It replaces the whole figure instead of the face.
    pub whole: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FaceBox {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// What to unpack.
#[derive(Clone, Debug)]
pub struct ExtractRequest {
    pub source: PreviewSource,
    /// Of the listing the ids are from.
    pub key: String,
    /// At most 64.
    pub ids: Vec<String>,
    pub priority: Priority,
    /// Unpacks again although the item was written before, after one of its files went missing.
    pub repair: bool,
}

impl ExtractRequest {
    pub fn new(source: PreviewSource, key: impl Into<String>, ids: Vec<String>) -> Self {
        Self { source, key: key.into(), ids, priority: Priority::User, repair: false }
    }
}

/// An enabled Mod with the parts it replaces.
#[derive(Clone, Debug, PartialEq)]
pub struct EnabledMod {
    pub entry: ModEntry,
    pub character_name: String,
    pub mod_name: String,
    pub parts: Vec<BundlePart>,
}

/// Lists a source for the page the user looks at.
pub fn open(source: &PreviewSource) -> Result<PreviewListing> {
    PREVIEWS.open(source, Opening::default())
}

/// Unpacks items once; later requests read what is already there.
pub fn extract(request: &ExtractRequest) -> Result<HashMap<String, ItemFiles>> {
    PREVIEWS.extract(request)
}

/// Where the files of an item are for the parts of a comparison: the bundle it belongs to.
pub fn bundle_of_item(item: &PreviewItem) -> &str {
    if item.bundle.is_empty() { &item.source } else { &item.bundle }
}

/// The small picture a list shows of a part: the artwork itself, a portrait's figure or a model
/// in its first pose. Drawn once, behind everything the user looks at, and kept. Nothing when
/// the part has no picture or `cancel` was asked for.
pub fn still(source: &PreviewSource, part: &str, cancel: &task::CancelToken) -> Result<Option<ImageSource>> {
    PREVIEWS.still(source, part, cancel)
}

/// Lists a source before the user opens it. Failures are not reported.
pub fn prefetch(source: &PreviewSource) {
    let _ = PREVIEWS.open(source, Opening { priority: Priority::Prefetch, ..Default::default() });
}

/// Starts the tools and has them read what every listing of the game needs.
pub fn warm() {
    PREVIEWS.warm();
}

/// Lists a source with a priority of its own, for covers and comparisons. `comparison` adds the
/// cropped copies of pictures.
pub(super) fn open_for(source: &PreviewSource, priority: Priority, comparison: bool) -> Result<PreviewListing> {
    PREVIEWS.open(source, Opening { priority, comparison })
}

/// What the tools have to be told to read a Mod's folder, and a name for its present contents.
pub(super) fn describe_folder(folder: &Path, library: &Path) -> Result<(Map<String, Value>, String)> {
    let found = source::mod_source(folder, library, None, "")?;
    Ok((found.request, found.key))
}

/// Removes everything unpacked that is not on screen.
pub(super) fn clear() {
    PREVIEWS.prune(&PREVIEWS.root(), 0);
}

/// A small copy of a picture outside the results.
pub(super) fn thumbnail(file: &Path) -> Result<ImageSource> {
    PREVIEWS.thumbnail(file)
}
