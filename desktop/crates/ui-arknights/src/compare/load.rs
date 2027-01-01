//! What the sides of a comparison draw, and what they are in numbers.

use std::{cell::RefCell, path::PathBuf, rc::Rc};

use qaqr_core::{
    api::{
        arknights::{EnhancePage, HdMode},
        arknights_preview::{ComparedContent, Enlarged},
    },
    error::Result,
    games::arknights::view::spine::{
        Bounds, Page,
        facts::{self, ModelDifference, PictureDifference, PictureFacts},
    },
};
use qaqr_ui::{
    gpu::sprites::{SpriteView, Sprites},
    prelude::*,
    viewer::ViewTransform,
};

use crate::preview::{Art, Figure, Model, Phase, Portrait, Prepared, Sheet, Timing, find_enlarged};

/// What a worker reads for one side.
pub(super) enum Read {
    Picture(Sheet),
    Portrait(Vec<Figure>),
    Model(Box<Prepared>),
}

/// A side that was read, and its enlarged pages that are not made yet with their places.
pub(super) struct Loaded {
    read: Read,
    pub missing: Vec<(usize, EnhancePage)>,
}

pub(super) fn read(content: ComparedContent, bundle: &str, mode: HdMode) -> Result<Loaded> {
    let mut read = match content {
        ComparedContent::Image(page) => Read::Picture(Art::read(page, bundle)?),
        ComparedContent::Model(files) => Read::Model(Prepared::read(files, bundle)?),
        ComparedContent::Portrait(files) => Read::Portrait(Portrait::read(&files, bundle)?),
    };
    let mut missing = Vec::new();
    if mode != HdMode::Off {
        let own: Vec<Sheet> = read.sheets().iter().map(|sheet| (**sheet).clone()).collect();
        for (at, found) in find_enlarged(&own, mode)?.into_iter().enumerate() {
            match found {
                Enlarged::Never => {}
                Enlarged::Ready { file, .. } => {
                    if let Some(sheet) = read.sheets().get_mut(at) {
                        sheet.enlarge(file)?;
                    }
                }
                Enlarged::Missing(row) => missing.push((at, *row)),
            }
        }
    }
    Ok(Loaded { read, missing })
}

impl Read {
    /// The pictures whose size matters: the artwork, the first figure, the pages of a model.
    fn sheets(&mut self) -> Vec<&mut Sheet> {
        match self {
            Self::Picture(sheet) => vec![sheet],
            Self::Portrait(figures) => figures.first_mut().and_then(|figure| figure.sheets.first_mut()).into_iter().collect(),
            Self::Model(prepared) => prepared.sheets.iter_mut().collect(),
        }
    }
}

pub(super) enum Content {
    Picture(Art),
    Portrait(Portrait),
    Model(Box<Model>),
}

pub(super) struct Side {
    /// Which version it is.
    pub version: usize,
    pub content: Content,
    world: [f32; 4],
    /// Enlarged pages that are being made.
    pub waiting: usize,
}

impl Side {
    pub fn new(loaded: Loaded, version: usize, phase: &Rc<RefCell<Phase>>) -> Self {
        let content = match loaded.read {
            Read::Picture(sheet) => Content::Picture(Art::new(sheet)),
            Read::Portrait(figures) => Content::Portrait(Portrait::new(figures)),
            Read::Model(prepared) => Content::Model(Box::new(Model::new(prepared, false, Timing::Phase(phase.clone())))),
        };
        let mut this =
            Self { version, content, world: [0., 0., 1., 1.], waiting: loaded.missing.len() };
        this.fit();
        this
    }

    /// Frames a picture. Models are framed together, see [`frame_alike`].
    fn fit(&mut self) {
        let size = match &self.content {
            Content::Picture(art) => art.size(),
            Content::Portrait(portrait) => portrait.size(),
            Content::Model(_) => return,
        };
        self.world = [0., 0., size.width.into(), size.height.into()];
    }

    pub fn sprites(&self) -> Sprites {
        match &self.content {
            Content::Picture(art) => art.sprites().clone(),
            Content::Portrait(portrait) => portrait.sprites().clone(),
            Content::Model(model) => model.sprites().clone(),
        }
    }

    pub fn model(&self) -> Option<&Model> {
        if let Content::Model(model) = &self.content { Some(model) } else { None }
    }

    pub fn portrait(&self) -> Option<&Portrait> {
        if let Content::Portrait(portrait) = &self.content { Some(portrait) } else { None }
    }

    /// Shows a face of a figure. A side without it shows the figure as it is.
    pub fn show_face(&mut self, variant: usize, face: Option<u32>) {
        if let Content::Portrait(portrait) = &mut self.content {
            portrait.show(variant, face);
            if !portrait.faces().iter().any(|own| Some(own.number) == face) {
                portrait.show(variant, None);
            }
        }
        self.fit();
    }

    pub fn play(&mut self, animation: &str) {
        if let Content::Model(model) = &mut self.content {
            model.player_mut().set_animation(animation);
        }
    }

    /// Shows the moment of the common clock.
    pub fn refresh(&self) {
        if let Content::Model(model) = &self.content {
            model.refresh();
        }
    }

    pub fn duration(&self) -> f64 {
        self.model().map_or(0., |model| model.player().duration())
    }

