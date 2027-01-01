//! Two pictures or two models in numbers.

use image::{RgbaImage, imageops};

use super::{
    pages::{Blocks, Page, PageImage},
    player::SpineModel,
};
use crate::prelude::*;

/// What a picture is in the game.
#[derive(Clone, Debug, PartialEq)]
pub struct PictureFacts {
    pub size: [u32; 2],
    pub format: &'static str,
    /// Memory on the graphics card.
    pub bytes: u64,
}

/// How much one picture differs from another.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PictureDifference {
    /// Pixels of the smaller one with another colour, and all it has.
    pub changed: u64,
    pub total: u64,
    /// The largest difference of a channel, up to 255.
    pub peak: u8,
    /// Peak signal to noise in dB, infinite for the same picture.
    pub psnr: f64,
    /// The middle of the place that differs most, from 0 to 1 on each axis.
    pub place: Option<[f32; 2]>,
}

impl Page {
    /// How the game keeps the picture. Pictures of Mods are compressed when they are built in.
    pub fn facts(&self) -> Result<PictureFacts> {
        if Blocks::is_file(&self.path) {
            let blocks = Blocks::read(&self.path)?;
            let format = if blocks.is_compressed { "BC7" } else { "RGBA32" };
            return Ok(PictureFacts { size: blocks.picture, format, bytes: (blocks.data.len() + blocks.cover.map_or(0, |cover| cover.len())) as u64 });
        }
        let (width, height) = self.size()?;
        // A page of a model cannot be padded to whole blocks: its atlas counts from its edges.
        let is_whole = width % 4 == 0 && height % 4 == 0;
        let blocks = |side: u32| u64::from(side.div_ceil(4)) * 4;
        let (format, bytes) = if is_whole || !self.is_page {
            ("BC7", blocks(width) * blocks(height))
        } else {
            ("RGBA32", u64::from(width) * u64::from(height) * 4)
        };
        // Coverage that is kept apart is a second texture.
        let count = if self.mask.is_some() { 2 } else { 1 };
        Ok(PictureFacts { size: [width, height], format, bytes: bytes * count })
    }
}

fn sized(image: PageImage, width: u32, height: u32) -> Result<Vec<u8>> {
    if (image.width, image.height) == (width, height) {
        return Ok(image.pixels);
    }
    let image = RgbaImage::from_raw(image.width, image.height, image.pixels).context("A picture is cut short")?;
    Ok(imageops::resize(&image, width, height, imageops::FilterType::Triangle).into_raw())
}

/// Compares two pictures of the same shape, the larger one made as small as the other. Nothing
/// when they have different shapes.
pub fn difference(first: &Page, second: &Page) -> Result<Option<PictureDifference>> {
    let (first, second) = (first.decode()?, second.decode()?);
    let shape = |image: &PageImage| f64::from(image.width) / f64::from(image.height.max(1));
    if (shape(&first) / shape(&second).max(1e-6) - 1.).abs() > 0.02 {
        return Ok(None);
    }
    let (width, height) = if first.width <= second.width { (first.width, first.height) } else { (second.width, second.height) };
    let (first, second) = (sized(first, width, height)?, sized(second, width, height)?);
    /// Differences are gathered in squares of this many pixels.
    const TILE: usize = 32;
    let across = (width as usize).div_ceil(TILE);
    let mut tiles = vec![0u64; across * (height as usize).div_ceil(TILE)];
    let (mut changed, mut peak, mut squares) = (0, 0, 0u64);
    for (at, (a, b)) in first.as_chunks::<4>().0.iter().zip(second.as_chunks::<4>().0).enumerate() {
        if a == b {
            continue;
        }
        let differs = |channel: usize| u64::from(a[channel].abs_diff(b[channel]));
        let own = (0..4).map(differs).map(|own| own * own).sum::<u64>();
        peak = (0..4).map(|channel| a[channel].abs_diff(b[channel])).fold(peak, u8::max);
        (changed, squares) = (changed + 1, squares + own);
        tiles[at / width as usize / TILE * across + at % width as usize / TILE] += own;
    }
    let total = u64::from(width) * u64::from(height);
    let mean = squares as f64 / (total * 4).max(1) as f64;
    let psnr = if squares == 0 { f64::INFINITY } else { 10. * (255. * 255. / mean).log10() };
    let most = tiles.iter().enumerate().max_by_key(|(_, sum)| **sum).filter(|(_, sum)| **sum > 0);
    let place = most.map(|(at, _)| {
        let middle = |tile: usize, side: u32| (((tile * TILE + TILE / 2) as f32) / side as f32).min(1.);
        [middle(at % across, width), middle(at / across, height)]
    });
    Ok(Some(PictureDifference { changed, total, peak, psnr, place }))
}

