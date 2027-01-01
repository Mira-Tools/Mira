//! Spine 3.8 skeletons with every name looked up, ready to be posed.
//!
//! Numbers are kept as the file has them and rounded to single precision where Spine's own
//! runtime works in it. A difference of one unit in the last place on a mirrored axis can turn
//! a limb the other way round.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use indexmap::IndexMap;

pub(super) use super::file::Inherit;
pub use super::file::Blend;
use super::{
    atlas::{AtlasFile, RegionFile},
    file::*,
};
use crate::{games::arknights::preview::Role, prelude::*};

/// Rounds to single precision.
pub(super) fn single(value: f64) -> f64 {
    value as f32 as f64
}

pub(super) const PI: f64 = std::f32::consts::PI as f64;
/// One degree in single precision.
pub(super) const DEGREE: f64 = (std::f64::consts::PI / 180.) as f32 as f64;

pub(super) fn cos_degrees(degrees: f64) -> f64 {
    single(single(single(degrees) * DEGREE).cos())
}

pub(super) fn sin_degrees(degrees: f64) -> f64 {
    single(single(single(degrees) * DEGREE).sin())
}

/// How a packer turned a region, counter-clockwise.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Turn {
    #[default]
    None,
    Quarter,
    Half,
    ThreeQuarters,
}

impl Turn {
    fn is_sideways(self) -> bool {
        matches!(self, Self::Quarter | Self::ThreeQuarters)
    }
}

/// A region with the size of its page.
#[derive(Clone)]
struct Region {
    file: RegionFile,
    page_width: f64,
    page_height: f64,
    /// What may be seen of the page, for figures whose sheets are packed tightly.
    bounds: [f32; 4],
}

/// No limit: every coordinate of the page is inside.
const UNBOUNDED: [f32; 4] = [-1., -1., 2., 2.];

struct Atlas {
    regions: HashMap<String, Region>,
}

impl Atlas {
    /// `sizes` are those of the pictures, for pages whose atlas does not say one.
    fn new(file: AtlasFile, sizes: &[(u32, u32)], role: Option<Role>) -> Self {
        let mut regions = HashMap::new();
        for region in file.regions {
            let Some(page) = file.pages.get(region.page) else { continue };
            let (image_width, image_height) = sizes.get(region.page).map_or((0., 0.), |size| (size.0.into(), size.1.into()));
            let page_width = if page.width > 0. { page.width } else { image_width };
            let page_height = if page.height > 0. { page.height } else { image_height };
            let mut bounds = UNBOUNDED;
            if role.is_some_and(Role::is_chibi) && region.width > 0. && region.height > 0. {
                let turned = region.rotate.is_sideways();
                let (width, height) = if turned { (region.height, region.width) } else { (region.width, region.height) };
                let (right, bottom) = (region.x + width, region.y + height);
                bounds = [region.x / page_width, region.y / page_height, right / page_width, bottom / page_height].map(|value| value as f32);
            }
            // Of regions with the same name Spine takes the first.
            regions.entry(region.name.clone()).or_insert(Region { file: region, page_width, page_height, bounds });
        }
        Self { regions }
    }

    fn find(&self, name: &str) -> Option<&Region> {
        self.regions.get(name).or_else(|| self.regions.get(name.trim()))
    }
}

/// Bones, slots, looks and animations of a model. It does not change while it is played.
pub struct SkeletonData {
    pub(super) bones: Vec<BoneData>,
    pub(super) slots: Vec<SlotData>,
    pub(super) constraints: Vec<ConstraintData>,
    pub(super) attachments: Vec<Attachment>,
    pub(super) skins: Vec<Skin>,
    /// The skin that is worn. What it lacks comes from the default one.
    pub(super) skin: Option<usize>,
    pub(super) default_skin: Option<usize>,
    pub(super) animations: Vec<Animation>,
    /// Names of regions the atlas does not have.
    pub(super) missing_regions: HashSet<String>,
}

pub(super) struct BoneData {
    pub name: String,
    pub parent: Option<usize>,
    pub length: f64,
    pub pose: Pose,
    pub inherit: Inherit,
    pub skin_required: bool,
}

/// A bone relative to its parent.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Pose {
    pub x: f64,
    pub y: f64,
    pub rotation: f64,
    pub scale_x: f64,
    pub scale_y: f64,
    pub shear_x: f64,
    pub shear_y: f64,
}

pub(super) struct SlotData {
    pub name: String,
    pub bone: usize,
    pub color: [f64; 4],
    pub dark: Option<[f64; 3]>,
    /// What the slot starts with in the worn skin.
    pub attachment: Option<usize>,
    pub blend: Blend,
}

pub(super) struct ConstraintData {
    pub order: f64,
    pub skin_required: bool,
    pub bones: Vec<usize>,
    /// A bone, for a path the slot that holds it.
    pub target: usize,
    pub kind: ConstraintKind,
    pub setup: Mix,
}

pub(super) enum ConstraintKind {
    Ik { uniform: bool },
    Transform(TransformData),
    Path(PathData),
}

