//! Writes what a preview shows into files: one moment as a picture, or an animation that moves.

use std::{fs, io::BufWriter, sync::Arc};

use image::{ImageFormat, RgbaImage};

use super::{
    pages::Page,
    player::{Bounds, Camera, SpineModel, SpinePlayer},
    raster::{Texture, render, straight},
    source::ModelFiles,
};
use crate::{prelude::*, task::{self, CancelToken}};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// One moment.
    Png,
    /// PNG with several frames, without loss.
    Apng,
    Webp,
}

/// What of a model is written.
#[derive(Clone, Debug)]
pub struct ModelExport {
    pub files: Arc<ModelFiles>,
    /// The pictures of the pages, when they are others than those of the model.
    pub pages: Option<Vec<Page>>,
    pub skin: Option<String>,
    pub animation: Option<String>,
    /// The moment of a single picture.
    pub time: f64,
    /// Slots that are left out, by their place in the skeleton.
    pub hidden: Vec<usize>,
    /// The part of the model's world that fills the picture.
    pub world: Bounds,
    pub size: (u32, u32),
    /// Frames for each second, and how fast the animation runs.
    pub rate: u32,
    pub speed: f64,
    /// Transparent without one.
    pub background: Option<[u8; 3]>,
    pub format: Format,
}

/// Lays a picture on a ground.
fn ground(picture: &mut RgbaImage, color: Option<[u8; 3]>) {
    let Some(color) = color else { return };
    for pixel in picture.pixels_mut() {
        let alpha = u32::from(pixel.0[3]);
        let mixed = |at: usize| ((u32::from(pixel.0[at]) * alpha + u32::from(color[at]) * (255 - alpha) + 127) / 255) as u8;
        pixel.0 = [mixed(0), mixed(1), mixed(2), 255];
    }
}

/// Writes a file under another name first, so that one that could not be finished is never found.
fn finished(target: &Path, write: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
    let name = target.file_name().context("a file name is missing")?.to_string_lossy().into_owned();
    let open = target.with_file_name(format!("{name}.part"));
    let done = write(&open).and_then(|()| Ok(fs::rename(&open, target)?));
    if done.is_err() {
        let _ = fs::remove_file(&open);
    }
    done
}

/// Draws the frames of an export, each on a thread of its own.
struct Frames<'a> {
    export: &'a ModelExport,
    model: Arc<SpineModel>,
    textures: Vec<Texture>,
    camera: Camera,
}

impl Frames<'_> {
    fn draw(&self, time: f64) -> RgbaImage {
        let mut player = SpinePlayer::new(self.model.clone());
        if let Some(animation) = &self.export.animation {
            player.set_animation(animation);
        }
        for slot in &self.export.hidden {
            player.hide_slot(*slot, true);
        }
        player.seek(time);
        let (width, height) = self.export.size;
        let mut picture = render(player.frame(), &self.textures, self.camera, width, height);
        ground(&mut picture, self.export.background);
        picture
    }
}

/// Writes one moment or a whole animation. `progress` is told how many of how many frames are
/// done.
pub fn export(own: &ModelExport, target: &Path, progress: &dyn Fn(u64, u64), cancel: &CancelToken) -> Result<()> {
    let (width, height) = own.size;
    ensure!((1..=8192).contains(&width) && (1..=8192).contains(&height), "The size of a picture is out of range");
    let model = SpineModel::dressed(&own.files, own.skin.as_deref().or(own.files.settings.skin.as_deref()))?;
    let pages = own.pages.as_ref().unwrap_or(&model.pages);
    let decode: Vec<_> = pages.iter().map(|page| || page.decode().map(Texture::new)).collect();
    let textures = task::parallel(decode, 4).into_iter().collect::<Result<Vec<_>>>()?;
    let world = own.world;
    let zoom = f64::from(width) / world.width.max(0.001);
    let camera = Camera { x: world.x + world.width / 2., y: world.y + world.height / 2., zoom };
    let duration = {
        let mut player = SpinePlayer::new(model.clone());
        own.animation.as_ref().map(|animation| player.set_animation(animation));
        player.duration()
    };
    let frames = Frames { export: own, model, textures, camera };
    if own.format == Format::Png {
        let picture = frames.draw(own.time);
        return finished(target, |file| Ok(picture.save_with_format(file, ImageFormat::Png)?));
    }
    let (rate, speed) = (own.rate.clamp(1, 120), own.speed.clamp(0.05, 20.));
    let count = ((duration / speed * f64::from(rate)).round() as u64).clamp(1, 20_000);
    // The last frame is followed by the first one again.
    let time = |at: u64| at as f64 / f64::from(rate) * speed;
    let at_once = if u64::from(width) * u64::from(height) > 1 << 20 { 3 } else { 8 };
    finished(target, |file| {
        let mut writer = Animation::new(file, own.format, own.size, count, rate)?;
        for first in (0..count).step_by(at_once) {
            cancel.check()?;
            let batch: Vec<_> = (first..(first + at_once as u64).min(count)).map(|at| { let frames = &frames; move || frames.draw(time(at)) }).collect();
            for (place, picture) in task::parallel(batch, at_once).into_iter().enumerate() {
                let at = first + place as u64;
                writer.add(&picture, at)?;
                progress(at + 1, count);
            }
        }
        writer.finish(count)
    })
}

