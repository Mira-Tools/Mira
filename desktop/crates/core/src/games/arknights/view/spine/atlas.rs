//! Texture atlases as Spine 3.8 and later write them: pages, each followed by its regions.

use super::data::Turn;
use crate::prelude::*;

const PAGES: usize = 64;
const REGIONS: usize = 65536;

#[derive(Default)]
pub(super) struct AtlasFile {
    pub pages: Vec<PageFile>,
    pub regions: Vec<RegionFile>,
}

/// The size regions are measured in, 0 when the atlas does not say. The picture itself may be
/// larger.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct PageFile {
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct RegionFile {
    pub name: String,
    pub page: usize,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    /// Before transparent edges were cut off.
    pub original_width: f64,
    pub original_height: f64,
    pub offset_x: f64,
    pub offset_y: f64,
    pub rotate: Turn,
}

fn numbers<const N: usize>(text: &str) -> Result<[f64; N]> {
    let values: Vec<f64> = text.split(',').map(|part| part.trim().parse::<f64>()).collect::<Result<_, _>>()?;
    ensure!(values.iter().all(|value| value.is_finite()), "Invalid number in an atlas");
    values.try_into().ok().context("Invalid entry in an atlas")
}

fn turn(text: &str) -> Result<Turn> {
    if text == "false" {
        return Ok(Turn::None);
    }
    let [degrees] = if text == "true" { [90.] } else { numbers(text)? };
    Ok([Turn::None, Turn::Quarter, Turn::Half, Turn::ThreeQuarters][((degrees / 90.).round() as i64).rem_euclid(4) as usize])
}

/// A region while its lines are read.
#[derive(Default)]
struct Open {
    own: RegionFile,
    place: Option<[f64; 2]>,
    size: Option<[f64; 2]>,
    original: Option<[f64; 2]>,
}

impl Open {
    fn read(&mut self, key: &str, value: &str) -> Result<()> {
        match key {
            "rotate" => self.own.rotate = turn(value)?,
            "xy" => self.place = Some(numbers(value)?),
            "size" => self.size = Some(numbers(value)?),
            "bounds" => {
                let [x, y, width, height] = numbers(value)?;
                (self.place, self.size) = (Some([x, y]), Some([width, height]));
            }
            "orig" => self.original = Some(numbers(value)?),
            "offset" => [self.own.offset_x, self.own.offset_y] = numbers(value)?,
            "offsets" => {
                let [x, y, width, height] = numbers(value)?;
                (self.own.offset_x, self.own.offset_y, self.original) = (x, y, Some([width, height]));
            }
            _ => {}
        }
        Ok(())
    }

    fn finish(self) -> Result<RegionFile> {
        let (Some([x, y]), Some([width, height])) = (self.place, self.size) else {
            bail!("Region without a place in an atlas: {}", self.own.name.chars().take(80).collect::<String>());
        };
        let [original_width, original_height] = self.original.unwrap_or([width, height]);
        Ok(RegionFile { x, y, width, height, original_width, original_height, ..self.own })
    }
}

impl AtlasFile {
    /// Adds the pages and regions of one atlas file.
    pub fn read(&mut self, data: &[u8]) -> Result<()> {
        let text = String::from_utf8_lossy(data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data));
        let mut in_page = false;
        let mut region = None::<Open>;
        // A line with a name ends the region before it, an empty one the page as well.
        for line in text.lines().map(str::trim) {
            let entry = line.split_once(':').map(|(key, value)| (key.trim(), value.trim()));
            let Some((key, value)) = entry else {
                self.regions.extend(region.take().map(Open::finish).transpose()?);
                if line.is_empty() {
                    in_page = false;
                } else if in_page {
                    ensure!(self.regions.len() < REGIONS, "Too many regions in an atlas");
                    let own = RegionFile { name: line.to_owned(), page: self.pages.len() - 1, ..RegionFile::default() };
                    region = Some(Open { own, ..Open::default() });
                } else {
                    ensure!(self.pages.len() < PAGES, "Too many pages in an atlas");
                    self.pages.push(PageFile::default());
                    in_page = true;
                }
                continue;
            };
            ensure!(in_page, "Invalid entry in an atlas");
            match (&mut region, key) {
                (Some(region), _) => region.read(key, value)?,
                (None, "size") => {
                    let [width, height] = numbers(value)?;
                    if let Some(page) = self.pages.last_mut() {
                        *page = PageFile { width, height };
                    }
                }
                (None, _) => {}
            }
        }
        self.regions.extend(region.map(Open::finish).transpose()?);
        Ok(())
    }
}