pub(super) struct TransformData {
    pub local: bool,
    pub relative: bool,
    pub rotation: f64,
    pub x: f64,
    pub y: f64,
    pub scale_x: f64,
    pub scale_y: f64,
    pub shear_y: f64,
}

pub(super) struct PathData {
    pub percent_position: bool,
    pub spacing: Spacing,
    pub rotate: PathRotate,
    pub rotation: f64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Spacing {
    Length,
    Fixed,
    Percent,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PathRotate {
    Tangent,
    Chain,
    ChainScale,
}

/// What animations change about constraints. Each kind uses some of the fields.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Mix {
    /// The strength of an IK constraint.
    pub mix: f64,
    pub softness: f64,
    pub bend: f64,
    pub compress: bool,
    pub stretch: bool,
    pub rotate: f64,
    pub translate: f64,
    pub scale: f64,
    pub shear: f64,
    pub position: f64,
    pub spacing: f64,
}

pub(super) struct Skin {
    pub name: String,
    /// For each slot what it can show, by name and in the order of the file.
    pub slots: Vec<IndexMap<String, usize>>,
    /// The bones and constraints that work only in this skin.
    pub bones: HashSet<usize>,
    pub constraints: HashSet<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shape {
    Region,
    Mesh,
    Path,
    Clipping,
}

pub(super) struct Attachment {
    pub shape: Shape,
    pub color: [f64; 4],
    pub page: Option<PageRegion>,
    /// Corners of a region around its bone: bottom left, top left, top right, bottom right.
    pub corners: [f32; 8],
    pub uvs: Vec<f32>,
    pub triangles: Arc<[u16]>,
    pub vertices: Vertices,
    /// The attachment whose deform keys also move this one.
    pub deform_of: Option<usize>,
    pub closed: bool,
    pub constant_speed: bool,
    pub lengths: Vec<f32>,
    /// The slot a clipping ends after.
    pub end: Option<usize>,
}

#[derive(Clone, Copy)]
pub(super) struct PageRegion {
    pub page: usize,
    pub bounds: [f32; 4],
}

/// Points around one bone as x and y, or around several as x, y and weight.
#[derive(Clone, Default)]
pub(super) struct Vertices {
    /// For each point the number of its bones and their indexes.
    pub bones: Option<Arc<[u32]>>,
    pub values: Arc<[f32]>,
    /// Coordinates in the world: two for each point.
    pub length: usize,
}

pub(super) struct Animation {
    pub name: String,
    pub duration: f64,
    pub timelines: Vec<Timeline>,
    /// When the animation tells the game something, and what.
    pub events: Vec<(f64, String)>,
}

pub(super) struct Timeline {
    pub times: Vec<f64>,
    curves: Vec<Curve>,
    beziers: Vec<[f32; 18]>,
    pub keys: Keys,
}

#[derive(Clone, Copy)]
enum Curve {
    Linear,
    Stepped,
    Bezier(usize),
}

/// What a timeline sets, one entry for each time.
pub(super) enum Keys {
    Attachment { slot: usize, names: Vec<Option<usize>> },
    Color { slot: usize, colors: Vec<[f64; 4]> },
    TwoColor { slot: usize, colors: Vec<([f64; 4], [f64; 3])> },
    Rotate { bone: usize, angles: Vec<f64> },
    Translate { bone: usize, values: Vec<[f64; 2]> },
    Scale { bone: usize, values: Vec<[f64; 2]> },
    Shear { bone: usize, values: Vec<[f64; 2]> },
    Deform { slot: usize, attachment: usize, length: usize, vertices: Vec<f32> },
    Constraint { constraint: usize, field: ConstraintField, values: Vec<Mix> },
    Order(Vec<Option<Vec<usize>>>),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum ConstraintField {
    Ik,
    Transform,
    PathPosition,
    PathSpacing,
    PathMix,
}

/// Two keys and how far the time is from one to the other.
#[derive(Clone, Copy)]
pub(super) struct Sample {
    pub from: usize,
    pub to: usize,
    pub percent: f64,
}

impl Timeline {
    /// The last key at or before `time`. Some exports append a second run of attachment keys, so
    /// every kind of timeline uses the same search.
    pub fn key_before(&self, time: f64) -> Option<usize> {
        let last = self.times.len() - 1;
        if time < self.times[0] {
            return None;
        }
        if time >= self.times[last] {
            return Some(last);
        }
        let (mut low, mut high) = (0, last - 1);
        while low < high {
            let middle = (low + high) / 2;
            if self.times[middle + 1] <= time { low = middle + 1 } else { high = middle }
        }
        Some(low)
    }