/// An artwork, or the figure of a portrait with a face in its place: left, top, width and height
/// in pixels of the figure.
pub fn compose(figure: &Page, face: Option<(&Page, [f64; 4])>) -> Result<RgbaImage> {
    let figure = figure.decode()?;
    let mut whole = RgbaImage::from_raw(figure.width, figure.height, figure.pixels).context("A picture is cut short")?;
    if let Some((face, [left, top, width, height])) = face {
        let face = face.decode()?;
        let face = RgbaImage::from_raw(face.width, face.height, face.pixels).context("A picture is cut short")?;
        let (wide, high) = (width.round().max(1.) as u32, height.round().max(1.) as u32);
        ensure!(wide <= 8192 && high <= 8192, "The place of a face is out of range");
        let face = if face.dimensions() == (wide, high) { face } else { image::imageops::resize(&face, wide, high, image::imageops::Triangle) };
        for (x, y, pixel) in face.enumerate_pixels() {
            let (x, y) = (left.round() as i64 + i64::from(x), top.round() as i64 + i64::from(y));
            let Some(below) = u32::try_from(x).ok().zip(u32::try_from(y).ok()).and_then(|(x, y)| whole.get_pixel_mut_checked(x, y)) else { continue };
            let left = 255 - u32::from(pixel.0[3]);
            for (own, above) in below.0.iter_mut().zip(pixel.0) {
                *own = (u32::from(above) + (u32::from(*own) * left + 127) / 255).min(255) as u8;
            }
        }
    }
    Ok(straight(whole))
}

/// Writes [`compose`]d pictures.
pub fn export_picture(picture: &RgbaImage, target: &Path) -> Result<()> {
    finished(target, |file| Ok(picture.save_with_format(file, ImageFormat::Png)?))
}

enum Animation {
    Apng(Box<png::Writer<BufWriter<fs::File>>>),
    Webp(webp::Animation),
}

impl Animation {
    fn new(file: &Path, format: Format, (width, height): (u32, u32), count: u64, rate: u32) -> Result<Self> {
        if format == Format::Webp {
            return Ok(Self::Webp(webp::Animation::new(file, width, height, rate)?));
        }
        let mut encoder = png::Encoder::new(BufWriter::new(fs::File::create(file)?), width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Balanced);
        encoder.set_animated(count as u32, 0)?;
        encoder.set_frame_delay(1, rate as u16)?;
        encoder.set_blend_op(png::BlendOp::Source)?;
        Ok(Self::Apng(Box::new(encoder.write_header()?)))
    }

    fn add(&mut self, picture: &RgbaImage, at: u64) -> Result<()> {
        match self {
            Self::Apng(writer) => Ok(writer.write_image_data(picture.as_raw())?),
            Self::Webp(writer) => writer.add(picture, at),
        }
    }

    fn finish(self, count: u64) -> Result<()> {
        match self {
            Self::Apng(writer) => Ok(writer.finish()?),
            Self::Webp(writer) => writer.finish(count),
        }
    }
}

/// Animated WebP. Frames are handed over one by one and only what they change is kept.
mod webp {
    use std::{fs, mem::MaybeUninit, ptr};

    use image::RgbaImage;
    use libwebp_sys::*;

    use crate::prelude::*;

    const QUALITY: f32 = 90.;

    pub struct Animation {
        file: PathBuf,
        encoder: *mut WebPAnimEncoder,
        config: WebPConfig,
        rate: u32,
    }

    impl Animation {
        pub fn new(file: &Path, width: u32, height: u32, rate: u32) -> Result<Self> {
            let unavailable = |()| crate::error::anyhow!("WebP is not available");
            let mut config = WebPConfig::new().map_err(unavailable)?;
            (config.quality, config.alpha_quality, config.method, config.thread_level) = (QUALITY, 95, 2, 1);
            let version = WEBP_MUX_ABI_VERSION as i32;
            let mut options = MaybeUninit::<WebPAnimEncoderOptions>::uninit();
            let encoder = unsafe {
                ensure!(WebPAnimEncoderOptionsInitInternal(options.as_mut_ptr(), version) != 0, "WebP is not available");
                let mut options = options.assume_init();
                options.allow_mixed = 1;
                WebPAnimEncoderNewInternal(width as i32, height as i32, &options, version)
            };
            ensure!(!encoder.is_null(), "A WebP animation of this size cannot be written");
            Ok(Self { file: file.to_owned(), encoder, config, rate })
        }

        fn moment(&self, at: u64) -> i32 {
            (at * 1000 / u64::from(self.rate)) as i32
        }