    /// Takes a finished page.
    pub fn take(&mut self, at: usize, sheet: Sheet) {
        match &mut self.content {
            Content::Picture(art) => {
                art.sheet = sheet;
                art.show_sheet();
            }
            Content::Portrait(portrait) => {
                portrait.figures.first_mut().and_then(|figure| figure.sheets.first_mut()).into_iter().for_each(|own| *own = sheet.clone());
                portrait.show_sheets();
            }
            Content::Model(model) => {
                model.sheets.get_mut(at).into_iter().for_each(|own| *own = sheet.clone());
                model.show_sheets();
            }
        }
    }

    pub fn sheet(&self, at: usize) -> Option<Sheet> {
        match &self.content {
            Content::Picture(art) => Some(art.sheet.clone()),
            Content::Portrait(portrait) => portrait.figures.first()?.sheets.first().cloned(),
            Content::Model(model) => model.sheets.get(at).cloned(),
        }
    }

    /// The pictures that are compared in numbers: what is on show, or all pages of a model. Each
    /// as the version has it and as it is drawn.
    pub fn pages(&self) -> Vec<(Page, Page)> {
        let of = |sheet: &Sheet| (sheet.page.clone(), sheet.shown_page().clone());
        match &self.content {
            Content::Picture(art) => vec![of(&art.sheet)],
            Content::Portrait(portrait) => {
                let shown = portrait.shown_sheets().last().and_then(|at| portrait.sheet(*at));
                shown.map(of).into_iter().collect()
            }
            Content::Model(model) => model.sheets.iter().map(of).collect(),
        }
    }

    pub fn view(&self, zoom: f32, pan: Point<Pixels>, moving: bool) -> SpriteView {
        SpriteView {
            world: self.world,
            up: self.model().is_some(),
            view: ViewTransform { zoom, pan },
            moving,
            ..Default::default()
        }
    }

    /// Two sides of the same kind can lie over each other.
    pub fn is_like(&self, other: &Self) -> bool {
        self.model().is_some() == other.model().is_some()
    }
}

/// Reads a finished page on a worker.
pub(super) fn enlarged(mut sheet: Sheet, file: PathBuf) -> Result<Sheet> {
    sheet.enlarge(file)?;
    Ok(sheet)
}

/// Animations all models have, in the order of the first. Nothing for pictures.
pub(super) fn common_animations(sides: &[Side]) -> Vec<SharedString> {
    let Some(first) = sides.first().and_then(Side::model) else { return Vec::new() };
    let is_shared = |name: &str| sides.iter().all(|side| side.model().is_some_and(|model| model.player().has_animation(name)));
    first.animation_names.iter().filter(|name| is_shared(name)).cloned().collect()
}

/// Shows all models through the same frame, so that a difference of size is seen.
pub(super) fn frame_alike(sides: &mut [Side]) {
    let bounds = sides.iter().filter_map(Side::model).map(|model| model.player().bounds()).reduce(Bounds::union);
    if let Some(bounds) = bounds {
        const AIR: f64 = 0.08;
        let world = [
            (bounds.x - bounds.width * AIR / 2.) as f32,
            (bounds.y - bounds.height * AIR / 2.) as f32,
            (bounds.width * (1. + AIR)).max(1.) as f32,
            (bounds.height * (1. + AIR)).max(1.) as f32,
        ];
        for side in sides {
            side.world = world;
        }
    }
}

/// What is known in numbers about the sides on show.
#[derive(Clone, Default)]
pub(super) struct Numbers {
    pub facts: Vec<Vec<PictureFacts>>,
    /// For each enlarged side how far it is from the plain one.
    pub losses: Vec<Option<f64>>,
    /// Between the two versions that are compared, page by page.
    pub differences: Vec<Option<PictureDifference>>,
}

/// Works the numbers out on a worker. `sides` have the pages as the version has them and as they
/// are drawn.
pub(super) fn measure(sides: Vec<Vec<(Page, Page)>>, quality: bool) -> Result<Numbers> {
    let facts = sides.iter().map(|pages| pages.iter().map(|(_, shown)| shown.facts()).collect::<Result<Vec<_>>>());
    let facts = facts.collect::<Result<Vec<_>>>()?;
    let mut losses = Vec::with_capacity(sides.len());
    for pages in &sides {
        let mut worst = None::<f64>;
        for (plain, shown) in pages.iter().filter(|(plain, shown)| quality && plain.path != shown.path) {
            if let Some(found) = facts::difference(plain, shown)? {
                worst = Some(worst.map_or(found.psnr, |worst| worst.min(found.psnr)));
            }
        }
        losses.push(worst);
    }
    let differences = match &sides[..] {
        [first, second] if !quality => {
            first.iter().zip(second).map(|((_, a), (_, b))| facts::difference(a, b)).collect::<Result<Vec<_>>>()?
        }
        _ => Vec::new(),
    };
    Ok(Numbers { facts, losses, differences })
}

/// How the second model differs from the first.
pub(super) fn compare_models(sides: &[Side]) -> Option<ModelDifference> {
    let [first, second] = sides else { return None };
    let (first, second) = (first.model()?, second.model()?);
    Some(facts::compare_models(first.player().model(), second.player().model()))
}
