//! Pictures on the graphics card, shared by everything that shows them.
//!
//! A picture is read and copied to the card on a worker. Nothing of it stays in the program's own
//! memory. All of them together keep to one [`budget`]; what was not drawn for longest goes first
//! and is read again when it is wanted, as after the loss of the device.

use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError, Weak},
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use gpui_kit::{App, EntityId};
use qaqr_core::task;
use windows::Win32::{
    Graphics::{
        Direct3D::{D3D_SRV_DIMENSION_TEXTURE2D, D3D11_SRV_DIMENSION_TEXTURE2D},
        Direct3D11::*,
        Dxgi::Common::*,
    },
    System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
};

/// What was drawn this recently is on the screen.
const SHOWN: Duration = Duration::from_millis(1500);

/// Pixels with premultiplied colours, red, green, blue and alpha of each from the top left on.
pub struct Pixels {
    pub size: [u32; 2],
    pub data: Vec<u8>,
}

/// What a texture is made of.
pub enum TextureData {
    Pixels(Pixels),
    /// BC7 as the game stores it: all levels one after the other, the lowest row first.
    Blocks {
        size: [u32; 2],
        levels: u32,
        data: Vec<u8>,
        /// The same with the alpha in its red channel, when that is kept apart.
        cover: Option<Vec<u8>>,
        /// The corner the picture takes. The rest repeats its edge.
        picture: [u32; 2],
        /// The colours are not multiplied with their alpha.
        is_straight: bool,
        /// The next level after those, for when it is drawn small.
        smaller: Pixels,
    },
}

pub type Loader = Arc<dyn Fn() -> Result<TextureData> + Send + Sync>;

/// A texture that is complete, as a shader needs it.
#[derive(Clone)]
pub(super) struct Ready {
    device: ID3D11Device,
    pub views: [Option<ID3D11ShaderResourceView>; 3],
    pub constants: Option<ID3D11Buffer>,
    bytes: usize,
}

#[derive(Default)]
enum State {
    /// Not read yet, or read and removed again.
    #[default]
    Absent,
    /// On its way, or read and waiting to learn of a device.
    Coming,
    Read(TextureData),
    Ready(Ready),
    Failed,
}

struct Shared {
    size: (u32, u32),
    loader: Mutex<Loader>,
    state: Mutex<State>,
    drawn: Mutex<Instant>,
}

/// A picture for a canvas. Copies are the same picture.
#[derive(Clone)]
pub struct SpriteTexture(Arc<Shared>);

#[derive(Default)]
struct Pool {
    all: Vec<Weak<Shared>>,
    /// Textures somebody may ask for again, by what they are made of.
    named: HashMap<String, Weak<Shared>>,
    device: Option<ID3D11Device>,
    waiting: Vec<EntityId>,
    wake: Option<async_channel::Sender<()>>,
}

static POOL: LazyLock<Mutex<Pool>> = LazyLock::new(Mutex::default);

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How much all pictures of previews may take on the card.
pub fn budget() -> usize {
    static BUDGET: LazyLock<usize> = LazyLock::new(|| {
        let mut memory = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        let whole = if unsafe { GlobalMemoryStatusEx(&mut memory) }.is_ok() { memory.ullTotalPhys } else { 8 << 30 };
        ((whole / 24) as usize).clamp(128 << 20, 512 << 20)
    });
    *BUDGET
}

/// Draws views again when a picture they wait for is there.
pub(crate) fn init(cx: &mut App) {
    let (wake, woken) = async_channel::bounded(1);
    lock(&POOL).wake = Some(wake);
    cx.spawn(async move |cx| {
        while woken.recv().await.is_ok() {
            let waiting = std::mem::take(&mut lock(&POOL).waiting);
            cx.update(|cx| waiting.into_iter().for_each(|view| cx.notify(view)));
        }
    })
    .detach();
}

/// What all pictures take on the card now.
pub fn in_use() -> usize {
    let mut pool = lock(&POOL);
    pool.all.retain(|own| own.strong_count() > 0);
    pool.all.iter().filter_map(Weak::upgrade).map(|own| own.bytes()).sum()
}