    pub fn sample(&self, time: f64) -> Option<Sample> {
        let from = self.key_before(time)?;
        let to = from + 1;
        let Some(next) = self.times.get(to) else { return Some(Sample { from, to: from, percent: 0. }) };
        let length = single(self.times[from] - next);
        let percent = single(1. - single(single(time - next) / if length == 0. { -1. } else { length }));
        let percent = match self.curves[from] {
            Curve::Linear => percent,
            Curve::Stepped => 0.,
            Curve::Bezier(at) => bezier(&self.beziers[at], percent),
        };
        Some(Sample { from, to, percent })
    }
}

/// Spine 3.8 follows ten straight segments, even for very steep curves. The exact cubic gives
/// other poses near a key.
fn bezier_points(from: [f64; 2], to: [f64; 2]) -> [f32; 18] {
    const THIRD: f64 = (1. / 6.) as f32 as f64;
    const THREE_TENTHS: f64 = 0.3 as f32 as f64;
    let mut points = [0.; 18];
    for axis in 0..2 {
        let (start, end) = (from[axis], to[axis]);
        let second = single(single(-2. * start + end) * single(0.03));
        let third = single(single(single(single(start - end) * 3.) + 1.) * single(0.006));
        let mut acceleration = single(second * 2. + third);
        let mut velocity = single(single(single(start * THREE_TENTHS) + second) + single(third * THIRD));
        let mut value = velocity;
        for at in (axis..18).step_by(2) {
            points[at] = value as f32;
            velocity = single(velocity + acceleration);
            acceleration = single(acceleration + third);
            value = single(value + velocity);
        }
    }
    points
}

fn bezier(points: &[f32; 18], percent: f64) -> f64 {
    let (mut x, mut y) = (0., 0.);
    for point in points.chunks_exact(2) {
        let (next_x, next_y) = (f64::from(point[0]), f64::from(point[1]));
        if next_x >= percent {
            return if next_x == x { y } else { y + (next_y - y) * (percent - x) / (next_x - x) };
        }
        (x, y) = (next_x, next_y);
    }
    y + (1. - y) * (percent - x) / (1. - x)
}

fn opaque(Color([red, green, blue, _]): Color) -> [f64; 3] {
    [red, green, blue]
}

/// Points as one number list: x and y each, or the number of bones and for each bone its index,
/// x, y and weight.
fn read_vertices(values: &[f64], points: usize, bone_count: usize) -> Result<Vertices> {
    ensure!(points <= values.len(), "Vertices are cut short");
    if values.len() == points * 2 {
        return Ok(Vertices { bones: None, values: values.iter().map(|value| *value as f32).collect(), length: points * 2 });
    }
    let (mut bones, mut weighted, mut read) = (Vec::new(), Vec::new(), 0);
    let mut rest = values;
    while let [count, tail @ ..] = rest {
        let count = *count as usize;
        ensure!(tail.len() / 4 >= count, "Vertices are cut short");
        read += 1;
        bones.push(count as u32);
        for entry in tail[..count * 4].chunks_exact(4) {
            ensure!((entry[0] as usize) < bone_count, BROKEN);
            bones.push(entry[0] as u32);
            weighted.extend(entry[1..].iter().map(|value| *value as f32));
        }
        rest = &tail[count * 4..];
    }
    ensure!(read == points, "Vertices are cut short");
    Ok(Vertices { bones: Some(bones.into()), values: weighted.into(), length: points * 2 })
}

impl Region {
    fn page(&self) -> PageRegion {
        PageRegion { page: self.file.page, bounds: self.bounds }
    }

    /// The corners of a region attachment around its bone.
    fn corners(region: Option<&Self>, file: &AttachmentFile) -> [f32; 8] {
        let (width, height) = (file.width.unwrap_or(32.), file.height.unwrap_or(32.));
        let (scale_x, scale_y) = (file.scale_x.unwrap_or(1.), file.scale_y.unwrap_or(1.));
        let own = region.map(|region| &region.file);
        let (region_width, region_height) = own.map_or((width, height), |own| (own.width, own.height));
        let (original_width, original_height) = own.map_or((width, height), |own| (own.original_width, own.original_height));
        let (offset_x, offset_y) = own.map_or((0., 0.), |own| (own.offset_x, own.offset_y));
        let region_scale_x = width / original_width * scale_x;
        let region_scale_y = height / original_height * scale_y;
        let left = -width / 2. * scale_x + offset_x * region_scale_x;
        let bottom = -height / 2. * scale_y + offset_y * region_scale_y;
        let (right, top) = (left + region_width * region_scale_x, bottom + region_height * region_scale_y);
        let rotation = file.rotation.unwrap_or(0.);
        let (cos, sin) = (cos_degrees(rotation), sin_degrees(rotation));
        let (x, y) = (file.x.unwrap_or(0.), file.y.unwrap_or(0.));
        let mut corners = [0.; 8];
        for (corner, (px, py)) in corners.chunks_exact_mut(2).zip([(left, bottom), (left, top), (right, top), (right, bottom)]) {
            corner[0] = (px * cos - py * sin + x) as f32;
            corner[1] = (px * sin + py * cos + y) as f32;
        }
        corners
    }

    /// Texture coordinates of [`Region::corners`]. A packer may lay a region on its side.
    fn corner_uvs(&self) -> [f32; 8] {
        let own = &self.file;
        let (across, down) = if own.rotate.is_sideways() { (own.height, own.width) } else { (own.width, own.height) };
        let (u, v) = (own.x / self.page_width, own.y / self.page_height);
        let (u2, v2) = ((own.x + across) / self.page_width, (own.y + down) / self.page_height);
        match own.rotate {
            Turn::None => [u, v2, u, v, u2, v, u2, v2],
            Turn::Quarter => [u2, v2, u, v2, u, v, u2, v],
            Turn::Half => [u2, v, u2, v2, u, v2, u, v],
            Turn::ThreeQuarters => [u, v, u2, v, u2, v2, u, v2],
        }
        .map(|value| value as f32)
    }

