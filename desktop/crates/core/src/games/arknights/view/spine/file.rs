//! What a skeleton file says, before names and places are looked up. Spine's JSON export is read
//! into these as it is; [`super::binary`] fills the same ones.

use std::fmt;

use indexmap::IndexMap;
use serde::de::{self, Deserializer, MapAccess, SeqAccess, Visitor};

use crate::prelude::*;

/// Skeletons of Mods are read into memory whole.
pub(super) const LARGEST: usize = 64 << 20;

/// A bone, slot, skin or constraint: by its name in JSON, by its place in a binary skeleton.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Deserialize)]
#[serde(from = "String")]
pub(super) enum Ref {
    Name(String),
    At(usize),
}

impl From<String> for Ref {
    fn from(name: String) -> Self {
        Self::Name(name)
    }
}

impl Default for Ref {
    fn default() -> Self {
        Self::Name(String::new())
    }
}

/// An object of JSON whose keys name something else of the file.
pub(super) struct Listed<T>(pub Vec<(Ref, T)>);

impl<T> Default for Listed<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Listed<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        // Of a key that is there twice the last one counts.
        let entries = IndexMap::<String, T>::deserialize(deserializer)?;
        Ok(Self(entries.into_iter().map(|(name, value)| (Ref::Name(name), value)).collect()))
    }
}

/// Red, green, blue and alpha from 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(from = "String")]
pub(super) struct Color(pub [f64; 4]);

impl Default for Color {
    fn default() -> Self {
        Self([1.; 4])
    }
}

impl From<[u8; 4]> for Color {
    fn from(bytes: [u8; 4]) -> Self {
        Self(bytes.map(|byte| f64::from(byte) / 255.))
    }
}

impl From<String> for Color {
    /// `rrggbbaa`. What is missing counts as `f`, what is no digit as 0.
    fn from(text: String) -> Self {
        if text.is_empty() {
            return Self::default();
        }
        let digit = |at: usize| {
            let digit = text.as_bytes().get(at).map_or('f', |byte| char::from(*byte));
            digit.to_digit(16).unwrap_or_default() as u8
        };
        std::array::from_fn(|at| digit(at * 2) * 16 + digit(at * 2 + 1)).into()
    }
}

