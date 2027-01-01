//! A Spine model that moves.

use std::{
    cell::{Ref, RefCell, RefMut},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::Instant,
};

use qaqr_core::{
    api::arknights_preview::Role,
    error::Result,
    games::arknights::view::spine::{
        Blend as From, Bounds as World, DrawKind, Geometry, ModelFiles, SpineModel, SpinePlayer, Vertex,
    },
    task,
};
use qaqr_ui::{
    gpu::sprites::{Blend, Moved, SpriteFrame, SpriteTexture, SpriteVertex, SpriteView, Sprites, WHOLE, sprite_view},
    prelude::*,
    viewer::ViewTransform,
};

use super::{
    clock::{LONGEST_STEP, Playing, SharedClock},
    texture::Sheet,
};

/// The whole window, of which other things cover the top and the bottom.
#[derive(Clone, Copy)]
pub(crate) struct Room {
    pub size: Size<Pixels>,
    pub top: Pixels,
    pub bottom: Pixels,
}

impl Room {
    /// Adds what is covered to a frame, so that a figure stands between.
    fn around(self, [left, low, width, height]: [f32; 4]) -> [f32; 4] {
        let covered = f32::from(self.top + self.bottom);
        let free = (f32::from(self.size.height) - covered).max(1.);
        let scale = (f32::from(self.size.width) / width.max(1.)).min(free / height.max(1.));
        [left, low - f32::from(self.bottom) / scale, width, height + covered / scale]
    }
}

/// A model that was read, with its first frame posed and its pages on the card.
pub(crate) struct Prepared {
    player: SpinePlayer,
    files: Arc<ModelFiles>,
    pub sheets: Vec<Sheet>,
    frame: SpriteFrame,
}

impl Prepared {
    /// Reads a model on a worker.
    pub fn read(files: Arc<ModelFiles>, bundle: &str) -> Result<Box<Self>> {
        Self::dressed(files, bundle, None)
    }

    pub fn dressed(files: Arc<ModelFiles>, bundle: &str, skin: Option<&str>) -> Result<Box<Self>> {
        let model = match skin {
            Some(skin) => SpineModel::dressed(&files, Some(skin))?,
            None => SpineModel::open(&files)?,
        };
        // Each atlas names its own pages, and the model lists them one after the other.
        let atlases: Vec<&PathBuf> = files.atlases.iter().flat_map(|atlas| atlas.pages.iter().map(|_| &atlas.file)).collect();
        let sheets = model.pages.iter().enumerate().map(|(at, page)| {
            Sheet::new(page.clone(), bundle, atlases.get(at).map(|file| file.as_path()))
        });
        let sheets = sheets.collect::<Result<Vec<_>>>()?;
        let mut player = SpinePlayer::new(model);
        let mut frame = SpriteFrame::default();
        fill(&mut frame, player.frame());
        // Only pages of the present pose have to be there. Others come when they are drawn.
        let mut used: Vec<usize> = player.frame().draws.iter().filter_map(|draw| match draw.kind {
            DrawKind::Triangles { page, .. } => Some(page),
            _ => None,
        }).collect();
        used.sort_unstable();
        used.dedup();
        let prepare = used.iter().filter_map(|at| sheets.get(*at)).map(|sheet| || sheet.texture.prepare()).collect();
        task::parallel::<Result<()>, _>(prepare, 4).into_iter().collect::<Result<()>>()?;
        Ok(Box::new(Self { player, files, sheets, frame }))
    }
}

/// Two models of a comparison go through their animations at the same pace, whatever their
/// length.
pub(crate) struct Phase {
    /// From 0 to 1.
    pub at: f64,
    pub playing: Playing,
    pub speed: f64,
    /// The longer one of both animations, in seconds.
    pub length: f64,
    drawn: Option<Instant>,
}

impl Default for Phase {
    fn default() -> Self {
        Self { at: 0., playing: Playing::No, speed: 1., length: 0., drawn: None }
    }
}