    /// Coordinates within the region before it was trimmed and packed, as coordinates of the page.
    fn mesh_uvs(&self, own: &[f32]) -> Vec<f32> {
        let file = &self.file;
        let (width, height) = (file.original_width, file.original_height);
        let trim_right = width - file.offset_x - file.width;
        let trim_top = height - file.offset_y - file.height;
        let across = |value: f64| value / self.page_width;
        let down = |value: f64| value / self.page_height;
        own.chunks_exact(2)
            .flat_map(|point| {
                let (x, y) = (f64::from(point[0]), f64::from(point[1]));
                match file.rotate {
                    Turn::None => [
                        across(file.x - file.offset_x) + x * across(width),
                        down(file.y - trim_top) + y * down(height),
                    ],
                    Turn::Quarter => [
                        across(file.x - trim_top) + y * across(height),
                        down(file.y - trim_right) + (1. - x) * down(width),
                    ],
                    Turn::Half => [
                        across(file.x - trim_right) + (1. - x) * across(width),
                        down(file.y - file.offset_y) + (1. - y) * down(height),
                    ],
                    Turn::ThreeQuarters => [
                        across(file.x - file.offset_y) + (1. - y) * across(height),
                        down(file.y - file.offset_x) + x * down(width),
                    ],
                }
            })
            .map(|value| value as f32)
            .collect()
    }
}

/// A mesh drawn with the points of another one.
struct Linked {
    attachment: usize,
    slot: usize,
    texture: String,
    parent: String,
    parent_skin: Option<String>,
    inherit_deform: bool,
}

/// Constraints are kept in one list, the kinds one after the other.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Family {
    Ik,
    Transform,
    Path,
}

/// Turns names into indexes.
struct Reader {
    atlas: Atlas,
    bones: HashMap<String, usize>,
    slots: HashMap<String, usize>,
    constraints: HashMap<(Family, String), usize>,
    /// Where the constraints of each family begin.
    families: [usize; 3],
    attachments: Vec<Attachment>,
    /// Texture coordinates of meshes as the file has them, by attachment.
    mesh_uvs: HashMap<usize, Vec<f32>>,
    linked: Vec<Linked>,
    missing_regions: HashSet<String>,
    /// Numbers of all deform keys so far.
    deformed: usize,
}

const BROKEN: &str = "Invalid skeleton references";
/// More numbers in deform keys than this are no real model.
const DEFORMED: usize = 1 << 26;

impl Reader {
    fn new(file: &SkeletonFile, atlas: Atlas) -> Self {
        fn places<'a>(names: impl Iterator<Item = &'a String>) -> HashMap<String, usize> {
            names.enumerate().map(|(at, name)| (name.clone(), at)).collect()
        }
        let ik = file.ik.iter().map(|own| (Family::Ik, &own.name));
        let transform = file.transform.iter().map(|own| (Family::Transform, &own.name));
        let path = file.path.iter().map(|own| (Family::Path, &own.name));
        // Of constraints with the same name the first one is meant.
        let mut constraints = HashMap::new();
        for (at, (family, name)) in ik.chain(transform).chain(path).enumerate() {
            constraints.entry((family, name.clone())).or_insert(at);
        }
        Self {
            atlas,
            bones: places(file.bones.iter().map(|bone| &bone.name)),
            slots: places(file.slots.iter().map(|slot| &slot.name)),
            constraints,
            families: [0, file.ik.len(), file.ik.len() + file.transform.len()],
            attachments: Vec::new(),
            mesh_uvs: HashMap::new(),
            linked: Vec::new(),
            missing_regions: HashSet::new(),
            deformed: 0,
        }
    }

    fn bone(&self, place: &Ref) -> Option<usize> {
        match place {
            Ref::Name(name) => self.bones.get(name).copied(),
            Ref::At(at) => Some(*at),
        }
    }

    fn slot(&self, place: &Ref) -> Option<usize> {
        match place {
            Ref::Name(name) => self.slots.get(name).copied(),
            Ref::At(at) => Some(*at),
        }
    }

    fn constraint(&self, family: Family, place: &Ref) -> Option<usize> {
        match place {
            Ref::Name(name) => self.constraints.get(&(family, name.clone())).copied(),
            Ref::At(at) => Some(self.families[family as usize] + at),
        }
    }

    fn skin(&mut self, file: &SkinFile, slots: usize) -> Result<Skin> {
        let mut own = vec![IndexMap::new(); slots];
        for (slot, entries) in &file.attachments.0 {
            let slot = self.slot(slot).context("Skin names a missing slot")?;
            for (key, value) in entries {
                if let Some(attachment) = self.attachment(slot, key, value)? {
                    own[slot].insert(key.clone(), attachment);
                }
            }
        }
        let families = [(Family::Ik, &file.ik), (Family::Transform, &file.transform), (Family::Path, &file.path)];
        let constraints = families.iter().flat_map(|(family, places)| places.iter().filter_map(|place| self.constraint(*family, place)));
        Ok(Skin {
            name: file.name.clone(),
            slots: own,
            constraints: constraints.collect(),
            bones: file.bones.iter().filter_map(|place| self.bone(place)).collect(),
        })
    }

