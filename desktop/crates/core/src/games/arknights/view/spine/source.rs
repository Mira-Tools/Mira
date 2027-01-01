//! Which files a model is made of, wherever they lie.

use super::{file::Blend, pages::Page, player::Bounds};
use crate::{games::arknights::preview::Role, prelude::*};

/// A skeleton, its atlases and their pictures.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelFiles {
    pub skeleton: PathBuf,
    pub atlases: Vec<AtlasFiles>,
    pub role: Option<Role>,
    pub settings: ModelSettings,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AtlasFiles {
    pub file: PathBuf,
    pub pages: Vec<Page>,
}

/// What the game's own objects around a skeleton say about showing it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ModelSettings {
    /// What the game's camera shows of a moving illustration: left, bottom, right, top.
    pub view: Option<[f64; 4]>,
    /// Seconds one animation takes to go over into the next one.
    pub mix: f64,
    /// The same for certain animations: from, to and seconds.
    pub mixes: Vec<(String, String, f64)>,
    /// The second colour of slots is drawn.
    pub tint: bool,
    /// Which blend modes have a material. Slots with another one are drawn like normal ones.
    pub blend: Vec<Blend>,
    /// Vertex colours are premultiplied, which lets slots add without a material.
    pub pma: Option<bool>,
    /// The skin the game puts on when it is not the default one.
    pub skin: Option<String>,
    /// How fast the game plays it.
    pub speed: Option<f64>,
}

impl ModelSettings {
    pub(super) fn view(&self) -> Option<Bounds> {
        let [left, bottom, right, top] = self.view?;
        Some(Bounds { x: left, y: bottom, width: right - left, height: top - bottom })
    }

    pub(super) fn blend(&self, own: Blend) -> Blend {
        let works = self.blend.contains(&own) || (own == Blend::Additive && self.pma != Some(false));
        if works { own } else { Blend::Normal }
    }

    pub fn speed(&self) -> f64 {
        self.speed.filter(|speed| (0.05..=20.).contains(speed)).unwrap_or(1.)
    }

    pub fn mix(&self, from: &str, to: &str) -> f64 {
        let own = self.mixes.iter().find(|(own, next, _)| own == from && next == to);
        own.map_or(self.mix, |(.., seconds)| *seconds).clamp(0., 10.)
    }
}

impl ModelFiles {
    /// The `model.json` the tools write beside the files of a model they unpacked.
    pub fn read(file: &Path) -> Result<Self> {
        #[derive(Deserialize)]
        struct Description {
            skeleton: String,
            atlases: Vec<AtlasDescription>,
            role: Option<Role>,
            #[serde(default)]
            view: Option<[f64; 4]>,
            #[serde(default)]
            settings: ModelSettings,
        }
        #[derive(Deserialize)]
        struct AtlasDescription {
            file: String,
            pages: Vec<PageDescription>,
        }
        #[derive(Deserialize)]
        struct PageDescription {
            image: String,
            #[serde(default)]
            mask: Option<String>,
            #[serde(default)]
            from: Option<Value>,
        }
        let text = std::fs::read(file).with_context(|| file.display().to_string())?;
        let own: Description = serde_json::from_slice(&text).with_context(|| file.display().to_string())?;
        let folder = file.parent().unwrap_or(Path::new(""));
        let page = |page: PageDescription| Page {
            path: folder.join(page.image),
            mask: page.mask.map(|mask| folder.join(mask)),
            is_page: true,
            from: page.from,
            ..Page::default()
        };
        let atlas = |atlas: AtlasDescription| AtlasFiles {
            file: folder.join(atlas.file),
            pages: atlas.pages.into_iter().map(page).collect(),
        };
        Ok(Self {
            skeleton: folder.join(own.skeleton),
            atlases: own.atlases.into_iter().map(atlas).collect(),
            role: own.role,
            settings: ModelSettings { view: own.view.or(own.settings.view), ..own.settings },
        })
    }

    /// Every file, to tell whether something changed.
    pub fn paths(&self) -> impl Iterator<Item = &Path> {
        let pages = self.atlases.iter().flat_map(|atlas| &atlas.pages);
        let pictures = pages.flat_map(|page| [Some(&page.path), page.mask.as_ref()]).flatten();
        std::iter::once(&self.skeleton).chain(self.atlases.iter().map(|atlas| &atlas.file)).chain(pictures).map(PathBuf::as_path)
    }
}