/// What one model has and the other has not, seen from the second one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelDifference {
    /// Animations of the first that the second lacks. The game stands still where it plays one.
    pub missing: Vec<String>,
    pub added: Vec<String>,
    /// Animations with another length: first and second, in seconds.
    pub lengths: Vec<(String, f64, f64)>,
    /// Events of the first an animation of the second no longer has.
    pub silent: Vec<(String, String)>,
    /// Bones and slots of both.
    pub bones: [usize; 2],
    pub slots: [usize; 2],
    /// Names of bones the second lacks.
    pub missing_bones: Vec<String>,
}

impl ModelDifference {
    pub fn is_empty(&self) -> bool {
        self.missing.is_empty() && self.added.is_empty() && self.lengths.is_empty() && self.silent.is_empty()
            && self.missing_bones.is_empty() && self.slots[0] == self.slots[1]
    }
}

pub fn compare_models(first: &SpineModel, second: &SpineModel) -> ModelDifference {
    let (own, other) = (first.data(), second.data());
    let of = |name: &str| other.animations.iter().find(|animation| animation.name == name);
    let mut found = ModelDifference {
        bones: [own.bones.len(), other.bones.len()],
        slots: [own.slots.len(), other.slots.len()],
        ..Default::default()
    };
    for animation in &own.animations {
        let Some(next) = of(&animation.name) else {
            found.missing.push(animation.name.clone());
            continue;
        };
        // A frame at thirty for each second is no difference.
        if (animation.duration - next.duration).abs() > 1. / 30. {
            found.lengths.push((animation.name.clone(), animation.duration, next.duration));
        }
        let mut silent: Vec<&String> = animation.events.iter().map(|(_, name)| name).collect();
        silent.sort();
        silent.dedup();
        silent.retain(|name| !next.events.iter().any(|(_, own)| own == *name));
        found.silent.extend(silent.into_iter().map(|name| (animation.name.clone(), name.clone())));
    }
    let known = |name: &String| own.animations.iter().any(|animation| animation.name == *name);
    found.added = other.animations.iter().map(|animation| animation.name.clone()).filter(|name| !known(name)).collect();
    let bones: std::collections::HashSet<&String> = other.bones.iter().map(|bone| &bone.name).collect();
    found.missing_bones = own.bones.iter().map(|bone| &bone.name).filter(|name| !bones.contains(name)).cloned().collect();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_of_different_sizes_are_compared_where_they_differ() {
        let folder = tempfile::tempdir().unwrap();
        let save = |name: &str, side: u32, color: fn(u32, u32) -> [u8; 4]| {
            let path = folder.path().join(name);
            RgbaImage::from_fn(side, side, |x, y| image::Rgba(color(x, y))).save(&path).unwrap();
            Page::picture(path)
        };
        let plain = save("a.png", 64, |_, _| [100, 100, 100, 255]);
        let larger = save("b.png", 128, |x, y| if x >= 96 && y >= 96 { [140, 100, 100, 255] } else { [100, 100, 100, 255] });
        let found = difference(&plain, &larger).unwrap().unwrap();
        assert_eq!((found.total, found.peak, found.place), (4096, 40, Some([0.75, 0.75])));
        assert!((256..=300).contains(&found.changed), "{}", found.changed);
        // One channel of four differs by 40 in a sixteenth of the picture.
        assert!((found.psnr - 10. * (255f64 * 255. / (40. * 40. / 64.)).log10()).abs() < 0.3, "{}", found.psnr);
        assert_eq!(difference(&plain, &plain).unwrap().unwrap().psnr, f64::INFINITY);
        assert_eq!(difference(&plain, &save("c.png", 63, |_, _| [0; 4])).unwrap().map(|found| found.total), Some(63 * 63));
        let wide = folder.path().join("d.png");
        RgbaImage::new(64, 32).save(&wide).unwrap();
        assert_eq!(difference(&plain, &Page::picture(wide)).unwrap(), None);
        assert_eq!(plain.facts().unwrap(), PictureFacts { size: [64, 64], format: "BC7", bytes: 4096 });
        let odd = Page { is_page: true, ..save("e.png", 63, |_, _| [0; 4]) };
        assert_eq!(odd.facts().unwrap(), PictureFacts { size: [63, 63], format: "RGBA32", bytes: 63 * 63 * 4 });
    }
}
