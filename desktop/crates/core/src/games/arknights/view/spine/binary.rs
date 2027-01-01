//! Binary skeletons of Spine 3.8, as the game keeps them.
//!
//! The files come from Mods: every count is checked against what is left of the file before room
//! is made for it.

use indexmap::IndexMap;

use super::file::*;
use crate::prelude::*;

const BLENDS: [Blend; 4] = [Blend::Normal, Blend::Additive, Blend::Multiply, Blend::Screen];
const INHERITS: [Inherit; 5] = [
    Inherit::Normal,
    Inherit::OnlyTranslation,
    Inherit::NoRotationOrReflection,
    Inherit::NoScale,
    Inherit::NoScaleOrReflection,
];

struct Input<'a> {
    rest: &'a [u8],
    strings: Vec<String>,
    /// The file has what only the editor needs.
    nonessential: bool,
}

/// How many of each there are, for the places that name them.
#[derive(Default)]
struct Counts {
    bones: usize,
    slots: usize,
    ik: usize,
    transform: usize,
    path: usize,
}

fn choice<T: Copy>(choices: &[T], at: u32) -> Result<T> {
    choices.get(at as usize).copied().context("Invalid choice in a skeleton")
}

/// Reads fields one after the other, in the order they are named.
macro_rules! numbers {
    ($input:ident, $own:ident, $($field:ident),+) => { $($own.$field = Some($input.number()?);)+ };
}