/// The second colour of a slot. An empty text is none.
fn tint<'de, D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Option<Color>, D::Error> {
    let text = Option::<String>::deserialize(deserializer)?;
    Ok(text.filter(|text| !text.is_empty()).map(Color::from))
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct SkeletonFile {
    pub bones: Vec<BoneFile>,
    pub slots: Vec<SlotFile>,
    pub ik: Vec<IkFile>,
    pub transform: Vec<TransformFile>,
    pub path: Vec<PathFile>,
    #[serde(deserialize_with = "skins")]
    pub skins: Vec<SkinFile>,
    pub animations: IndexMap<String, AnimationFile>,
    #[serde(rename = "skeleton")]
    pub header: Header,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct Header {
    /// The version of Spine that wrote the file.
    pub spine: String,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct BoneFile {
    pub name: String,
    pub parent: Option<Ref>,
    pub length: Option<f64>,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub rotation: Option<f64>,
    pub scale_x: Option<f64>,
    pub scale_y: Option<f64>,
    pub shear_x: Option<f64>,
    pub shear_y: Option<f64>,
    pub transform: Option<Inherit>,
    pub skin: Option<bool>,
}

/// What a bone takes over from its parent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Inherit {
    OnlyTranslation,
    NoRotationOrReflection,
    NoScale,
    NoScaleOrReflection,
    #[default]
    #[serde(other)]
    Normal,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct SlotFile {
    pub name: String,
    pub bone: Ref,
    pub color: Color,
    #[serde(deserialize_with = "tint")]
    pub dark: Option<Color>,
    pub attachment: Option<String>,
    pub blend: Option<Blend>,
}

/// How a slot is laid over what is behind it. Colours are premultiplied.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Blend {
    /// `source + target · (1 − source alpha)`
    #[default]
    Normal,
    /// `source + target`
    Additive,
    /// `source · target + target · (1 − source alpha)`
    Multiply,
    /// `source + target · (1 − source)`
    Screen,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct IkFile {
    pub name: String,
    pub order: Option<f64>,
    pub skin: Option<bool>,
    pub bones: Vec<Ref>,
    pub target: Ref,
    pub mix: Option<f64>,
    pub softness: Option<f64>,
    pub bend_positive: Option<bool>,
    pub compress: Option<bool>,
    pub stretch: Option<bool>,
    pub uniform: Option<bool>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct TransformFile {
    pub name: String,
    pub order: Option<f64>,
    pub skin: Option<bool>,
    pub bones: Vec<Ref>,
    pub target: Ref,
    pub local: Option<bool>,
    pub relative: Option<bool>,
    pub rotation: Option<f64>,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub scale_x: Option<f64>,
    pub scale_y: Option<f64>,
    pub shear_y: Option<f64>,
    pub rotate_mix: Option<f64>,
    pub translate_mix: Option<f64>,
    pub scale_mix: Option<f64>,
    pub shear_mix: Option<f64>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct PathFile {
    pub name: String,
    pub order: Option<f64>,
    pub skin: Option<bool>,
    pub bones: Vec<Ref>,
    pub target: Ref,
    pub position_mode: Option<String>,
    pub spacing_mode: Option<String>,
    pub rotate_mode: Option<String>,
    pub rotation: Option<f64>,
    pub position: Option<f64>,
    pub spacing: Option<f64>,
    pub rotate_mix: Option<f64>,
    pub translate_mix: Option<f64>,
}

pub(super) type AttachmentsFile = Listed<IndexMap<String, AttachmentFile>>;

#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct SkinFile {
    pub name: String,
    pub bones: Vec<Ref>,
    pub ik: Vec<Ref>,
    pub transform: Vec<Ref>,
    pub path: Vec<Ref>,
    pub attachments: AttachmentsFile,
}

/// Skins are a list since 3.8; earlier exports have an object of attachments by name.
fn skins<'de, D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Vec<SkinFile>, D::Error> {
    struct Skins;
    impl<'de> Visitor<'de> for Skins {
        type Value = Vec<SkinFile>;
        fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str("skins")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, sequence: A) -> std::result::Result<Self::Value, A::Error> {
            Vec::deserialize(de::value::SeqAccessDeserializer::new(sequence))
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<Self::Value, A::Error> {
            let mut skins = Vec::new();
            while let Some((name, attachments)) = map.next_entry()? {
                skins.push(SkinFile { name, attachments, ..Default::default() });
            }
            Ok(skins)
        }
        fn visit_unit<E>(self) -> std::result::Result<Self::Value, E> {
            Ok(Vec::new())
        }
    }
    deserializer.deserialize_any(Skins)
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum AttachmentType {
    #[default]
    Region,
    Mesh,
    LinkedMesh,
    Path,
    Clipping,
    /// Bounding boxes and points do not draw.
    #[serde(other)]
    Hidden,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct AttachmentFile {
    pub r#type: Option<AttachmentType>,
    pub name: Option<String>,
    pub path: Option<String>,
    pub color: Color,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub rotation: Option<f64>,
    pub scale_x: Option<f64>,
    pub scale_y: Option<f64>,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub uvs: Vec<f32>,
    pub triangles: Vec<u16>,
    pub vertices: Vec<f64>,
    pub vertex_count: usize,
    pub parent: Option<String>,
    pub skin: Option<String>,
    pub deform: Option<bool>,
    pub closed: Option<bool>,
    pub constant_speed: Option<bool>,
    pub lengths: Vec<f32>,
    pub end: Option<Ref>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct AnimationFile {
    pub slots: Listed<SlotTimelines>,
    pub bones: Listed<BoneTimelines>,
    pub ik: Listed<Vec<IkKey>>,
    pub transform: Listed<Vec<MixKey>>,
    #[serde(alias = "paths")]
    pub path: Listed<PathTimelines>,
    pub deform: Listed<Listed<IndexMap<String, Vec<DeformKey>>>>,
    #[serde(rename = "drawOrder", alias = "draworder")]
    pub draw_order: Vec<OrderKey>,
    pub events: Vec<EventKey>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct SlotTimelines {
    pub attachment: Vec<AttachmentKey>,
    pub color: Vec<ColorKey>,
    pub two_color: Vec<TwoColorKey>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct BoneTimelines {
    pub rotate: Vec<RotateKey>,
    pub translate: Vec<VectorKey>,
    pub scale: Vec<VectorKey>,
    pub shear: Vec<VectorKey>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct PathTimelines {
    pub position: Vec<PathKey>,
    pub spacing: Vec<PathKey>,
    pub mix: Vec<MixKey>,
}

#[derive(Default)]
pub(super) enum CurveFile {
    #[default]
    Linear,
    Stepped,
    /// The first value and the other three, unless they are written beside it.
    Bezier(f64, Option<[f64; 3]>),
}

impl<'de> Deserialize<'de> for CurveFile {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        struct Curve;
        impl<'de> Visitor<'de> for Curve {
            type Value = CurveFile;
            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a curve")
            }
            fn visit_str<E>(self, text: &str) -> std::result::Result<Self::Value, E> {
                Ok(if text == "stepped" { CurveFile::Stepped } else { CurveFile::Linear })
            }
            fn visit_f64<E: de::Error>(self, value: f64) -> std::result::Result<Self::Value, E> {
                Ok(CurveFile::Bezier(value, None))
            }
            fn visit_u64<E: de::Error>(self, value: u64) -> std::result::Result<Self::Value, E> {
                self.visit_f64(value as f64)
            }
            fn visit_i64<E: de::Error>(self, value: i64) -> std::result::Result<Self::Value, E> {
                self.visit_f64(value as f64)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut sequence: A) -> std::result::Result<Self::Value, A::Error> {
                let mut values: Vec<f64> = Vec::with_capacity(4);
                while let Some(value) = sequence.next_element()? {
                    values.push(value);
                }
                let rest = values.get(1..4).and_then(|rest| rest.try_into().ok());
                Ok(CurveFile::Bezier(values.first().copied().unwrap_or(0.), rest))
            }
            fn visit_unit<E>(self) -> std::result::Result<Self::Value, E> {
                Ok(CurveFile::Linear)
            }
        }
        deserializer.deserialize_any(Curve)
    }
}

/// When a key is and how the values run on from it.
pub(super) struct Key<'a> {
    pub time: Option<f64>,
    pub curve: &'a CurveFile,
    /// The last three values of a curve that is written as four numbers.
    pub rest: [Option<f64>; 3],
}

pub(super) trait Keyed {
    fn key(&self) -> Key<'_>;
    fn set_curve(&mut self, curve: CurveFile);
}

/// Keys with what is set at them. The common fields are written out in each: flattening them
/// would copy every number once more.
macro_rules! keys {
    ($($name:ident { $($field:ident: $kind:ty),* $(,)? })*) => {
        $(
            #[derive(Default, Deserialize)]
            #[serde(rename_all = "camelCase", default)]
            pub(super) struct $name {
                pub time: Option<f64>,
                pub curve: CurveFile,
                c2: Option<f64>,
                c3: Option<f64>,
                c4: Option<f64>,
                $(pub $field: $kind,)*
            }
            impl Keyed for $name {
                fn key(&self) -> Key<'_> {
                    Key { time: self.time, curve: &self.curve, rest: [self.c2, self.c3, self.c4] }
                }
                fn set_curve(&mut self, curve: CurveFile) {
                    self.curve = curve;
                }
            }
        )*
    };
}

keys! {
    AttachmentKey { name: Option<String> }
    ColorKey { color: Color }
    TwoColorKey { light: Color, dark: Color }
    RotateKey { angle: Option<f64> }
    VectorKey { x: Option<f64>, y: Option<f64> }
    IkKey { mix: Option<f64>, softness: Option<f64>, bend_positive: Option<bool>, compress: Option<bool>, stretch: Option<bool> }
    MixKey { rotate_mix: Option<f64>, translate_mix: Option<f64>, scale_mix: Option<f64>, shear_mix: Option<f64> }
    PathKey { position: Option<f64>, spacing: Option<f64> }
    DeformKey { offset: Option<f64>, vertices: Vec<f32> }
    OrderKey { offsets: Option<Vec<OrderOffset>> }
}

#[derive(Deserialize)]
pub(super) struct OrderOffset {
    pub slot: Ref,
    pub offset: i64,
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct EventKey {
    pub time: Option<f64>,
    pub name: String,
}

/// Some exports carry the version of a newer editor and still have the layout of 3.8.
pub(super) fn check_version(version: &str) -> Result<()> {
    let is_known = ["3.8", "4.3"].iter().any(|known| {
        version.strip_prefix(known).is_some_and(|rest| {
            rest.is_empty() || rest.strip_prefix('.').is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|byte| byte.is_ascii_digit()))
        })
    });
    ensure!(is_known, "Unsupported Spine version {}", if version.is_empty() { "?" } else { version });
    Ok(())
}

/// Whether a file of a newer version uses nothing that 3.8 does not have.
fn has_old_layout(file: &Value) -> bool {
    let object = |value: &Value| value.as_object().cloned().unwrap_or_default();
    let only = |value: &Value, names: &[&str]| object(value).keys().all(|key| names.contains(&key.as_str()));
    file["skeleton"].get("referenceScale").is_none()
        && ["physics", "constraints"].iter().all(|name| file.get(name).is_none())
        && object(&file["animations"]).values().all(|animation| {
            ["attachments", "physics"].iter().all(|name| animation.get(name).is_none())
                && object(&animation["slots"]).values().all(|slot| only(slot, &["attachment", "color", "twoColor"]))
                && object(&animation["bones"]).values().all(|bone| {
                    only(bone, &["rotate", "translate", "scale", "shear"])
                        && bone["rotate"].as_array().into_iter().flatten().all(|key| key.get("value").is_none())
                })
        })
}

/// Reads a skeleton in either form. A file may hold JSON whatever it is called.
pub(super) fn read(data: &[u8]) -> Result<SkeletonFile> {
    ensure!(data.len() <= LARGEST, "A skeleton is too large");
    let text = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data).trim_ascii_start();
    if !text.starts_with(b"{") {
        return super::binary::read(data);
    }
    let file: SkeletonFile = serde_json::from_slice(text)?;
    check_version(&file.header.spine)?;
    if file.header.spine.starts_with('4') {
        ensure!(has_old_layout(&serde_json::from_slice(text)?), "Unsupported Spine timeline layout {}", file.header.spine);
    }
    Ok(file)
}