    fn attachment(&mut self, slot: usize, key: &str, file: &AttachmentFile) -> Result<Option<usize>> {
        let id = self.attachments.len();
        let kind = file.r#type.unwrap_or_default();
        let shape = match kind {
            AttachmentType::Region => Shape::Region,
            AttachmentType::Mesh | AttachmentType::LinkedMesh => Shape::Mesh,
            AttachmentType::Path => Shape::Path,
            AttachmentType::Clipping => Shape::Clipping,
            AttachmentType::Hidden => return Ok(None),
        };
        let mut attachment = Attachment {
            shape,
            color: file.color.0,
            page: None,
            corners: [0.; 8],
            uvs: Vec::new(),
            triangles: file.triangles.as_slice().into(),
            vertices: Vertices::default(),
            deform_of: (shape != Shape::Region).then_some(id),
            closed: file.closed.unwrap_or(false),
            constant_speed: file.constant_speed.unwrap_or(true),
            lengths: file.lengths.clone(),
            end: file.end.as_ref().and_then(|end| self.slot(end)),
        };
        let texture =
            [&file.path, &file.name].into_iter().flatten().find(|name| !name.is_empty()).map_or(key, String::as_str);
        if matches!(shape, Shape::Region | Shape::Mesh) {
            attachment.page = self.atlas.find(texture).map(Region::page);
            if attachment.page.is_none() {
                self.missing_regions.insert(texture.to_owned());
            }
        }
        match kind {
            AttachmentType::Region => {
                let region = self.atlas.find(texture);
                attachment.corners = Region::corners(region, file);
                attachment.uvs = region.map_or([0.; 8], Region::corner_uvs).into();
            }
            AttachmentType::LinkedMesh => self.linked.push(Linked {
                attachment: id,
                slot,
                texture: texture.to_owned(),
                parent: file.parent.clone().unwrap_or_default(),
                parent_skin: file.skin.clone().filter(|skin| !skin.is_empty()),
                inherit_deform: file.deform.unwrap_or(true),
            }),
            AttachmentType::Mesh => {
                let points = file.uvs.len() / 2;
                ensure!(file.triangles.iter().all(|at| usize::from(*at) < points), "A triangle has a missing corner");
                attachment.vertices = read_vertices(&file.vertices, points, self.bones.len())?;
                attachment.uvs = self.page_uvs(texture, &file.uvs);
                self.mesh_uvs.insert(id, file.uvs.clone());
            }
            _ => attachment.vertices = read_vertices(&file.vertices, file.vertex_count, self.bones.len())?,
        }
        self.attachments.push(attachment);
        Ok(Some(id))
    }

    fn page_uvs(&self, texture: &str, own: &[f32]) -> Vec<f32> {
        self.atlas.find(texture).map_or_else(|| vec![0.; own.len()], |region| region.mesh_uvs(own))
    }

    /// Gives linked meshes the points of their parents, which may be linked themselves.
    fn link(&mut self, skins: &[Skin], default_skin: Option<usize>) -> Result<()> {
        const ORPHAN: &str = "Linked mesh without parent";
        let mut waiting = std::mem::take(&mut self.linked);
        while !waiting.is_empty() {
            let open: HashSet<usize> = waiting.iter().map(|mesh| mesh.attachment).collect();
            let count = waiting.len();
            let mut left = Vec::new();
            for mesh in waiting {
                let owner = match &mesh.parent_skin {
                    Some(name) => skins.iter().find(|skin| skin.name == *name),
                    None => default_skin.map(|at| &skins[at]),
                };
                let own = owner.context(ORPHAN)?.slots[mesh.slot].get(&mesh.parent).copied();
                let parent = own.context(ORPHAN)?;
                if open.contains(&parent) {
                    left.push(mesh);
                    continue;
                }
                let uvs = self.mesh_uvs.get(&parent).context(ORPHAN)?.clone();
                let page_uvs = self.page_uvs(&mesh.texture, &uvs);
                let source = &self.attachments[parent];
                let (vertices, triangles) = (source.vertices.clone(), source.triangles.clone());
                let deform_of = if mesh.inherit_deform { source.deform_of } else { Some(mesh.attachment) };
                let attachment = &mut self.attachments[mesh.attachment];
                attachment.vertices = vertices;
                attachment.triangles = triangles;
                attachment.uvs = page_uvs;
                attachment.deform_of = deform_of;
                self.mesh_uvs.insert(mesh.attachment, uvs);
            }
            ensure!(left.len() < count, ORPHAN);
            waiting = left;
        }
        Ok(())
    }