impl Phase {
    fn step(&mut self, now: Instant) {
        let passed = self.drawn.replace(now).map_or(0., |before| (now - before).as_secs_f64());
        if self.playing == Playing::Yes && self.length > 0. {
            self.at = (self.at + passed.min(LONGEST_STEP) * self.speed / self.length) % 1.;
        }
    }

    pub fn toggle(&mut self) {
        self.playing = if self.playing == Playing::Yes { Playing::No } else { Playing::Yes };
        self.drawn = None;
    }
}

/// Who says which moment a model shows.
#[derive(Clone)]
pub(crate) enum Timing {
    Shared(SharedClock, EntityId),
    Phase(Rc<RefCell<Phase>>),
}

/// The moving part of a model. The window asks it for each frame, without drawing any view.
struct Live {
    player: SpinePlayer,
    timing: Timing,
    /// Which choice of an animation it has followed.
    followed: usize,
    drawn: Option<Instant>,
    /// Something other than the time changed.
    is_stale: bool,
    bones: Option<Sprites>,
    /// The width of a bone in units of the model.
    line: f32,
}

impl Live {
    fn step(&mut self, frame: &mut SpriteFrame, now: Instant) -> Moved {
        let passed = self.drawn.replace(now).map_or(0., |before| (now - before).as_secs_f64()).min(LONGEST_STEP);
        let mut changed = std::mem::take(&mut self.is_stale);
        let before = self.player.time();
        match &self.timing {
            Timing::Shared(clock, figure) => {
                let (speed, playing) = (clock.read().speed, clock.read().playing);
                if clock.read().chosen != self.followed {
                    let clock = clock.read();
                    self.followed = clock.chosen;
                    if let Some(name) = clock.animation.as_ref().filter(|name| self.player.has_animation(name)) {
                        if playing == Playing::Yes {
                            self.player.change_animation(name, clock.repeats);
                        } else {
                            self.player.set_animation(name);
                        }
                        changed = true;
                    }
                }
                // The game may play a model faster or slower than it was made.
                let own = self.player.model().settings.speed();
                let passed = if playing == Playing::Yes { passed * speed } else { 0. };
                let time = clock.moment(*figure, self.player.duration() / own, now) * own;
                let was_mixing = self.player.is_mixing();
                self.player.pass(time, passed * own);
                changed |= was_mixing;
            }
            Timing::Phase(phase) => {
                phase.borrow_mut().step(now);
                let time = phase.borrow().at * self.player.duration();
                self.player.seek(time);
            }
        }
        if !changed && self.player.time() == before {
            return Moved::No;
        }
        frame.clear();
        fill(frame, self.player.frame());
        if let Some(bones) = &self.bones {
            let (player, line) = (&self.player, self.line);
            bones.update(|frame| draw_bones(frame, player, line));
        }
        Moved::Yes
    }
}

pub(crate) struct Model {
    live: Rc<RefCell<Live>>,
    sprites: Sprites,
    bones: Sprites,
    pub sheets: Vec<Sheet>,
    pub files: Arc<ModelFiles>,
    /// Pieces of it come from the game because the Mod has none.
    pub borrowed: bool,
    pub animation_names: Arc<[SharedString]>,
    pub skins: Arc<[SharedString]>,
    /// The shape of the animation that was shown first. What is around the model keeps to it.
    pub shape: Size<Pixels>,
}

fn corner(vertex: &Vertex) -> SpriteVertex {
    // The canvas multiplies the colours with the alpha itself.
    if vertex.light == [1.; 4] && vertex.dark == [0.; 3] {
        return SpriteVertex { position: vertex.position, uv: vertex.uv, within: vertex.bounds, light: [255; 4], dark: [0, 0, 0, 255] };
    }
    let alpha = vertex.light[3];
    let channel = |value: f32| if alpha > 0. { (value / alpha * 255.).round().clamp(0., 255.) as u8 } else { 0 };
    let [red, green, blue, _] = vertex.light;
    let [dark_red, dark_green, dark_blue] = vertex.dark;
    SpriteVertex {
        position: vertex.position,
        uv: vertex.uv,
        light: [channel(red), channel(green), channel(blue), (alpha * 255.).round().clamp(0., 255.) as u8],
        dark: [channel(dark_red), channel(dark_green), channel(dark_blue), 255],
        within: vertex.bounds,
    }
}

