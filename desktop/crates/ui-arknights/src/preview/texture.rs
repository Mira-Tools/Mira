//! The pictures of previews on their way to the graphics card.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use qaqr_core::{
    error::Result,
    games::arknights::{
        stat,
        view::spine::{Page, PageImage, PageTexture},
    },
};
use qaqr_ui::gpu::{
    sprites::SpriteTexture,
    textures::{Loader, Pixels, TextureData},
};

fn pixels(image: PageImage) -> Pixels {
    Pixels { size: [image.width, image.height], data: image.pixels }
}

fn loader(page: Page) -> Loader {
    Arc::new(move || {
        Ok(match page.load()? {
            PageTexture::Pixels(image) => TextureData::Pixels(pixels(image)),
            PageTexture::Stored { blocks, is_straight, smaller } => TextureData::Blocks {
                size: [blocks.width, blocks.height],
                levels: blocks.levels,
                picture: blocks.picture,
                data: blocks.data,
                cover: blocks.cover,
                is_straight,
                smaller: pixels(smaller),
            },
        })
    })
}

/// Names a file by what Windows knows it by, which stays when its Mod is switched on or off.
fn identity(path: &Path) -> String {
    match stat::read(path) {
        Ok(Some(own)) => format!("{}:{}:{}", own.file, own.size, own.modified_ns),
        _ => path.to_string_lossy().into_owned(),
    }
}

/// A picture for a canvas. It is read when it is drawn first, or by
/// [`prepare`](SpriteTexture::prepare).
pub(crate) fn texture(page: &Page) -> Result<SpriteTexture> {
    let mask = page.mask.as_deref().map(identity).unwrap_or_default();
    let name = format!("{}|{mask}|{}", identity(&page.path), page.is_page);
    SpriteTexture::named(&name, || page.size(), loader(page.clone()))
}

/// A picture a preview shows, with what is needed to find its enlarged version.
#[derive(Clone)]
pub(crate) struct Sheet {
    pub page: Page,
    /// The bundle it is of, when the picture does not say so itself.
    pub bundle: String,
    /// The atlas a page belongs to.
    pub atlas: Option<PathBuf>,
    pub texture: SpriteTexture,
    /// How the game shows it, once that is there.
    pub enlarged: Option<(Page, SpriteTexture)>,
}

impl Sheet {
    pub fn new(page: Page, bundle: &str, atlas: Option<&Path>) -> Result<Self> {
        let texture = texture(&page)?;
        Ok(Self { page, bundle: bundle.to_owned(), atlas: atlas.map(Path::to_owned), texture, enlarged: None })
    }

    /// What is drawn now.
    pub fn shown(&self) -> &SpriteTexture {
        self.enlarged.as_ref().map_or(&self.texture, |(_, texture)| texture)
    }

    /// The file behind what is drawn now.
    pub fn shown_page(&self) -> &Page {
        self.enlarged.as_ref().map_or(&self.page, |(page, _)| page)
    }

    /// Takes a finished texture of the store.
    pub fn enlarge(&mut self, file: PathBuf) -> Result<()> {
        let page = Page { path: file, mask: None, ..self.page.clone() };
        let texture = texture(&page)?;
        texture.prepare()?;
        self.enlarged = Some((page, texture));
        Ok(())
    }
}