    fn constraints(&self, file: &SkeletonFile) -> Result<Vec<ConstraintData>> {
        let bone = |place: &Ref| self.bone(place).context(BROKEN);
        let bones = |places: &[Ref]| places.iter().map(bone).collect::<Result<Vec<_>>>();
        let mut constraints = Vec::with_capacity(file.ik.len() + file.transform.len() + file.path.len());
        for item in &file.ik {
            constraints.push(ConstraintData {
                order: item.order.unwrap_or(0.),
                skin_required: item.skin.unwrap_or(false),
                bones: bones(&item.bones)?,
                target: bone(&item.target)?,
                kind: ConstraintKind::Ik { uniform: item.uniform.unwrap_or(false) },
                setup: ik_mix(item.mix, item.softness, item.bend_positive, item.compress, item.stretch),
            });
        }
        for item in &file.transform {
            constraints.push(ConstraintData {
                order: item.order.unwrap_or(0.),
                skin_required: item.skin.unwrap_or(false),
                bones: bones(&item.bones)?,
                target: bone(&item.target)?,
                kind: ConstraintKind::Transform(TransformData {
                    local: item.local.unwrap_or(false),
                    relative: item.relative.unwrap_or(false),
                    rotation: item.rotation.unwrap_or(0.),
                    x: item.x.unwrap_or(0.),
                    y: item.y.unwrap_or(0.),
                    scale_x: item.scale_x.unwrap_or(0.),
                    scale_y: item.scale_y.unwrap_or(0.),
                    shear_y: item.shear_y.unwrap_or(0.),
                }),
                setup: Mix {
                    rotate: item.rotate_mix.unwrap_or(1.),
                    translate: item.translate_mix.unwrap_or(1.),
                    scale: item.scale_mix.unwrap_or(1.),
                    shear: item.shear_mix.unwrap_or(1.),
                    ..Mix::default()
                },
            });
        }
        for item in &file.path {
            constraints.push(ConstraintData {
                order: item.order.unwrap_or(0.),
                skin_required: item.skin.unwrap_or(false),
                bones: bones(&item.bones)?,
                target: self.slot(&item.target).context(BROKEN)?,
                kind: ConstraintKind::Path(PathData {
                    percent_position: matches!(item.position_mode.as_deref(), None | Some("percent" | "")),
                    spacing: match item.spacing_mode.as_deref() {
                        None | Some("length" | "") => Spacing::Length,
                        Some("percent") => Spacing::Percent,
                        Some(_) => Spacing::Fixed,
                    },
                    rotate: match item.rotate_mode.as_deref() {
                        None | Some("tangent" | "") => PathRotate::Tangent,
                        Some("chainScale") => PathRotate::ChainScale,
                        Some(_) => PathRotate::Chain,
                    },
                    rotation: item.rotation.unwrap_or(0.),
                }),
                setup: Mix {
                    position: item.position.unwrap_or(0.),
                    spacing: item.spacing.unwrap_or(0.),
                    rotate: item.rotate_mix.unwrap_or(1.),
                    translate: item.translate_mix.unwrap_or(1.),
                    ..Mix::default()
                },
            });
        }
        Ok(constraints)
    }

    fn animation(&mut self, name: String, file: AnimationFile, skeleton: &SkeletonData) -> Result<Animation> {
        let mut animation = Animation { name, duration: 0., timelines: Vec::new(), events: Vec::new() };
        for (slot, entries) in &file.slots.0 {
            let Some(slot) = self.slot(slot) else { continue };
            animation.add(&entries.attachment, |keys| {
                let names = keys.iter().map(|key| skeleton.worn(slot, key.name.as_deref()));
                Keys::Attachment { slot, names: names.collect() }
            });
            animation.add(&entries.color, |keys| Keys::Color {
                slot,
                colors: keys.iter().map(|key| key.color.0).collect(),
            });
            animation.add(&entries.two_color, |keys| Keys::TwoColor {
                slot,
                colors: keys.iter().map(|key| (key.light.0, opaque(key.dark))).collect(),
            });
        }
        for (bone, entries) in &file.bones.0 {
            let Some(bone) = self.bone(bone) else { continue };
            let vectors = |keys: &[VectorKey], rest: f64| -> Vec<[f64; 2]> {
                keys.iter().map(|key| [key.x.unwrap_or(rest), key.y.unwrap_or(rest)]).collect()
            };
            animation.add(&entries.rotate, |keys| Keys::Rotate {
                bone,
                angles: keys.iter().map(|key| key.angle.unwrap_or(0.)).collect(),
            });
            animation.add(&entries.translate, |keys| Keys::Translate { bone, values: vectors(keys, 0.) });
            animation.add(&entries.scale, |keys| Keys::Scale { bone, values: vectors(keys, 1.) });
            animation.add(&entries.shear, |keys| Keys::Shear { bone, values: vectors(keys, 0.) });
        }
        self.constraint_timelines(&mut animation, &file);
        self.deform_timelines(&mut animation, &file, skeleton)?;
        let orders = file.draw_order.iter().map(|key| self.draw_order(key)).collect::<Result<Vec<_>>>()?;
        animation.add(&file.draw_order, |_| Keys::Order(orders));
        for event in &file.events {
            let time = single(event.time.unwrap_or(0.));
            animation.duration = animation.duration.max(time);
            animation.events.push((time, event.name.clone()));
        }
        Ok(animation)
    }