        pub fn add(&mut self, picture: &RgbaImage, at: u64) -> Result<()> {
            let moment = self.moment(at);
            let mut own = WebPPicture::new().map_err(|()| crate::error::anyhow!("WebP is not available"))?;
            unsafe {
                (own.use_argb, own.width, own.height) = (1, picture.width() as i32, picture.height() as i32);
                let taken = WebPPictureImportRGBA(&mut own, picture.as_raw().as_ptr(), picture.width() as i32 * 4) != 0
                    && WebPAnimEncoderAdd(self.encoder, &mut own, moment, &self.config) != 0;
                WebPPictureFree(&mut own);
                ensure!(taken, "A frame of a WebP animation could not be written");
            }
            Ok(())
        }

        pub fn finish(self, count: u64) -> Result<()> {
            let end = self.moment(count);
            unsafe {
                let ended = WebPAnimEncoderAdd(self.encoder, ptr::null_mut(), end, ptr::null()) != 0;
                let mut data = WebPData { bytes: ptr::null(), size: 0 };
                let assembled = ended && WebPAnimEncoderAssemble(self.encoder, &mut data) != 0 && !data.bytes.is_null();
                ensure!(assembled, "A WebP animation could not be written");
                let written = fs::write(&self.file, std::slice::from_raw_parts(data.bytes, data.size));
                WebPFree(data.bytes.cast_mut().cast());
                Ok(written?)
            }
        }
    }

    impl Drop for Animation {
        fn drop(&mut self) {
            unsafe { WebPAnimEncoderDelete(self.encoder) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::arknights::view::spine::{AtlasFiles, ModelSettings};

    /// A square of one colour that moves across the picture within a second.
    fn moving(folder: &Path) -> Arc<ModelFiles> {
        let skeleton = json!({
            "skeleton": { "spine": "3.8.99" }, "bones": [{ "name": "root" }, { "name": "own", "parent": "root" }],
            "slots": [{ "name": "body", "bone": "own", "attachment": "a" }],
            "skins": [{ "name": "default", "attachments": { "body": { "a": { "width": 20, "height": 20 } } } }],
            "animations": { "Move": { "bones": { "own": { "translate": [{ "x": 0 }, { "time": 1, "x": 80 }] } } } }
        });
        fs::write(folder.join("own.json"), skeleton.to_string()).unwrap();
        fs::write(folder.join("own.atlas"), "page.png\nsize: 4,4\na\nbounds: 0,0,4,4\n").unwrap();
        RgbaImage::from_pixel(4, 4, image::Rgba([0, 200, 0, 255])).save(folder.join("page.png")).unwrap();
        let page = Page { path: folder.join("page.png"), is_page: true, ..Default::default() };
        let atlases = vec![AtlasFiles { file: folder.join("own.atlas"), pages: vec![page] }];
        Arc::new(ModelFiles { skeleton: folder.join("own.json"), atlases, role: None, settings: ModelSettings::default() })
    }

    #[test]
    fn a_moment_and_an_animation_are_written_with_a_transparent_ground() {
        let folder = tempfile::tempdir().unwrap();
        let own = ModelExport {
            files: moving(folder.path()),
            pages: None,
            skin: None,
            animation: Some("Move".into()),
            time: 0.5,
            hidden: Vec::new(),
            world: Bounds { x: -10., y: -10., width: 100., height: 20. },
            size: (100, 20),
            rate: 10,
            speed: 1.,
            background: None,
            format: Format::Png,
        };
        let cancel = CancelToken::new();
        let write = |own: &ModelExport, name: &str| {
            let file = folder.path().join(name);
            let counted = std::cell::Cell::new(0);
            export(own, &file, &|done, _| counted.set(done), &cancel).unwrap();
            (file, counted.get())
        };
        let (still, _) = write(&own, "a.png");
        let still = image::open(still).unwrap().into_rgba8();
        assert_eq!((still.get_pixel(50, 10).0, still.get_pixel(10, 10).0[3]), ([0, 200, 0, 255], 0));
        let (file, frames) = write(&ModelExport { format: Format::Apng, background: Some([10, 20, 30]), ..own.clone() }, "b.png");
        assert_eq!(frames, 10);
        let mut reader = png::Decoder::new(std::io::BufReader::new(fs::File::open(file).unwrap())).read_info().unwrap();
        assert_eq!(reader.info().animation_control().unwrap().num_frames, 10);
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        for _ in 0..6 {
            reader.next_frame(&mut pixels).unwrap();
        }
        // The sixth frame is the moment half way.
        assert_eq!((&pixels[(1000 + 50) * 4..][..4], &pixels[(1000 + 10) * 4..][..4]), (&[0, 200, 0, 255][..], &[10, 20, 30, 255][..]));
        let (file, frames) = write(&ModelExport { format: Format::Webp, speed: 2., ..own }, "c.webp");
        assert_eq!(frames, 5);
        let bytes = fs::read(file).unwrap();
        assert!(bytes.starts_with(b"RIFF") && bytes.windows(4).filter(|name| *name == b"ANMF").count() == 5);
        assert!(!folder.path().join("c.webp.part").exists());
    }
}