impl Shared {
    fn bytes(&self) -> usize {
        if let State::Ready(ready) = &*lock(&self.state) { ready.bytes } else { 0 }
    }
}

/// Makes room for a new picture, except for what is on the screen.
fn trim(keep: &Arc<Shared>) {
    let all: Vec<_> = {
        let mut pool = lock(&POOL);
        pool.all.retain(|own| own.strong_count() > 0);
        pool.named.retain(|_, own| own.strong_count() > 0);
        pool.all.iter().filter_map(Weak::upgrade).collect()
    };
    let mut total: usize = all.iter().map(|own| own.bytes()).sum();
    if total <= budget() {
        return;
    }
    let mut oldest: Vec<_> = all.iter().filter(|own| !Arc::ptr_eq(own, keep)).map(|own| (*lock(&own.drawn), own)).collect();
    oldest.sort_by_key(|(drawn, _)| *drawn);
    for (_, own) in oldest.into_iter().filter(|(drawn, _)| drawn.elapsed() > SHOWN) {
        if total <= budget() {
            break;
        }
        total -= own.bytes();
        let mut state = lock(&own.state);
        if matches!(*state, State::Ready(_)) {
            *state = State::Absent;
        }
    }
}

impl SpriteTexture {
    /// A picture that `loader` reads on a worker, now and whenever it is needed again. `size` is
    /// known before.
    pub fn new(size: (u32, u32), loader: Loader) -> Self {
        let shared = Arc::new(Shared {
            size,
            loader: Mutex::new(loader),
            state: Mutex::default(),
            drawn: Mutex::new(Instant::now()),
        });
        lock(&POOL).all.push(Arc::downgrade(&shared));
        Self(shared)
    }

    /// The picture of this name when there is one, otherwise a new one.
    pub fn named(name: &str, size: impl FnOnce() -> Result<(u32, u32)>, loader: Loader) -> Result<Self> {
        let known = lock(&POOL).named.get(name).and_then(Weak::upgrade);
        if let Some(known) = known {
            // The file may have moved since with its Mod.
            *lock(&known.loader) = loader;
            return Ok(Self(known));
        }
        let own = Self::new(size()?, loader);
        lock(&POOL).named.insert(name.to_owned(), Arc::downgrade(&own.0));
        Ok(own)
    }

    /// Pixels that are at hand. They stay in memory to be copied again.
    pub fn of_pixels(size: [u32; 2], data: Vec<u8>) -> Self {
        let data = Arc::new(data);
        Self::new(size.into(), Arc::new(move || Ok(TextureData::Pixels(Pixels { size, data: data.to_vec() }))))
    }

    pub fn white() -> Self {
        Self::of_pixels([1, 1], vec![255; 4])
    }

    pub fn size(&self) -> (u32, u32) {
        self.0.size
    }

    /// Reads the picture from somewhere else from now on. What is on the card stays.
    pub fn set_loader(&self, loader: Loader) {
        *lock(&self.0.loader) = loader;
    }

    /// Reads the picture and copies it to the card, on the calling worker. Before anything was
    /// drawn there is no device; then the copy is made when it is drawn.
    pub fn prepare(&self) -> Result<()> {
        {
            let mut state = lock(&self.0.state);
            if matches!(*state, State::Ready(_) | State::Coming | State::Read(_)) {
                return Ok(());
            }
            *state = State::Coming;
        }
        self.load(None)
    }

    fn load(&self, data: Option<TextureData>) -> Result<()> {
        let loader = lock(&self.0.loader).clone();
        let made = data.map_or_else(|| loader(), Ok).and_then(|data| {
            let device = lock(&POOL).device.clone();
            Ok(match device {
                Some(device) => State::Ready(upload(&device, &data)?),
                None => State::Read(data),
            })
        });
        let (state, result) = match made {
            Ok(state) => (state, Ok(())),
            Err(error) => (State::Failed, Err(error)),
        };
        *lock(&self.0.state) = state;
        *lock(&self.0.drawn) = Instant::now();
        trim(&self.0);
        if let Some(wake) = &lock(&POOL).wake {
            let _ = wake.try_send(());
        }
        result
    }