    fn constraint_timelines(&self, animation: &mut Animation, file: &AnimationFile) {
        let mixes = |keys: &[MixKey]| -> Vec<Mix> {
            keys.iter()
                .map(|key| Mix {
                    rotate: key.rotate_mix.unwrap_or(1.),
                    translate: key.translate_mix.unwrap_or(1.),
                    scale: key.scale_mix.unwrap_or(1.),
                    shear: key.shear_mix.unwrap_or(1.),
                    ..Mix::default()
                })
                .collect()
        };
        for (place, keys) in &file.ik.0 {
            let Some(constraint) = self.constraint(Family::Ik, place) else { continue };
            animation.add(keys, |keys| {
                let values = keys
                    .iter()
                    .map(|key| ik_mix(key.mix, key.softness, key.bend_positive, key.compress, key.stretch));
                Keys::Constraint { constraint, field: ConstraintField::Ik, values: values.collect() }
            });
        }
        for (place, keys) in &file.transform.0 {
            let Some(constraint) = self.constraint(Family::Transform, place) else { continue };
            animation.add(keys, |keys| Keys::Constraint {
                constraint,
                field: ConstraintField::Transform,
                values: mixes(keys),
            });
        }
        for (place, entries) in &file.path.0 {
            let Some(constraint) = self.constraint(Family::Path, place) else { continue };
            animation.add(&entries.position, |keys| {
                let values = keys.iter().map(|key| Mix { position: key.position.unwrap_or(0.), ..Mix::default() });
                Keys::Constraint { constraint, field: ConstraintField::PathPosition, values: values.collect() }
            });
            animation.add(&entries.spacing, |keys| {
                let values = keys.iter().map(|key| Mix { spacing: key.spacing.unwrap_or(0.), ..Mix::default() });
                Keys::Constraint { constraint, field: ConstraintField::PathSpacing, values: values.collect() }
            });
            animation.add(&entries.mix, |keys| Keys::Constraint {
                constraint,
                field: ConstraintField::PathMix,
                values: mixes(keys),
            });
        }
    }

    fn deform_timelines(&mut self, animation: &mut Animation, file: &AnimationFile, skeleton: &SkeletonData) -> Result<()> {
        for (skin, slots) in &file.deform.0 {
            let skin = match skin {
                Ref::Name(name) => skeleton.skins.iter().find(|own| own.name == *name),
                Ref::At(at) => skeleton.skins.get(*at),
            };
            let Some(skin) = skin else { continue };
            for (slot, entries) in &slots.0 {
                let Some(slot) = self.slot(slot) else { continue };
                for (key, keys) in entries {
                    let Some(&attachment) = skin.slots[slot].get(key) else { continue };
                    if skeleton.attachments[attachment].shape == Shape::Region {
                        continue;
                    }
                    let own = &skeleton.attachments[attachment].vertices;
                    let length = own.deform_length();
                    // Each key is spread out to every point.
                    self.deformed = self.deformed.saturating_add(length.saturating_mul(keys.len()));
                    ensure!(self.deformed <= DEFORMED, "Deform keys are too large");
                    animation.add(keys, |keys| {
                        let mut vertices = vec![0f32; length * keys.len()];
                        for (key, points) in keys.iter().zip(vertices.chunks_exact_mut(length.max(1))) {
                            let from = (key.offset.unwrap_or(0.) as usize).min(length);
                            for (point, value) in points[from..].iter_mut().zip(&key.vertices) {
                                *point = *value;
                            }
                            // Around one bone a key holds the points themselves, around several
                            // how far each is moved.
                            if own.bones.is_none() {
                                for (point, setup) in points.iter_mut().zip(own.values.iter()) {
                                    *point += *setup;
                                }
                            }
                        }
                        Keys::Deform { slot, attachment, length, vertices }
                    });
                }
            }
        }
        Ok(())
    }

