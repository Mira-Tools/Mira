//! The pictures of a model, and of everything else a preview shows.

use std::io::Cursor;

use image::ImageReader;

use crate::{prelude::*, task};

/// More pixels than this are no picture of the game.
const LARGEST: u64 = 64 << 20;

/// A picture of an atlas, or one that stands for itself: a file, and where the game keeps the
/// coverage apart a second one that has it in its red channel.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page {
    pub path: PathBuf,
    pub mask: Option<PathBuf>,
    /// The mask is only guessed to belong to the picture. It is left out when the picture already
    /// has coverage of its own.
    pub mask_is_guess: bool,
    /// Nobody says whether the colours of the file are multiplied with their coverage.
    /// Pictures beside models never are.
    pub is_page: bool,
    /// What the picture is called in the game, and what the tools say it is, for finding its
    /// enlarged version.
    pub target: String,
    pub from: Option<Value>,
}

/// Decoded pixels, premultiplied: red, green, blue and alpha of each from the top left on.
#[derive(Clone, PartialEq)]
pub struct PageImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// A texture as the game stores it: all levels one after the other, the lowest row first.
pub struct Blocks {
    pub width: u32,
    pub height: u32,
    pub levels: u32,
    /// The size of what is seen, in the corner of the first row. The rest repeats its edge.
    pub picture: [u32; 2],
    /// BC7, otherwise four bytes for each pixel.
    pub is_compressed: bool,
    pub data: Vec<u8>,
    /// The coverage where the game keeps it apart: a texture of the same kind that has it in its
    /// red channel.
    pub cover: Option<Vec<u8>>,
}

/// A picture for the graphics card.
pub enum PageTexture {
    Pixels(PageImage),
    Stored {
        blocks: Blocks,
        /// The colours of the blocks are not multiplied with their coverage.
        is_straight: bool,
        /// The level after the last one of the blocks, premultiplied.
        smaller: PageImage,
    },
}

impl Page {
    pub fn picture(path: PathBuf) -> Self {
        Self { path, ..Self::default() }
    }

    pub fn decode(&self) -> Result<PageImage> {
        let mut page = PageImage::read(&self.path)?;
        if let Some(mask) = &self.mask
            && (!self.mask_is_guess || page.is_plain())
        {
            page.cover(&PageImage::read(mask)?);
        }
        if !self.is_page || page.is_straight() {
            page.multiply();
        }
        Ok(page)
    }

    /// What is handed to the graphics card. A stored texture stays as it is, with the levels it
    /// lacks beside it.
    pub fn load(&self) -> Result<PageTexture> {
        if self.mask.is_some() || !Blocks::is_file(&self.path) {
            return self.decode().map(PageTexture::Pixels);
        }
        let blocks = Blocks::read(&self.path)?;
        if !blocks.is_compressed {
            return self.decode().map(PageTexture::Pixels);
        }
        let largest = blocks.decode(0)?;
        let is_straight = !self.is_page || largest.is_straight();
        let mut last = if blocks.levels == 1 { largest } else { blocks.decode(blocks.levels - 1)? };
        if is_straight {
            last.multiply();
        }
        Ok(PageTexture::Stored { blocks, is_straight, smaller: last.halved() })
    }

    pub fn size(&self) -> Result<(u32, u32)> {
        if Blocks::is_file(&self.path) {
            return Blocks::measure(&self.path);
        }
        let reader = ImageReader::open(&self.path).with_context(|| self.path.display().to_string())?;
        Ok(reader.with_guessed_format()?.into_dimensions()?)
    }
}

impl PageImage {
    /// Reads a picture whose colours are not premultiplied, and multiplies them. Do it before
    /// scaling, or transparent padding bleeds into what is beside it.
    pub fn open(path: &Path) -> Result<Self> {
        Page::picture(path.to_owned()).decode()
    }