/// Spine batches already refer to the same vertex buffer, including the stencil fans.
fn fill(frame: &mut SpriteFrame, geometry: &Geometry) {
    frame.vertices.extend(geometry.vertices.iter().map(corner));
    for draw in &geometry.draws {
        frame.indices.extend_from_slice(&geometry.indices[draw.indices.start as usize..draw.indices.end as usize]);
        match draw.kind {
            DrawKind::Triangles { page, blend } => frame.finish(page, match blend {
                From::Normal => Blend::Normal,
                From::Additive => Blend::Additive,
                From::Multiply => Blend::Multiply,
                From::Screen => Blend::Screen,
            }),
            DrawKind::ClipStart => frame.finish_clip(),
            DrawKind::ClipEnd => frame.clip_end(),
        }
    }
}

/// Each bone as a thin wedge from its joint to its tip, and a dot for one without a length.
fn draw_bones(frame: &mut SpriteFrame, player: &SpinePlayer, line: f32) {
    const BONE: [u8; 4] = [255, 196, 61, 220];
    const JOINT: [u8; 4] = [255, 92, 61, 255];
    for [[x, y], [tip_x, tip_y]] in player.bones() {
        let (dx, dy) = (tip_x - x, tip_y - y);
        let reach = dx.hypot(dy);
        if reach > line {
            let (side_x, side_y) = (-dy / reach * line, dx / reach * line);
            let corner = |x: f32, y: f32| SpriteVertex { position: [x, y], light: BONE, ..Default::default() };
            frame.triangles(&[corner(x + side_x, y + side_y), corner(tip_x, tip_y), corner(x - side_x, y - side_y)], [0, 1, 2]);
        }
        frame.quad([x - line, y - line, x + line, y + line], WHOLE, JOINT);
    }
    frame.finish(0, Blend::Normal);
}

impl Model {
    pub fn new(prepared: Box<Prepared>, borrowed: bool, timing: Timing) -> Self {
        let Prepared { player, files, sheets, frame } = *prepared;
        let sprites = Sprites::new(sheets.iter().map(|sheet| sheet.shown().clone()).collect());
        sprites.update(|first| *first = frame);
        let animation_names = player.animations().iter().map(|own| SharedString::from(own.name.clone())).collect();
        let skins = player.model().skins().map(|name| SharedString::from(name.to_owned())).collect();
        let live = Live { player, timing, followed: 0, drawn: None, is_stale: false, bones: None, line: 1. };
        let live = Rc::new(RefCell::new(live));
        let moving = live.clone();
        sprites.set_motion(Some(Box::new(move |frame, now| moving.borrow_mut().step(frame, now))));
        let bones = Sprites::new(vec![SpriteTexture::white()]);
        let mut this = Self { live, sprites, bones, sheets, files, borrowed, animation_names, skins, shape: Size::default() };
        this.shape = this.size(None);
        this
    }