impl<'a> Input<'a> {
    fn take(&mut self, size: usize) -> Result<&'a [u8]> {
        let (own, rest) = self.rest.split_at_checked(size).context("A skeleton ends early")?;
        self.rest = rest;
        Ok(own)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        let (own, rest) = self.rest.split_first_chunk::<N>().context("A skeleton ends early")?;
        self.rest = rest;
        Ok(*own)
    }

    fn byte(&mut self) -> Result<u8> {
        Ok(self.array::<1>()?[0])
    }

    fn flag(&mut self) -> Result<bool> {
        Ok(self.byte()? != 0)
    }

    fn number(&mut self) -> Result<f64> {
        let value = f32::from_be_bytes(self.array()?);
        Ok(if value.is_finite() { value.into() } else { 0. })
    }

    fn singles(&mut self, count: usize) -> Result<Vec<f32>> {
        let bytes = self.take(count.checked_mul(4).context("Invalid count in a skeleton")?)?;
        let value = |bytes: &[u8; 4]| f32::from_be_bytes(*bytes);
        Ok(bytes.as_chunks::<4>().0.iter().map(value).map(|value| if value.is_finite() { value } else { 0. }).collect())
    }

    fn integer(&mut self) -> Result<u32> {
        let mut value = 0u32;
        for shift in (0..35).step_by(7) {
            let byte = self.byte()?;
            value |= u32::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                break;
            }
        }
        Ok(value)
    }

    /// How many things of at least `size` bytes follow.
    fn count(&mut self, size: usize) -> Result<usize> {
        let count = self.integer()? as usize;
        ensure!(count.saturating_mul(size) <= self.rest.len(), "Invalid count in a skeleton");
        Ok(count)
    }

    fn list<T>(&mut self, size: usize, mut read: impl FnMut(&mut Self) -> Result<T>) -> Result<Vec<T>> {
        let count = self.count(size)?;
        (0..count).map(|_| read(self)).collect()
    }

    fn text(&mut self) -> Result<Option<String>> {
        // The length counts one more, so that a missing text differs from an empty one.
        let Some(size) = (self.integer()? as usize).checked_sub(1) else { return Ok(None) };
        Ok(Some(String::from_utf8_lossy(self.take(size)?).into_owned()))
    }

    fn name(&mut self) -> Result<String> {
        Ok(self.text()?.unwrap_or_default())
    }

    /// A text of the list at the start of the file.
    fn string(&mut self) -> Result<Option<String>> {
        let Some(at) = (self.integer()? as usize).checked_sub(1) else { return Ok(None) };
        self.strings.get(at).cloned().map(Some).context("Invalid text in a skeleton")
    }

    fn place(&mut self, count: usize) -> Result<Ref> {
        let at = self.integer()? as usize;
        ensure!(at < count, "Invalid reference in a skeleton");
        Ok(Ref::At(at))
    }

    fn places(&mut self, count: usize) -> Result<Vec<Ref>> {
        self.list(1, |input| input.place(count))
    }

    fn color(&mut self) -> Result<Color> {
        Ok(self.array::<4>()?.into())
    }

    /// Alpha comes first and says nothing.
    fn dark(&mut self) -> Result<Color> {
        let [_, red, green, blue] = self.array()?;
        Ok([red, green, blue, 255].into())
    }

    fn vertices(&mut self, points: usize) -> Result<Vec<f64>> {
        if !self.flag()? {
            return Ok(self.singles(points.saturating_mul(2))?.into_iter().map(f64::from).collect());
        }
        ensure!(points <= self.rest.len(), "Invalid count in a skeleton");
        let mut values = Vec::with_capacity(points * 9);
        for _ in 0..points {
            let bones = self.count(13)?;
            values.push(bones as f64);
            for _ in 0..bones {
                values.push(f64::from(self.integer()?));
                for _ in 0..3 {
                    values.push(self.number()?);
                }
            }
        }
        Ok(values)
    }

    fn shorts(&mut self) -> Result<Vec<u16>> {
        let count = self.count(2)?;
        Ok(self.take(count * 2)?.as_chunks::<2>().0.iter().map(|bytes| u16::from_be_bytes(*bytes)).collect())
    }

    /// The colour an outline has in the editor.
    fn paint(&mut self) -> Result<()> {
        if self.nonessential {
            self.take(4)?;
        }
        Ok(())
    }

    fn points(&mut self, own: &mut AttachmentFile) -> Result<()> {
        own.vertex_count = self.count(1)?;
        own.vertices = self.vertices(own.vertex_count)?;
        Ok(())
    }

    fn attachment(&mut self, key: &str, counts: &Counts) -> Result<AttachmentFile> {
        let mut own = AttachmentFile { name: self.string()?.filter(|name| name != key), ..AttachmentFile::default() };
        let kind = self.byte()?;
        own.r#type = Some(match kind {
            0 => AttachmentType::Region,
            1 | 5 => AttachmentType::Hidden,
            2 => AttachmentType::Mesh,
            3 => AttachmentType::LinkedMesh,
            4 => AttachmentType::Path,
            6 => AttachmentType::Clipping,
            _ => bail!("Unknown attachment in a skeleton"),
        });
        match kind {
            0 => {
                own.path = self.string()?;
                numbers!(self, own, rotation, x, y, scale_x, scale_y, width, height);
                own.color = self.color()?;
            }
            1 => {
                self.points(&mut own)?;
                self.paint()?;
            }
            2 => {
                own.path = self.string()?;
                own.color = self.color()?;
                let count = self.count(8)?;
                own.uvs = self.singles(count * 2)?;
                own.triangles = self.shorts()?;
                own.vertices = self.vertices(count)?;
                self.integer()?;
                if self.nonessential {
                    self.shorts()?;
                    self.take(8)?;
                }
            }
            3 => {
                own.path = self.string()?;
                own.color = self.color()?;
                own.skin = self.string()?;
                own.parent = self.string()?;
                own.deform = Some(self.flag()?);
                if self.nonessential {
                    self.take(8)?;
                }
            }
            4 => {
                own.closed = Some(self.flag()?);
                own.constant_speed = Some(self.flag()?);
                self.points(&mut own)?;
                own.lengths = self.singles(own.vertex_count / 3)?;
                self.paint()?;
            }
            5 => {
                self.take(12)?;
                self.paint()?;
            }
            _ => {
                own.end = Some(self.place(counts.slots)?);
                self.points(&mut own)?;
                self.paint()?;
            }
        }
        Ok(own)
    }

    fn skin(&mut self, is_default: bool, counts: &Counts) -> Result<Option<SkinFile>> {
        let mut skin = SkinFile { name: "default".into(), ..SkinFile::default() };
        if !is_default {
            skin.name = self.string()?.unwrap_or_default();
            skin.bones = self.places(counts.bones)?;
            skin.ik = self.places(counts.ik)?;
            skin.transform = self.places(counts.transform)?;
            skin.path = self.places(counts.path)?;
        }
        let slots = self.count(2)?;
        if is_default && slots == 0 {
            return Ok(None);
        }
        for _ in 0..slots {
            let slot = self.place(counts.slots)?;
            let mut entries = IndexMap::new();
            for _ in 0..self.count(3)? {
                let key = self.string()?.unwrap_or_default();
                let attachment = self.attachment(&key, counts)?;
                entries.insert(key, attachment);
            }
            skin.attachments.0.push((slot, entries));
        }
        Ok(Some(skin))
    }

    fn curve(&mut self) -> Result<CurveFile> {
        Ok(match self.byte()? {
            1 => CurveFile::Stepped,
            2 => {
                let first = self.number()?;
                CurveFile::Bezier(first, Some([self.number()?, self.number()?, self.number()?]))
            }
            _ => CurveFile::Linear,
        })
    }

    /// Keys with a curve behind each but the last one.
    fn keys<K: Keyed>(&mut self, size: usize, mut read: impl FnMut(&mut Self) -> Result<K>) -> Result<Vec<K>> {
        let count = self.count(size)?;
        let mut keys = Vec::with_capacity(count);
        for at in 1..=count {
            let mut key = read(self)?;
            if at < count {
                key.set_curve(self.curve()?);
            }
            keys.push(key);
        }
        Ok(keys)
    }

    fn slot_timelines(&mut self, own: &mut SlotTimelines) -> Result<()> {
        for _ in 0..self.count(2)? {
            match self.byte()? {
                0 => {
                    own.attachment = self.list(5, |input| {
                        let mut key = AttachmentKey::default();
                        numbers!(input, key, time);
                        key.name = input.string()?;
                        Ok(key)
                    })?;
                }
                1 => {
                    own.color = self.keys(8, |input| {
                        let mut key = ColorKey::default();
                        numbers!(input, key, time);
                        key.color = input.color()?;
                        Ok(key)
                    })?;
                }
                2 => {
                    own.two_color = self.keys(12, |input| {
                        let mut key = TwoColorKey::default();
                        numbers!(input, key, time);
                        (key.light, key.dark) = (input.color()?, input.dark()?);
                        Ok(key)
                    })?;
                }
                _ => bail!("Unknown timeline of a slot in a skeleton"),
            }
        }
        Ok(())
    }

    fn bone_timelines(&mut self, own: &mut BoneTimelines) -> Result<()> {
        for _ in 0..self.count(2)? {
            let kind = self.byte()?;
            if kind == 0 {
                own.rotate = self.keys(8, |input| {
                    let mut key = RotateKey::default();
                    numbers!(input, key, time, angle);
                    Ok(key)
                })?;
                continue;
            }
            let keys = self.keys(12, |input| {
                let mut key = VectorKey::default();
                numbers!(input, key, time, x, y);
                Ok(key)
            })?;
            match kind {
                1 => own.translate = keys,
                2 => own.scale = keys,
                3 => own.shear = keys,
                _ => bail!("Unknown timeline of a bone in a skeleton"),
            }
        }
        Ok(())
    }

    fn ik_keys(&mut self, keys: &mut Vec<IkKey>) -> Result<()> {
        *keys = self.keys(15, |input| {
            let mut key = IkKey::default();
            numbers!(input, key, time, mix, softness);
            key.bend_positive = Some(input.byte()? < 128);
            key.compress = Some(input.flag()?);
            key.stretch = Some(input.flag()?);
            Ok(key)
        })?;
        Ok(())
    }

    fn transform_keys(&mut self, keys: &mut Vec<MixKey>) -> Result<()> {
        *keys = self.keys(20, |input| {
            let mut key = MixKey::default();
            numbers!(input, key, time, rotate_mix, translate_mix, scale_mix, shear_mix);
            Ok(key)
        })?;
        Ok(())
    }

    fn path_timelines(&mut self, own: &mut PathTimelines) -> Result<()> {
        for _ in 0..self.count(2)? {
            match self.byte()? {
                0 => {
                    own.position = self.keys(8, |input| {
                        let mut key = PathKey::default();
                        numbers!(input, key, time, position);
                        Ok(key)
                    })?;
                }
                1 => {
                    own.spacing = self.keys(8, |input| {
                        let mut key = PathKey::default();
                        numbers!(input, key, time, spacing);
                        Ok(key)
                    })?;
                }
                2 => {
                    own.mix = self.keys(12, |input| {
                        let mut key = MixKey::default();
                        numbers!(input, key, time, rotate_mix, translate_mix);
                        Ok(key)
                    })?;
                }
                _ => bail!("Unknown timeline of a path in a skeleton"),
            }
        }
        Ok(())
    }

    fn deform_timelines(&mut self, own: &mut IndexMap<String, Vec<DeformKey>>) -> Result<()> {
        for _ in 0..self.count(2)? {
            let name = self.string()?.unwrap_or_default();
            let keys = self.keys(5, |input| {
                let mut key = DeformKey::default();
                numbers!(input, key, time);
                let count = input.count(4)?;
                if count > 0 {
                    key.offset = Some(f64::from(input.integer()?));
                    key.vertices = input.singles(count)?;
                }
                Ok(key)
            })?;
            own.insert(name, keys);
        }
        Ok(())
    }

    /// Timelines by what they belong to. What is named twice keeps the last of each kind.
    fn timelines<T: Default>(&mut self, count: usize, read: impl Fn(&mut Self, &mut T) -> Result<()>) -> Result<Listed<T>> {
        let mut found = IndexMap::<Ref, T>::new();
        for _ in 0..self.count(2)? {
            let place = self.place(count)?;
            read(self, found.entry(place).or_default())?;
        }
        Ok(Listed(found.into_iter().collect()))
    }

    fn animation(&mut self, counts: &Counts, skins: usize, events: &[(String, bool)]) -> Result<AnimationFile> {
        let deform = |input: &mut Self, slots: &mut Listed<IndexMap<String, Vec<DeformKey>>>| {
            slots.0.extend(input.timelines(counts.slots, Self::deform_timelines)?.0);
            Ok(())
        };
        Ok(AnimationFile {
            slots: self.timelines(counts.slots, Self::slot_timelines)?,
            bones: self.timelines(counts.bones, Self::bone_timelines)?,
            ik: self.timelines(counts.ik, Self::ik_keys)?,
            transform: self.timelines(counts.transform, Self::transform_keys)?,
            path: self.timelines(counts.path, Self::path_timelines)?,
            deform: self.timelines(skins, deform)?,
            draw_order: self.list(5, |input| {
                let mut key = OrderKey::default();
                numbers!(input, key, time);
                let offsets = input.list(2, |input| {
                    // A move to the back is written as the large number it wraps around to.
                    Ok(OrderOffset { slot: input.place(counts.slots)?, offset: i64::from(input.integer()? as i32) })
                })?;
                key.offsets = Some(offsets).filter(|offsets| !offsets.is_empty());
                Ok(key)
            })?,
            events: self.list(10, |input| {
                let mut key = EventKey::default();
                numbers!(input, key, time);
                let (name, audible) = events.get(input.integer()? as usize).context("Invalid reference in a skeleton")?;
                key.name.clone_from(name);
                input.integer()?;
                input.take(4)?;
                if input.flag()? {
                    input.text()?;
                }
                if *audible {
                    input.take(8)?;
                }
                Ok(key)
            })?,
        })
    }
}