    /// The pixels as they are in the file.
    fn read(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path).with_context(|| path.display().to_string())?;
        if Blocks::is_file(path) {
            return Blocks::parse(&bytes)?.decode(0);
        }
        let mut reader = ImageReader::new(Cursor::new(&bytes)).with_guessed_format()?;
        reader.no_limits();
        let (width, height) = ImageReader::new(Cursor::new(&bytes)).with_guessed_format()?.into_dimensions()?;
        ensure!(u64::from(width) * u64::from(height) <= LARGEST, "A picture is too large");
        let picture = reader.decode().with_context(|| path.display().to_string())?.into_rgba8();
        Ok(Self { width, height, pixels: picture.into_raw() })
    }

    /// The colour is opaque or empty everywhere, up to what block compression changes.
    fn is_plain(&self) -> bool {
        let coverage = || self.pixels.iter().skip(3).step_by(4);
        coverage().all(|alpha| *alpha >= 253) || coverage().all(|alpha| *alpha == 0)
    }

    /// Whether the colours are not multiplied with their coverage. What a premultiplied page
    /// leaves transparent is black, and no colour is brighter than its coverage.
    fn is_straight(&self) -> bool {
        let (mut empty, mut colored, mut partial, mut brighter) = (0u64, 0u64, 0u64, 0u64);
        for pixel in self.pixels.as_chunks::<4>().0 {
            let [red, green, blue, alpha] = *pixel;
            let brightest = red.max(green).max(blue);
            match alpha {
                0 => {
                    empty += 1;
                    colored += u64::from(brightest > 8);
                }
                17..=239 => {
                    partial += 1;
                    brighter += u64::from(brightest.saturating_sub(alpha) > 16);
                }
                _ => {}
            }
        }
        colored > empty / 100 || (partial >= 50 && brighter * 25 >= partial)
    }

    /// Takes the coverage from the red channel of a mask, which may have another size.
    fn cover(&mut self, mask: &Self) {
        if mask.width == 0 || mask.height == 0 {
            return;
        }
        if (mask.width, mask.height) == (self.width, self.height) {
            for (pixel, own) in self.pixels.as_chunks_mut::<4>().0.iter_mut().zip(mask.pixels.as_chunks::<4>().0) {
                pixel[3] = own[0];
            }
            return;
        }
        let steps = |own: u32, other: u32| -> Vec<(usize, usize, f32)> {
            let ratio = other as f32 / own as f32;
            let step = |at: u32| {
                let place = ((at as f32 + 0.5) * ratio - 0.5).clamp(0., (other - 1) as f32);
                let first = place as u32;
                (first as usize, (first + 1).min(other - 1) as usize, place.fract())
            };
            (0..own).map(step).collect()
        };
        let (columns, rows) = (steps(self.width, mask.width), steps(self.height, mask.height));
        let red = |x: usize, y: usize| f32::from(mask.pixels[(y * mask.width as usize + x) * 4]);
        for (line, (top, bottom, down)) in self.pixels.chunks_exact_mut(self.width as usize * 4).zip(rows) {
            for (pixel, &(left, right, across)) in line.as_chunks_mut::<4>().0.iter_mut().zip(&columns) {
                let mixed = |y: usize| red(left, y) * (1. - across) + red(right, y) * across;
                pixel[3] = (mixed(top) * (1. - down) + mixed(bottom) * down).round() as u8;
            }
        }
    }

    fn multiply(&mut self) {
        for pixel in self.pixels.as_chunks_mut::<4>().0 {
            let alpha = pixel[3];
            if alpha != 255 {
                for channel in &mut pixel[..3] {
                    let product = u32::from(*channel) * u32::from(alpha) + 128;
                    *channel = ((product + (product >> 8)) >> 8) as u8;
                }
            }
        }
    }
}

/// The description in front of a stored texture.
#[derive(Clone, Copy, PartialEq, Deserialize)]
struct Stored {
    width: u32,
    height: u32,
    mips: u32,
    /// As Unity numbers them: 25 is BC7, 4 is RGBA32.
    format: u32,
    picture: [u32; 2],
    bytes: usize,
}

impl Stored {
    /// The picture of a file, whether its coverage follows it, and what comes after the
    /// description.
    fn read(bytes: &[u8]) -> Result<(Self, bool, &[u8])> {
        #[derive(Deserialize)]
        struct Header {
            pictures: Vec<Stored>,
        }
        let damaged = "A stored texture is damaged";
        let rest = bytes.strip_prefix(b"BCT1").context(damaged)?;
        let (size, rest) = rest.split_first_chunk::<4>().context(damaged)?;
        let (header, packed) = rest.split_at_checked(u32::from_le_bytes(*size) as usize).context(damaged)?;
        let header: Header = serde_json::from_slice(header)?;
        let has_cover = match header.pictures[..] {
            [_] => false,
            [own, cover] if own == cover => true,
            _ => bail!(damaged),
        };
        Ok((header.pictures[0], has_cover, packed))
    }
}