    /// Whether the picture can be drawn at once. If not it is on its way, and `view` is drawn again when it is there.
    pub fn wait(&self, view: EntityId) -> bool {
        let is_there = match &*lock(&self.0.state) {
            State::Ready(_) | State::Failed | State::Read(_) => return true,
            State::Coming => true,
            State::Absent => false,
        };
        let mut pool = lock(&POOL);
        if !pool.waiting.contains(&view) {
            pool.waiting.push(view);
        }
        drop(pool);
        if !is_there {
            self.fetch(None);
        }
        false
    }

    fn fetch(&self, data: Option<TextureData>) {
        *lock(&self.0.state) = State::Coming;
        let own = self.clone();
        task::detach("preview-texture", move || {
            if let Err(error) = own.load(data) {
                log::warn!("picture of a preview: {error:#}");
            }
        });
    }

    /// The texture for the device a frame is drawn with, when it is there.
    pub(super) fn ready(&self, device: &ID3D11Device) -> Option<Ready> {
        *lock(&self.0.drawn) = Instant::now();
        {
            let mut pool = lock(&POOL);
            if pool.device.as_ref() != Some(device) {
                pool.device = Some(device.clone());
            }
        }
        let mut state = lock(&self.0.state);
        match &mut *state {
            State::Ready(ready) if ready.device == *device => return Some(ready.clone()),
            State::Coming | State::Failed => return None,
            _ => {}
        }
        let read = match std::mem::take(&mut *state) {
            State::Read(data) => Some(data),
            _ => None,
        };
        drop(state);
        self.fetch(read);
        None
    }

    /// The same at once, for drawing without a window.
    pub(super) fn ready_now(&self, device: &ID3D11Device) -> Result<Ready> {
        let loader = lock(&self.0.loader).clone();
        upload(device, &loader()?)
    }
}

#[derive(Clone, Copy)]
#[repr(C)]
struct Constants {
    /// The share of the texture the picture takes.
    part: [f32; 2],
    size: [f32; 2],
    /// How many levels the first texture has; what is smaller is in the second.
    levels: f32,
    /// The first row is the lowest.
    upside_down: f32,
    straight: f32,
    /// The alpha is in the red channel of the third texture.
    covered: f32,
}

fn halved([width, height]: [u32; 2], data: &[u8]) -> Pixels {
    let size = [(width / 2).max(1), (height / 2).max(1)];
    let pitch = width as usize * 4;
    let mut small = vec![0; size[0] as usize * size[1] as usize * 4];
    for (y, line) in small.chunks_exact_mut(size[0] as usize * 4).enumerate() {
        let row = |y: usize| &data[y.min(height as usize - 1) * pitch..][..pitch];
        let (above, below) = (row(y * 2), row(y * 2 + 1));
        for (x, pixel) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (left, right) = (x * 8, (x * 2 + 1).min(width as usize - 1) * 4);
            for (at, channel) in pixel.iter_mut().enumerate() {
                let sum = [above[left + at], above[right + at], below[left + at], below[right + at]];
                *channel = (sum.iter().map(|value| u32::from(*value)).sum::<u32>().div_ceil(4)).min(255) as u8;
            }
        }
    }
    Pixels { size, data: small }
}

