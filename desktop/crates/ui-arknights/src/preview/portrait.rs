//! Pictures that stand still: an artwork, or a story portrait with its figures and the faces each
//! can have. A face replaces the whole figure or goes where the figure shows its own.

use std::sync::Arc;

use qaqr_core::{
    api::arknights_preview::{Expression, FaceBox, ItemFiles},
    error::Result,
    games::arknights::view::spine::Page,
};
use qaqr_ui::{
    gpu::sprites::{Blend, SpriteView, Sprites, WHITE, WHOLE, sprite_view},
    prelude::*,
    viewer::ViewTransform,
};

use super::texture::Sheet;

/// A picture with its size in pixels of its own.
pub(crate) struct Art {
    pub sheet: Sheet,
    sprites: Sprites,
}

fn quad(sprites: &Sprites, layers: &[[f32; 4]]) {
    sprites.update(|frame| {
        for (at, [left, top, width, height]) in layers.iter().enumerate() {
            frame.quad([*left, *top, left + width, top + height], WHOLE, WHITE);
            frame.finish(at, Blend::Normal);
        }
    });
}

fn drawing(sprites: &Sprites, size: Size<Pixels>, corner: Pixels) -> impl FnOnce(ViewTransform) -> AnyElement + 'static {
    let sprites = sprites.clone();
    let world = [0., 0., f32::from(size.width), f32::from(size.height)];
    move |view| sprite_view(&sprites, SpriteView { world, view, corner, ..Default::default() }).into_any_element()
}

impl Art {
    pub fn read(page: Page, bundle: &str) -> Result<Sheet> {
        let sheet = Sheet::new(page, bundle, None)?;
        sheet.texture.prepare()?;
        Ok(sheet)
    }

    pub fn new(sheet: Sheet) -> Self {
        let sprites = Sprites::new(vec![sheet.shown().clone()]);
        let (width, height) = sheet.texture.size();
        quad(&sprites, &[[0., 0., width as f32, height as f32]]);
        Self { sheet, sprites }
    }

    pub fn size(&self) -> Size<Pixels> {
        let (width, height) = self.sheet.texture.size();
        size(px(width.max(1) as f32), px(height.max(1) as f32))
    }

    pub fn show_sheet(&self) {
        self.sprites.set_texture(0, self.sheet.shown().clone());
    }

    pub fn sprites(&self) -> &Sprites {
        &self.sprites
    }

    pub fn drawing(&self, corner: Pixels) -> impl FnOnce(ViewTransform) -> AnyElement + 'static {
        drawing(&self.sprites, self.size(), corner)
    }
}

/// One figure with its faces, each a picture of its own that is read when it is chosen.
pub(crate) struct Figure {
    /// The figure first, then the faces.
    pub sheets: Vec<Sheet>,
    pub faces: Vec<Expression>,
    place: FaceBox,
    size: (u32, u32),
}

pub(crate) struct Portrait {
    pub figures: Vec<Figure>,
    pub variant: usize,
    /// The number of the chosen face, nothing for the figure as it is.
    pub face: Option<u32>,
    sprites: Sprites,
}

impl Portrait {
    /// Reads the first figure. Everything else is only named.
    pub fn read(files: &Arc<ItemFiles>, bundle: &str) -> Result<Vec<Figure>> {
        let figures = files.variants.iter().map(|variant| {
            let pages = std::iter::once(files.figure(variant)).chain(variant.expressions.iter().map(|own| files.expression(own)));
            Ok(Figure {
                sheets: pages.map(|page| Sheet::new(page, bundle, None)).collect::<Result<_>>()?,
                faces: variant.expressions.clone(),
                place: variant.face,
                size: (variant.width.max(1), variant.height.max(1)),
            })
        });
        let figures = figures.collect::<Result<Vec<_>>>()?;
        if let Some(sheet) = figures.first().and_then(|figure| figure.sheets.first()) {
            sheet.texture.prepare()?;
        }
        Ok(figures)
    }

    pub fn new(figures: Vec<Figure>) -> Self {
        let mut this = Self { figures, variant: 0, face: None, sprites: Sprites::new(Vec::new()) };
        this.arrange();
        this
    }

    fn figure(&self) -> &Figure {
        &self.figures[self.variant.min(self.figures.len() - 1)]
    }

    pub fn faces(&self) -> &[Expression] {
        &self.figure().faces
    }

    pub fn show(&mut self, variant: usize, face: Option<u32>) {
        (self.variant, self.face) = (variant.min(self.figures.len() - 1), face);
        self.arrange();
    }

    pub fn size(&self) -> Size<Pixels> {
        let (width, height) = self.figure().size;
        size(px(width as f32), px(height as f32))
    }

    /// Which pictures lie over each other now, each with its place in the figure.
    fn layers(&self) -> Vec<(usize, [f32; 4])> {
        let figure = self.figure();
        let whole = [0., 0., figure.size.0 as f32, figure.size.1 as f32];
        let chosen = self.face.and_then(|number| figure.faces.iter().position(|face| face.number == number));
        match chosen.map(|at| (at + 1, figure.faces[at].whole)) {
            None => vec![(0, whole)],
            Some((at, true)) => vec![(at, whole)],
            Some((at, false)) => {
                let FaceBox { x, y, width, height } = figure.place;
                vec![(0, whole), (at, [x, y, width, height].map(|value| value as f32))]
            }
        }
    }

    fn arrange(&mut self) {
        let layers = self.layers();
        let figure = self.figure();
        let textures = layers.iter().map(|(at, _)| figure.sheets[*at].shown().clone()).collect();
        self.sprites = Sprites::new(textures);
        quad(&self.sprites, &layers.iter().map(|(_, place)| *place).collect::<Vec<_>>());
    }

    /// The pictures on show, by their place among those of the figure.
    pub fn shown_sheets(&self) -> Vec<usize> {
        self.layers().into_iter().map(|(at, _)| at).collect()
    }

    pub fn sheet(&self, at: usize) -> Option<&Sheet> {
        self.figure().sheets.get(at)
    }

    pub fn sheet_mut(&mut self, at: usize) -> Option<&mut Sheet> {
        let variant = self.variant.min(self.figures.len() - 1);
        self.figures[variant].sheets.get_mut(at)
    }

    pub fn show_sheets(&mut self) {
        self.arrange();
    }

    /// The figure and the face over it as files, with the place of the face.
    pub fn pages(&self) -> (Page, Option<(Page, [f64; 4])>) {
        let layers = self.layers();
        let figure = self.figure();
        let page = |at: usize| figure.sheets[at].page.clone();
        let face = layers.get(1).map(|(at, place)| (page(*at), place.map(f64::from)));
        (page(layers[0].0), face)
    }

    pub fn sprites(&self) -> &Sprites {
        &self.sprites
    }

    pub fn drawing(&self, corner: Pixels) -> impl FnOnce(ViewTransform) -> AnyElement + 'static {
        drawing(&self.sprites, self.size(), corner)
    }
}