impl Blocks {
    pub fn is_file(path: &Path) -> bool {
        path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("bct"))
    }

    /// Reads a file of the texture store.
    pub fn read(path: &Path) -> Result<Self> {
        Self::parse(&std::fs::read(path).with_context(|| path.display().to_string())?)
    }

    /// The size of what is seen, by the start of the file alone.
    fn measure(path: &Path) -> Result<(u32, u32)> {
        use std::io::Read as _;
        let mut start = Vec::with_capacity(4096);
        let file = std::fs::File::open(path).with_context(|| path.display().to_string())?;
        file.take(4096).read_to_end(&mut start)?;
        let [width, height] = Stored::read(&start)?.0.picture;
        Ok((width, height))
    }

    fn parse(bytes: &[u8]) -> Result<Self> {
        let (Stored { width, height, mips, format, picture, bytes }, has_cover, packed) = Stored::read(bytes)?;
        let damaged = "A stored texture is damaged";
        ensure!(u64::from(width) * u64::from(height) <= LARGEST && matches!(format, 4 | 25), damaged);
        let is_compressed = format == 25;
        let own = Self { width, height, levels: mips, picture, is_compressed, data: Vec::new(), cover: None };
        ensure!((1..=14).contains(&mips) && picture[0] <= width && picture[1] <= height, damaged);
        ensure!(bytes == (0..mips).map(|level| own.level_bytes(level)).sum::<usize>(), damaged);
        let whole = if has_cover { bytes * 2 } else { bytes };
        let mut data = lz4_flex::block::decompress(packed, whole)?;
        ensure!(data.len() == whole, damaged);
        let cover = has_cover.then(|| data.split_off(bytes));
        Ok(Self { data, cover, ..own })
    }

    pub fn level_size(&self, level: u32) -> [u32; 2] {
        [self.width, self.height].map(|side| (side >> level).max(1))
    }

    fn level_bytes(&self, level: u32) -> usize {
        let [width, height] = self.level_size(level).map(|side| side as usize);
        if self.is_compressed { width.div_ceil(4) * height.div_ceil(4) * 16 } else { width * height * 4 }
    }

    /// One level as pixels, the first row on top and without the padding.
    pub fn decode(&self, level: u32) -> Result<PageImage> {
        let mut picture = self.unpack(&self.data, level)?;
        if let Some(cover) = &self.cover {
            picture.cover(&self.unpack(cover, level)?);
        }
        Ok(picture)
    }

    fn unpack(&self, data: &[u8], level: u32) -> Result<PageImage> {
        ensure!(level < self.levels, "A stored texture is damaged");
        let [width, height] = self.level_size(level).map(|side| side as usize);
        let start = (0..level).map(|level| self.level_bytes(level)).sum::<usize>();
        let data = &data[start..start + self.level_bytes(level)];
        let mut whole = Vec::new();
        let pixels = if self.is_compressed {
            whole.resize(width.div_ceil(4) * 4 * height.div_ceil(4) * 4 * 4, 0);
            let pitch = width.div_ceil(4) * 16;
            // Rows of blocks, a few for each piece of work.
            const ROWS: usize = 32;
            let pieces = whole.chunks_mut(pitch * 4 * ROWS).zip(data.chunks(width.div_ceil(4) * 16 * ROWS));
            let work = pieces.map(|(pixels, blocks)| {
                move || {
                    for (pixels, blocks) in pixels.chunks_mut(pitch * 4).zip(blocks.chunks(width.div_ceil(4) * 16)) {
                        for (at, block) in blocks.as_chunks::<16>().0.iter().enumerate() {
                            bcdec_rs::bc7(block, &mut pixels[at * 16..], pitch);
                        }
                    }
                }
            });
            task::parallel(work.collect(), 8);
            whole.as_slice()
        } else {
            data
        };
        let pitch = if self.is_compressed { width.div_ceil(4) * 16 } else { width * 4 };
        let shown = self.picture.map(|side| ((side >> level).max(1)) as usize);
        let mut picture = Vec::with_capacity(shown[0] * shown[1] * 4);
        for row in (0..shown[1]).rev() {
            picture.extend_from_slice(&pixels[row * pitch..][..shown[0] * 4]);
        }
        Ok(PageImage { width: shown[0] as u32, height: shown[1] as u32, pixels: picture })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stored_texture_comes_back_upright_and_without_padding() {
        // Two rows of three pixels in a texture of four by four, the lowest row first.
        let pixel = |x: usize, y: usize| [x as u8 * 10, y as u8 * 10, 0, 255];
        let data: Vec<u8> = (0..4).flat_map(|y| (0..4).flat_map(move |x| pixel(x, y))).collect();
        let own = json!({ "width": 4, "height": 4, "mips": 1, "format": 4, "picture": [3, 2], "bytes": 64 });
        let header = json!({ "pictures": [own, own] }).to_string();
        // The coverage is a texture of its own, in the red channel.
        let cover: Vec<u8> = (0..4).flat_map(|y| (0..4).flat_map(move |x| [200 + x as u8 + y as u8 * 10, 9, 9, 255])).collect();
        let mut file = b"BCT1".to_vec();
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.bct");
        file.extend((header.len() as u32).to_le_bytes());
        file.extend(header.as_bytes());
        file.extend(lz4_flex::block::compress(&[data, cover].concat()));
        std::fs::write(&path, &file).unwrap();
        assert_eq!(Page::picture(path).size().unwrap(), (3, 2));
        let picture = Blocks::parse(&file).unwrap().decode(0).unwrap();
        assert_eq!((picture.width, picture.height), (3, 2));
        assert_eq!((&picture.pixels[..4], &picture.pixels[20..]), (&[0, 10, 0, 210][..], &[20, 0, 0, 202][..]));
        file.truncate(file.len() - 9);
        assert!(Blocks::parse(&file).is_err());
    }

    #[test]
    fn a_mask_of_another_size_covers_the_picture() {
        let of = |width, height, value: fn(u32) -> [u8; 4]| PageImage { width, height, pixels: (0..width * height).flat_map(value).collect() };
        let mut picture = of(4, 1, |_| [200, 100, 0, 255]);
        picture.cover(&of(2, 1, |x| [x as u8 * 200, 9, 9, 9]));
        let covered: Vec<u8> = picture.pixels.iter().skip(3).step_by(4).copied().collect();
        assert_eq!(covered, [0, 50, 150, 200]);
        assert!(picture.is_straight());
        picture.multiply();
        assert_eq!(&picture.pixels[4..8], [39, 20, 0, 50]);
    }
}