/// Makes a texture with all levels, or the given ones. Devices may be used by several threads at once for this.
fn texture(
    device: &ID3D11Device,
    format: DXGI_FORMAT,
    [width, height]: [u32; 2],
    levels: &[(&[u8], u32)],
) -> Result<ID3D11ShaderResourceView> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: levels.len() as u32,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        ..Default::default()
    };
    let data: Vec<_> = levels
        .iter()
        .map(|(data, pitch)| D3D11_SUBRESOURCE_DATA { pSysMem: data.as_ptr().cast(), SysMemPitch: *pitch, SysMemSlicePitch: 0 })
        .collect();
    let view = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: format,
        ViewDimension: D3D_SRV_DIMENSION_TEXTURE2D,
        Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
            Texture2D: D3D11_TEX2D_SRV { MostDetailedMip: 0, MipLevels: u32::MAX },
        },
    };
    debug_assert_eq!(D3D_SRV_DIMENSION_TEXTURE2D, D3D11_SRV_DIMENSION_TEXTURE2D);
    unsafe {
        let (mut texture, mut resource) = (None, None);
        device.CreateTexture2D(&desc, Some(data.as_ptr()), Some(&mut texture))?;
        device.CreateShaderResourceView(&texture.context("texture missing")?, Some(&view), Some(&mut resource))?;
        resource.context("texture view missing")
    }
}

/// Copies pixels with every smaller level.
fn upload_pixels(device: &ID3D11Device, pixels: &Pixels) -> Result<(ID3D11ShaderResourceView, usize)> {
    let mut smaller: Vec<Pixels> = Vec::new();
    loop {
        let (size, data) = smaller.last().map_or((pixels.size, &pixels.data), |last| (last.size, &last.data));
        if size == [1, 1] {
            break;
        }
        let next = halved(size, data);
        smaller.push(next);
    }
    let levels: Vec<_> = std::iter::once(pixels).chain(&smaller).map(|level| (level.data.as_slice(), level.size[0] * 4)).collect();
    let bytes = levels.iter().map(|(data, _)| data.len()).sum();
    Ok((texture(device, DXGI_FORMAT_R8G8B8A8_UNORM, pixels.size, &levels)?, bytes))
}

fn upload(device: &ID3D11Device, data: &TextureData) -> Result<Ready> {
    let (views, bytes, constants) = match data {
        TextureData::Pixels(pixels) => {
            anyhow::ensure!(
                pixels.size.iter().all(|side| (1..=16384).contains(side))
                    && pixels.data.len() == pixels.size[0] as usize * pixels.size[1] as usize * 4,
                "a picture is cut short"
            );
            let (view, bytes) = upload_pixels(device, pixels)?;
            let size = pixels.size.map(|side| side as f32);
            ([Some(view), None, None], bytes, Constants { part: [1.; 2], size, levels: 32., upside_down: 0., straight: 0., covered: 0. })
        }
        TextureData::Blocks { size, levels, data, cover, picture, is_straight, smaller } => {
            let blocks = |mut rest: &[u8]| {
                let mut own = Vec::new();
                for level in 0..*levels {
                    let [across, down] = size.map(|side| (side >> level).max(1).div_ceil(4));
                    let level = rest.split_off(..(across * down * 16) as usize).context("a texture is cut short")?;
                    own.push((level, across * 16));
                }
                texture(device, DXGI_FORMAT_BC7_UNORM, *size, &own)
            };
            let view = blocks(data)?;
            let cover = cover.as_deref().map(|cover| Ok::<_, anyhow::Error>((blocks(cover)?, cover.len()))).transpose()?;
            let (cover, cover_bytes) = cover.map_or((None, 0), |(view, bytes)| (Some(view), bytes));
            let (small, bytes) = upload_pixels(device, smaller)?;
            let part = [0, 1].map(|axis| picture[axis] as f32 / size[axis] as f32);
            let constants = Constants {
                part,
                size: picture.map(|side| side as f32),
                levels: *levels as f32,
                upside_down: 1.,
                straight: f32::from(u8::from(*is_straight)),
                covered: f32::from(u8::from(cover.is_some())),
            };
            ([Some(view), Some(small), cover], data.len() + cover_bytes + bytes, constants)
        }
    };
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: size_of::<Constants>() as u32,
        Usage: D3D11_USAGE_IMMUTABLE,
        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
        ..Default::default()
    };
    let first = D3D11_SUBRESOURCE_DATA { pSysMem: (&raw const constants).cast(), ..Default::default() };
    let mut buffer = None;
    unsafe { device.CreateBuffer(&desc, Some(&first), Some(&mut buffer))? };
    Ok(Ready { device: device.clone(), views, constants: buffer, bytes })
}