/// Reads a whole file. What follows the last animation means that the layout is another one.
pub(super) fn read(data: &[u8]) -> Result<SkeletonFile> {
    ensure!(data.len() <= LARGEST, "A skeleton is too large");
    let mut input = Input { rest: data, strings: Vec::new(), nonessential: false };
    input.text()?;
    let spine = input.name()?;
    check_version(&spine)?;
    input.take(16)?;
    input.nonessential = input.flag()?;
    if input.nonessential {
        input.take(4)?;
        input.text()?;
        input.text()?;
    }
    input.strings = input.list(1, Input::name)?;
    let mut file = SkeletonFile { header: Header { spine }, ..SkeletonFile::default() };

    let count = input.count(35)?;
    for at in 0..count {
        let mut bone = BoneFile { name: input.name()?, ..BoneFile::default() };
        if at > 0 {
            bone.parent = Some(input.place(at)?);
        }
        numbers!(input, bone, rotation, x, y, scale_x, scale_y, shear_x, shear_y, length);
        bone.transform = Some(choice(&INHERITS, input.integer()?)?);
        bone.skin = Some(input.flag()?);
        input.paint()?;
        file.bones.push(bone);
    }
    let mut counts = Counts { bones: file.bones.len(), ..Counts::default() };

    file.slots = input.list(12, |input| {
        let (name, bone, color) = (input.name()?, input.place(counts.bones)?, input.color()?);
        let is_plain = input.rest.starts_with(&[0xff; 4]);
        let dark = Some(input.dark()?).filter(|_| !is_plain);
        let attachment = input.string()?;
        Ok(SlotFile { name, bone, color, dark, attachment, blend: Some(choice(&BLENDS, input.integer()?)?) })
    })?;
    counts.slots = file.slots.len();

    file.ik = input.list(10, |input| {
        let mut own = IkFile { name: input.name()?, order: Some(input.integer()?.into()), ..IkFile::default() };
        own.skin = Some(input.flag()?);
        (own.bones, own.target) = (input.places(counts.bones)?, input.place(counts.bones)?);
        numbers!(input, own, mix, softness);
        own.bend_positive = Some(input.byte()? < 128);
        own.compress = Some(input.flag()?);
        own.stretch = Some(input.flag()?);
        own.uniform = Some(input.flag()?);
        Ok(own)
    })?;
    counts.ik = file.ik.len();
    file.transform = input.list(40, |input| {
        let mut own = TransformFile { name: input.name()?, order: Some(input.integer()?.into()), ..TransformFile::default() };
        own.skin = Some(input.flag()?);
        (own.bones, own.target) = (input.places(counts.bones)?, input.place(counts.bones)?);
        (own.local, own.relative) = (Some(input.flag()?), Some(input.flag()?));
        numbers!(input, own, rotation, x, y, scale_x, scale_y, shear_y, rotate_mix, translate_mix, scale_mix, shear_mix);
        Ok(own)
    })?;
    counts.transform = file.transform.len();
    file.path = input.list(20, |input| {
        let mut own = PathFile { name: input.name()?, order: Some(input.integer()?.into()), ..PathFile::default() };
        own.skin = Some(input.flag()?);
        (own.bones, own.target) = (input.places(counts.bones)?, input.place(counts.slots)?);
        own.position_mode = Some(choice(&["fixed", "percent"], input.integer()?)?.into());
        own.spacing_mode = Some(choice(&["length", "fixed", "percent"], input.integer()?)?.into());
        own.rotate_mode = Some(choice(&["tangent", "chain", "chainScale"], input.integer()?)?.into());
        numbers!(input, own, rotation, position, spacing, rotate_mix, translate_mix);
        Ok(own)
    })?;
    counts.path = file.path.len();

    file.skins.extend(input.skin(true, &counts)?);
    for _ in 0..input.count(6)? {
        file.skins.extend(input.skin(false, &counts)?);
    }
    let events = input.list(8, |input| {
        let name = input.string()?.unwrap_or_default();
        input.integer()?;
        input.take(4)?;
        input.text()?;
        let audible = input.text()?.is_some();
        if audible {
            input.take(8)?;
        }
        Ok((name, audible))
    })?;
    for _ in 0..input.count(9)? {
        let name = input.name()?;
        let animation = input.animation(&counts, file.skins.len(), &events)?;
        file.animations.insert(name, animation);
    }
    ensure!(input.rest.is_empty(), "A skeleton has trailing data");
    Ok(file)
}
