//! A model on a stage: which animation plays, where it is, what the camera frames.

use std::{ops::Range, sync::{Arc, OnceLock}};

use super::{
    atlas::AtlasFile,
    data::{Blend, Shape, SkeletonData},
    file,
    mixing::Track,
    pages::Page,
    skeleton::Skeleton,
    source::{ModelFiles, ModelSettings},
};
use crate::{games::arknights::preview::Role, prelude::*};

/// Moments of an animation the framing looks at.
const FRAMED_MOMENTS: usize = 8;

/// A model that was read. Shared by everything that shows it.
pub struct SpineModel {
    pub pages: Vec<Page>,
    pub role: Option<Role>,
    pub settings: ModelSettings,
    files: ModelFiles,
    data: Arc<SkeletonData>,
    /// Framing an animation samples the pose eight times. The result belongs to the model, not the player.
    frames: Vec<OnceLock<Bounds>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AnimationInfo {
    pub name: String,
    /// In seconds; 0 for a pose.
    pub duration: f64,
    /// When it tells the game something, and what.
    pub events: Vec<(f64, String)>,
}

/// A rectangle in the units of the model. The y axis points up.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Bounds {
    /// The smallest rectangle around both.
    pub fn union(self, other: Self) -> Self {
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        let right = (self.x + self.width).max(other.x + other.width);
        let top = (self.y + self.height).max(other.y + other.height);
        Self { x, y, width: right - x, height: top - y }
    }
}

/// The point of the model at the centre of the stage, and pixels for one unit of the model.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Camera {
    pub x: f64,
    pub y: f64,
    pub zoom: f64,
}

/// A slot for whoever looks into a model.
#[derive(Clone, Debug, PartialEq)]
pub struct SlotInfo {
    pub name: String,
    /// What it shows now has a picture.
    pub is_shown: bool,
    /// The user does not want to see it.
    pub is_hidden: bool,
}