    /// The slots from back to front at a key, nothing for the order of the skeleton.
    fn draw_order(&self, key: &OrderKey) -> Result<Option<Vec<usize>>> {
        let Some(offsets) = &key.offsets else { return Ok(None) };
        let count = self.slots.len();
        let mut order = vec![None; count];
        let mut unchanged = Vec::new();
        let mut original = 0;
        for change in offsets {
            let slot = self.slot(&change.slot).context("Draw order names a missing slot")?;
            ensure!(original <= slot, "Draw order is not sorted");
            unchanged.extend(original..slot);
            let place = usize::try_from(slot as i64 + change.offset).ok().and_then(|place| order.get_mut(place));
            *place.context("Draw order is out of range")? = Some(slot);
            original = slot + 1;
        }
        unchanged.extend(original..count);
        let mut unchanged = unchanged.into_iter();
        Ok(Some(order.into_iter().map(|slot| slot.or_else(|| unchanged.next()).unwrap_or_default()).collect()))
    }
}

fn ik_mix(
    mix: Option<f64>,
    softness: Option<f64>,
    bend_positive: Option<bool>,
    compress: Option<bool>,
    stretch: Option<bool>,
) -> Mix {
    Mix {
        mix: mix.unwrap_or(1.),
        softness: softness.unwrap_or(0.),
        bend: if bend_positive == Some(false) { -1. } else { 1. },
        compress: compress.unwrap_or(false),
        stretch: stretch.unwrap_or(false),
        ..Mix::default()
    }
}

impl Vertices {
    /// The numbers a deform key holds: x and y for each point and bone.
    pub fn deform_length(&self) -> usize {
        if self.bones.is_some() { self.values.len() / 3 * 2 } else { self.values.len() }
    }
}

impl Animation {
    fn add<K: Keyed>(&mut self, keys: &[K], build: impl FnOnce(&[K]) -> Keys) {
        let Some(last) = keys.last() else { return };
        self.duration = self.duration.max(single(last.key().time.unwrap_or(0.)));
        let mut beziers = Vec::new();
        let curves = keys
            .iter()
            .map(|key| {
                let key = key.key();
                match key.curve {
                    CurveFile::Linear => Curve::Linear,
                    CurveFile::Stepped => Curve::Stepped,
                    CurveFile::Bezier(first, rest) => {
                        let beside = || [key.rest[0].unwrap_or(0.), key.rest[1].unwrap_or(1.), key.rest[2].unwrap_or(1.)];
                        let [y1, x2, y2] = rest.unwrap_or_else(beside);
                        beziers.push(bezier_points([*first, y1], [x2, y2]));
                        Curve::Bezier(beziers.len() - 1)
                    }
                }
            })
            .collect();
        // A JSON skeleton has decimal times, and the time of a pose is single precision.
        let times = keys.iter().map(|key| single(key.key().time.unwrap_or(0.))).collect();
        self.timelines.push(Timeline { times, curves, beziers, keys: build(keys) });
    }
}

/// JavaScript lists keys that are whole numbers first, and animations are shown in the order it
/// lists them.
fn listed_order<T>(entries: IndexMap<String, T>) -> Vec<(String, T)> {
    let number = |key: &str| key.parse::<u32>().ok().filter(|number| number.to_string() == key);
    let mut entries: Vec<_> = entries.into_iter().collect();
    entries.sort_by_key(|(key, _)| number(key).map_or(u64::MAX, u64::from));
    entries
}

impl SkeletonData {
    /// `sizes` are those of the pictures of the pages. `skin` is worn over the default one.
    pub(super) fn new(
        mut file: SkeletonFile,
        atlas: AtlasFile,
        sizes: &[(u32, u32)],
        role: Option<Role>,
        skin: Option<&str>,
    ) -> Result<Self> {
        let mut reader = Reader::new(&file, Atlas::new(atlas, sizes, role));
        let bones = file.bones.iter().enumerate().map(|(at, bone)| {
            let parent = bone.parent.as_ref().filter(|place| **place != Ref::default());
            let parent = parent.map(|place| reader.bone(place).context(BROKEN)).transpose()?;
            // Bones are built and posed in this order.
            ensure!(parent.is_none_or(|parent| parent < at), BROKEN);
            Ok(BoneData {
                name: bone.name.clone(),
                parent,
                length: bone.length.unwrap_or(0.),
                pose: Pose {
                    x: bone.x.unwrap_or(0.),
                    y: bone.y.unwrap_or(0.),
                    rotation: bone.rotation.unwrap_or(0.),
                    scale_x: bone.scale_x.unwrap_or(1.),
                    scale_y: bone.scale_y.unwrap_or(1.),
                    shear_x: bone.shear_x.unwrap_or(0.),
                    shear_y: bone.shear_y.unwrap_or(0.),
                },
                inherit: bone.transform.unwrap_or_default(),
                skin_required: bone.skin.unwrap_or(false),
            })
        });
        let bones = bones.collect::<Result<Vec<_>>>()?;
        let constraints = reader.constraints(&file)?;
        let skins = file.skins.iter().map(|skin| reader.skin(skin, file.slots.len())).collect::<Result<Vec<_>>>()?;
        let default_skin = skins.iter().position(|skin| skin.name == "default");
        reader.link(&skins, default_skin)?;
        let mut data = Self {
            bones,
            slots: Vec::with_capacity(file.slots.len()),
            constraints,
            attachments: std::mem::take(&mut reader.attachments),
            skin: skin.and_then(|name| skins.iter().position(|skin| skin.name == name)).or(default_skin),
            skins,
            default_skin,
            animations: Vec::with_capacity(file.animations.len()),
            missing_regions: std::mem::take(&mut reader.missing_regions),
        };
        for (at, slot) in file.slots.iter().enumerate() {
            data.slots.push(SlotData {
                name: slot.name.clone(),
                bone: reader.bone(&slot.bone).context(BROKEN)?,
                color: slot.color.0,
                dark: slot.dark.map(opaque),
                attachment: data.worn(at, slot.attachment.as_deref()),
                blend: slot.blend.unwrap_or_default(),
            });
        }
        for (name, animation) in listed_order(std::mem::take(&mut file.animations)) {
            data.animations.push(reader.animation(name, animation, &data)?);
        }
        Ok(data)
    }

    /// What a slot shows under a name in the worn skin.
    fn worn(&self, slot: usize, name: Option<&str>) -> Option<usize> {
        let name = name?;
        [self.skin, self.default_skin].into_iter().flatten().find_map(|skin| self.skins[skin].slots[slot].get(name).copied())
    }
}