    pub fn player(&self) -> Ref<'_, SpinePlayer> {
        Ref::map(self.live.borrow(), |live| &live.player)
    }

    /// For changes beside the time. The next frame shows them.
    pub fn player_mut(&mut self) -> RefMut<'_, SpinePlayer> {
        let mut live = self.live.borrow_mut();
        live.is_stale = true;
        RefMut::map(live, |live| &mut live.player)
    }

    pub fn missing(&self) -> usize {
        self.player().model().missing_regions()
    }

    pub fn has_time(&self) -> bool {
        self.player().duration() > 0.
    }

    /// A moving illustration, not a chibi.
    pub fn is_illustration(&self) -> bool {
        !self.player().model().role.is_none_or(Role::is_chibi)
    }

    /// Takes over the moment and the look of another reading of the same model.
    pub fn go_on_from(&mut self, other: &Model) {
        let before = other.player();
        let name = before.animation().map(|own| own.name.clone());
        let hidden: Vec<usize> = before.slots().enumerate().filter(|(_, slot)| slot.is_hidden).map(|(at, _)| at).collect();
        let mut live = self.live.borrow_mut();
        if let Some(name) = name.filter(|name| live.player.has_animation(name)) {
            live.player.set_animation(&name);
        }
        live.player.seek(before.time());
        hidden.into_iter().for_each(|slot| live.player.hide_slot(slot, true));
        (live.followed, live.is_stale) = (other.live.borrow().followed, true);
        drop(live);
        self.shape = other.shape;
        for (own, other) in self.sheets.iter_mut().zip(&other.sheets).filter(|(own, other)| own.page == other.page) {
            own.enlarged = other.enlarged.clone();
        }
        self.show_sheets();
        self.set_bones(other.has_bones());
    }

    /// Draws with the enlarged pages where they are there.
    pub fn show_sheets(&self) {
        for (at, sheet) in self.sheets.iter().enumerate() {
            self.sprites.set_texture(at, sheet.shown().clone());
        }
    }

    pub fn has_bones(&self) -> bool {
        self.live.borrow().bones.is_some()
    }

    pub fn set_bones(&mut self, on: bool) {
        let mut live = self.live.borrow_mut();
        live.bones = on.then(|| self.bones.clone());
        live.is_stale = true;
    }

    /// Shows what the clock says, for a canvas that stands still or is drawn anew.
    pub fn refresh(&self) {
        self.sprites.step();
    }

    /// The part of the model's world that is shown when nothing is zoomed.
    fn world(&self, room: Option<Room>) -> [f32; 4] {
        let player = self.player();
        let bounds = player.bounds();
        // Figures get some air around them. A moving picture fills the frame the game gives it.
        let is_figure = player.model().role.is_none_or(Role::is_chibi);
        let air = if is_figure { 0.06 } else { 0. };
        let (width, height) = (bounds.width * (1. + air), bounds.height * (1. + air));
        let (left, low) = (bounds.x - (width - bounds.width) / 2., bounds.y - (height - bounds.height) / 2.);
        let world = [left as f32, low as f32, width as f32, height as f32];
        match room {
            Some(room) if is_figure => room.around(world),
            _ => world,
        }
    }

    pub fn size(&self, room: Option<Room>) -> Size<Pixels> {
        let [_, _, width, height] = self.world(room);
        size(px(width.max(1.)), px(height.max(1.)))
    }

    /// What is seen in an area with this zoom.
    pub fn seen(&self, room: Option<Room>, view: ViewTransform, area: Size<Pixels>) -> World {
        let [left, low, width, height] = self.world(room).map(f64::from);
        let (wide, high) = (f64::from(f32::from(area.width)).max(1.), f64::from(f32::from(area.height)).max(1.));
        let scale = (wide / width.max(0.001)).min(high / height.max(0.001)) * f64::from(view.zoom);
        let (x, y) = (left + width / 2. - f64::from(f32::from(view.pan.x)) / scale, low + height / 2. + f64::from(f32::from(view.pan.y)) / scale);
        World { x: x - wide / scale / 2., y: y - high / scale / 2., width: wide / scale, height: high / scale }
    }

    /// Draws the model with a zoom, filling what it is put into. While it moves the window goes
    /// on by itself.
    pub fn drawing(&self, corner: Pixels, room: Option<Room>, moving: bool) -> impl FnOnce(ViewTransform) -> AnyElement + 'static {
        let (sprites, world, live) = (self.sprites.clone(), self.world(room), self.live.clone());
        let bones = self.has_bones().then(|| self.bones.clone());
        move |view| {
            live.borrow_mut().line = world[2].max(world[3]) * 0.0025 / view.zoom.max(0.1);
            let seen = SpriteView { world, up: true, view, corner, moving, ..Default::default() };
            let canvas = sprite_view(&sprites, seen);
            let bones = bones.map(|bones| {
                div().absolute().inset_0().child(sprite_view(&bones, SpriteView { moving: false, ..seen }))
            });
            div().size_full().relative().child(canvas).children(bones).into_any_element()
        }
    }

    pub fn sprites(&self) -> &Sprites {
        &self.sprites
    }
}