/// One corner of a triangle, laid out for a vertex buffer.
///
/// With `texel` the premultiplied colour of the page at `uv`, the colour of a pixel is
/// `(texel.a − texel.rgb) · dark + texel.rgb · light.rgb` with the alpha `texel.a · light.a`.
///
/// Sample at `uv` kept half a texel inside `bounds`, with the mipmap level of the free `uv`, and
/// leave the pixel out when that moved it by more than one texel. Sheets of small figures are
/// packed so tightly that a filter would reach into the neighbour.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vertex {
    pub position: [f32; 2],
    pub uv: [f32; 2],
    /// Premultiplied.
    pub light: [f32; 4],
    pub dark: [f32; 3],
    /// Left, top, right and bottom of the region in the page.
    pub bounds: [f32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawKind {
    Triangles { page: usize, blend: Blend },
    /// The outline of a clip as a fan of triangles, without colour. Clear the stencil buffer and
    /// invert it under each of them: inside the outline it is hit an odd number of times. What
    /// follows is drawn only where the stencil is set.
    ClipStart,
    ClipEnd,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Draw {
    pub kind: DrawKind,
    /// Into the indexes of the geometry.
    pub indices: Range<u32>,
}

/// Everything of one frame, from back to front.
#[derive(Default)]
pub struct Geometry {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub draws: Vec<Draw>,
}

impl Geometry {
    fn clear(&mut self) {
        self.vertices.clear();
        self.indices.clear();
        self.draws.clear();
    }

    /// Adds triangles to the last draw when it is of the same kind.
    fn push(&mut self, kind: DrawKind, vertices: impl Iterator<Item = Vertex>, triangles: impl Iterator<Item = u32>) {
        let base = self.vertices.len() as u32;
        self.vertices.extend(vertices);
        let from = self.indices.len() as u32;
        self.indices.extend(triangles.map(|at| base + at));
        let to = self.indices.len() as u32;
        match self.draws.last_mut() {
            Some(last) if last.kind == kind && matches!(kind, DrawKind::Triangles { .. }) => last.indices.end = to,
            _ => self.draws.push(Draw { kind, indices: from..to }),
        }
    }
}

impl SpineModel {
    /// Reads the skeleton and the atlases. Pictures are measured only where the atlas does not
    /// say how large they are.
    pub fn open(files: &ModelFiles) -> Result<Arc<Self>> {
        Self::dressed(files, files.settings.skin.as_deref())
    }

    /// The same in another skin than the default one.
    pub fn dressed(files: &ModelFiles, skin: Option<&str>) -> Result<Arc<Self>> {
        let read = |path: &Path| std::fs::read(path).with_context(|| path.display().to_string());
        let skeleton = file::read(&read(&files.skeleton)?).with_context(|| files.skeleton.display().to_string())?;
        let (mut atlas, mut pages) = (AtlasFile::default(), Vec::new());
        for own in &files.atlases {
            let first = atlas.pages.len();
            atlas.read(&read(&own.file)?).with_context(|| own.file.display().to_string())?;
            let count = atlas.pages.len() - first;
            ensure!(own.pages.len() >= count, "An atlas has more pages than there are pictures");
            pages.extend_from_slice(&own.pages[..count]);
        }
        let sizes = pages.iter().zip(&atlas.pages);
        let sizes = sizes.map(|(page, own)| if own.width > 0. { Ok((0, 0)) } else { page.size() });
        let sizes = sizes.collect::<Result<Vec<_>>>()?;
        let data = Arc::new(SkeletonData::new(skeleton, atlas, &sizes, files.role, skin)?);
        let frames = (0..=data.animations.len()).map(|_| OnceLock::new()).collect();
        Ok(Arc::new(Self { pages, role: files.role, settings: files.settings.clone(), files: files.clone(), data, frames }))
    }

    /// Reads the model again in another of its [`skins`](Self::skins).
    pub fn change_skin(&self, skin: &str) -> Result<Arc<Self>> {
        Self::dressed(&self.files, Some(skin))
    }

    pub(super) fn data(&self) -> &SkeletonData {
        &self.data
    }

    /// Pictures the model names and its atlas does not have.
    pub fn missing_regions(&self) -> usize {
        self.data.missing_regions.len()
    }

    pub fn skins(&self) -> impl ExactSizeIterator<Item = &str> {
        self.data.skins.iter().map(|skin| skin.name.as_str())
    }

    /// The one that is worn.
    pub fn skin(&self) -> Option<usize> {
        self.data.skin
    }
}

/// The order animations are listed in and the one a player opens with. The pose comes first in
/// the list; the player opens with something that moves.
pub(super) fn animation_choices(animations: &[AnimationInfo], role: Option<Role>) -> (Vec<usize>, Option<usize>) {
    let named = |name: &str| animations.iter().position(|animation| animation.name.eq_ignore_ascii_case(name));
    let chibi = role.is_some_and(Role::is_chibi);
    let preferred: &[&str] = match role {
        Some(Role::Build) => &["relax", "default"],
        _ if chibi => &["idle", "default"],
        _ => &["idle", "default", "relax", "loop"],
    };
    let pose = if chibi { named("default") } else { None };
    let others = (0..animations.len()).filter(|at| Some(*at) != pose);
    let choices: Vec<usize> = preferred.iter().filter_map(|name| named(name)).collect();
    let moving = choices.iter().copied().find(|at| animations[*at].duration > 0.);
    let initial = moving.or(choices.first().copied()).or((!animations.is_empty()).then_some(0));
    (pose.into_iter().chain(others).collect(), initial)
}

/// Shows one model at any moment of its animations. Each window has its own.
pub struct SpinePlayer {
    model: Arc<SpineModel>,
    skeleton: Skeleton,
    /// Indexes of the model's animations in the order they are listed.
    order: Vec<usize>,
    animations: Vec<AnimationInfo>,
    /// The place of the current one in `animations`.
    animation: Option<usize>,
    time: f64,
    track: Track,
    bounds: Bounds,
    geometry: Geometry,
    /// The geometry shows this moment.
    drawn: Option<(Option<usize>, f64)>,
    outline: Vec<f32>,
    hidden: Vec<bool>,
}

impl SpinePlayer {
    pub fn new(model: Arc<SpineModel>) -> Self {
        let own: Vec<AnimationInfo> = model
            .data
            .animations
            .iter()
            .map(|own| AnimationInfo { name: own.name.clone(), duration: own.duration, events: own.events.clone() })
            .collect();
        let (order, initial) = animation_choices(&own, model.role);
        let mut player = Self {
            skeleton: Skeleton::new(model.data.clone()),
            animations: order.iter().map(|at| own[*at].clone()).collect(),
            animation: None,
            order,
            time: 0.,
            track: Track::default(),
            bounds: Bounds::default(),
            geometry: Geometry::default(),
            drawn: None,
            outline: Vec::new(),
            hidden: vec![false; model.data.slots.len()],
            model,
        };
        player.play(initial.and_then(|initial| player.order.iter().position(|at| *at == initial)));
        player
    }

    pub fn model(&self) -> &Arc<SpineModel> {
        &self.model
    }

    pub fn animations(&self) -> &[AnimationInfo] {
        &self.animations
    }

    pub fn animation(&self) -> Option<&AnimationInfo> {
        self.animation.map(|at| &self.animations[at])
    }

    pub fn has_animation(&self, name: &str) -> bool {
        self.animations.iter().any(|own| own.name == name)
    }

    /// Starts an animation and frames it. An unknown name shows the model as it was built.
    pub fn set_animation(&mut self, name: &str) {
        self.play(self.animations.iter().position(|animation| animation.name == name));
    }

    /// Goes over to an animation in the time the game takes for it. `repeats` tells whether the
    /// present one begins again while it is on its way out.
    pub fn change_animation(&mut self, name: &str, repeats: bool) {
        let from = self.animation.map(|at| (self.order[at], self.time, repeats));
        let before = self.animation().map(|own| own.name.clone()).unwrap_or_default();
        let mut track = std::mem::take(&mut self.track);
        self.set_animation(name);
        if let (Some(from), Some(to)) = (from, self.animation) {
            track.change(&self.model.data, from, self.order[to], self.model.settings.mix(&before, name));
            self.track = track;
        }
    }

    fn play(&mut self, animation: Option<usize>) {
        self.animation = animation;
        self.time = 0.;
        self.track.clear();
        let model = self.model.clone();
        let index = animation.map_or(0, |at| self.order[at] + 1);
        self.bounds = *model.frames[index].get_or_init(|| self.framing());
        self.drawn = None;
    }

    pub fn duration(&self) -> f64 {
        self.animation().map_or(0., |animation| animation.duration)
    }

    pub fn time(&self) -> f64 {
        self.time
    }

    /// Goes to a moment. An animation that was still on its way out is gone.
    pub fn seek(&mut self, time: f64) {
        self.track.clear();
        self.pass(time, 0.);
    }

    /// Shows a moment after `seconds` went by since the last one.
    pub fn pass(&mut self, time: f64, seconds: f64) {
        self.track.advance(seconds, &self.model.data);
        self.time = time.clamp(0., self.duration());
    }

    /// Whether two animations are mixed now, so that something moves even beside the time.
    pub fn is_mixing(&self) -> bool {
        self.track.is_mixing()
    }

    /// The slots from back to front as the skeleton lists them.
    pub fn slots(&self) -> impl Iterator<Item = SlotInfo> {
        let data = &self.model.data;
        data.slots.iter().enumerate().map(|(at, slot)| SlotInfo {
            name: slot.name.clone(),
            is_shown: self.skeleton.slot_attachment(at).is_some_and(|own| data.attachments[own].page.is_some()),
            is_hidden: self.hidden[at],
        })
    }

    pub fn hide_slot(&mut self, slot: usize, is_hidden: bool) {
        if let Some(own) = self.hidden.get_mut(slot) {
            *own = is_hidden;
            self.drawn = None;
        }
    }

    /// Where the bones are now: each from its joint to its tip, which are the same for a bone
    /// without a length.
    pub fn bones(&self) -> impl Iterator<Item = [[f32; 2]; 2]> {
        self.skeleton.bones.iter().zip(&self.model.data.bones).map(|(bone, own)| {
            let world = bone.world;
            let tip = [world.x + world.a * own.length, world.y + world.c * own.length];
            [[world.x as f32, world.y as f32], tip.map(|value| value as f32)]
        })
    }

    /// What the stage frames: the game's own view, or the whole of the animation.
    pub fn bounds(&self) -> Bounds {
        self.bounds
    }

    fn framing(&mut self) -> Bounds {
        if let Some(view) = self.model.settings.view() {
            return view;
        }
        let duration = self.duration();
        let moments = if duration > 0. { FRAMED_MOMENTS } else { 1 };
        (0..moments)
            .filter_map(|moment| {
                self.pose(duration * moment as f64 / moments as f64);
                self.pose_bounds()
            })
            .reduce(Bounds::union)
            .unwrap_or(Bounds { x: -100., y: -100., width: 200., height: 200. })
    }

    fn pose(&mut self, time: f64) {
        if self.track.is_mixing() {
            self.skeleton.pose_track(&mut self.track, time);
        } else {
            self.skeleton.pose(self.animation.map(|at| self.order[at]), time);
        }
    }

    /// The rectangle around everything that shows a picture, nothing when that is empty.
    fn pose_bounds(&mut self) -> Option<Bounds> {
        let (mut left, mut bottom) = (f32::INFINITY, f32::INFINITY);
        let (mut right, mut top) = (f32::NEG_INFINITY, f32::NEG_INFINITY);
        for shown in self.skeleton.shown() {
            let Some(attachment) = shown.attachment else { continue };
            let own = &self.model.data.attachments[attachment];
            if own.page.is_none() {
                continue;
            }
            let corners;
            let points = if own.shape == Shape::Region {
                corners = self.skeleton.region(shown.slot, &own.corners);
                corners.as_slice()
            } else {
                self.skeleton.attachment_vertices(shown.slot, attachment, &mut self.outline);
                self.outline.as_chunks::<2>().0
            };
            for point in points {
                left = left.min(point[0]);
                right = right.max(point[0]);
                bottom = bottom.min(point[1]);
                top = top.max(point[1]);
            }
        }
        let (x, y) = (f64::from(left), f64::from(bottom));
        let bounds = Bounds { x, y, width: f64::from(right) - x, height: f64::from(top) - y };
        (x.is_finite() && (bounds.width > 0. || bounds.height > 0.)).then_some(bounds)
    }

    /// The triangles of this moment. The buffers are used again for the next frame.
    pub fn frame(&mut self) -> &Geometry {
        let moment = (self.animation, self.time);
        if self.drawn == Some(moment) && !self.track.is_mixing() {
            return &self.geometry;
        }
        self.drawn = Some(moment);
        self.pose(self.time);
        let model = self.model.clone();
        let (data, settings) = (&model.data, &model.settings);
        self.geometry.clear();
        // The slot a clip ends after, once there is a clip.
        let mut clip: Option<Option<usize>> = None;
        for shown in self.skeleton.shown() {
            let mut opened = false;
            if let Some(attachment) = shown.attachment {
                let own = &data.attachments[attachment];
                match (own.shape, own.page) {
                    (Shape::Clipping, _) if clip.is_none() => {
                        clip = Some(own.end);
                        opened = true;
                        self.skeleton.attachment_vertices(shown.slot, attachment, &mut self.outline);
                        let points = self.outline.chunks_exact(2);
                        let count = points.len() as u32;
                        let vertices = points.map(|point| Vertex { position: [point[0], point[1]], ..Default::default() });
                        let fan = (1..count.saturating_sub(1)).flat_map(|at| [0, at, at + 1]);
                        self.geometry.push(DrawKind::ClipStart, vertices, fan);
                    }
                    (Shape::Region | Shape::Mesh, Some(region)) if !self.hidden[shown.slot] => {
                        let (tint, color) = (own.color, shown.color);
                        let alpha = color[3] * tint[3];
                        if alpha > 0. {
                            let light = |at: usize| (color[at] * tint[at] * alpha) as f32;
                            let light = [light(0), light(1), light(2), alpha as f32];
                            let dark = shown.dark.filter(|_| settings.tint).unwrap_or_default().map(|channel| (channel * alpha) as f32);
                            let blend = settings.blend(data.slots[shown.slot].blend);
                            let kind = DrawKind::Triangles { page: region.page, blend };
                            let vertex = |position, uv| Vertex { position, uv, light, dark, bounds: region.bounds };
                            if own.shape == Shape::Region {
                                let points = self.skeleton.region(shown.slot, &own.corners);
                                let verts = points.into_iter().enumerate().map(|(i, position)| {
                                    vertex(position, [own.uvs[2 * i], own.uvs[2 * i + 1]])
                                });
                                self.geometry.push(kind, verts, [0, 1, 2, 2, 3, 0].into_iter());
                            } else {
                                self.skeleton.attachment_vertices(shown.slot, attachment, &mut self.outline);
                                let points = self.outline.as_chunks::<2>().0.iter().zip(own.uvs.as_chunks::<2>().0);
                                let verts = points.map(|(&position, &uv)| vertex(position, uv));
                                self.geometry.push(kind, verts, own.triangles.iter().map(|at| u32::from(*at)));
                            }
                        }
                    }
                    _ => {}
                }
            }
            // A clip that ends at its own slot goes on to the end, as in the game.
            if !opened && clip == Some(Some(shown.slot)) {
                clip = None;
                self.geometry.push(DrawKind::ClipEnd, std::iter::empty(), std::iter::empty());
            }
        }
        if clip.is_some() {
            self.geometry.push(DrawKind::ClipEnd, std::iter::empty(), std::iter::empty());
        }
        &self.geometry
    }

    /// The camera that shows the whole framing in a picture of this size.
    pub fn camera(&self, width: f64, height: f64) -> Camera {
        let margin = if self.model.settings.view.is_some() { 1. } else { 0.92 };
        let own = self.bounds;
        let zoom = (width / own.width.max(1.)).min(height / own.height.max(1.)) * margin;
        Camera { x: own.x + own.width / 2., y: own.y + own.height / 2., zoom }
    }
}
