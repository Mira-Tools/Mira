//! What Unreal packages hold, read from their indexes: the asset ids and paths of an IoStore table (`.utoc`), or the
//! file names of a `.pak` that comes without one. The data itself is never read.
//!
//! Everything here comes from files other people made. A count or an offset is used only after it was checked against
//! the bytes that are there.

use std::{
    collections::HashMap,
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    sync::{Arc, LazyLock, Mutex, PoisonError},
    time::SystemTime,
};

pub use super::package_id::package_id;

use super::files::{self, Package};
use crate::prelude::*;

/// What an asset is, as its name and folder say.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AssetKind {
    Mesh,
    Texture,
    Material,
    Animation,
    Blueprint,
    Interface,
    Effect,
    Sound,
    Other,
    /// Only the id is known.
    #[default]
    Unnamed,
}

/// An asset in a package.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Asset {
    /// Two packages with an id in common replace the same asset, and only one of them shows.
    pub id: u64,
    /// `/Game/…`, or the path below the game's folder for a plain file. Empty when only the id is known.
    pub path: String,
    pub kind: AssetKind,
}

impl Asset {
    /// Not a plain file, which only a `.pak` can hold.
    pub fn is_package(&self) -> bool {
        self.path.is_empty() || self.path.starts_with('/')
    }
}

/// How much of a package could be read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Reading {
    Named,
    /// The author encrypted or left out the paths.
    IdsOnly,
    #[default]
    Unreadable,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Contents {
    pub reading: Reading,
    pub assets: Vec<Asset>,
}

const MAX_ENTRIES: u32 = 1_000_000;
/// The largest index that is taken into memory, and the most text its paths may add up to.
const MAX_INDEX: u64 = 32 << 20;
const MAX_PATH: usize = 2048;

/// Reads on in a slice, `None` past its end.
struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }
    /// `count` records of `size` bytes each.
    fn records(&mut self, count: u32, size: usize) -> Option<&'a [u8]> {
        self.take((count as usize).checked_mul(size)?)
    }
    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }
    fn byte(&mut self) -> Option<u8> {
        self.array().map(|[byte]| byte)
    }
    fn u32(&mut self) -> Option<u32> {
        self.array().map(u32::from_le_bytes)
    }
    fn u64(&mut self) -> Option<u64> {
        self.array().map(u64::from_le_bytes)
    }
    /// A length with the terminating zero, negative for UTF-16, and the text.
    fn text(&mut self) -> Option<String> {
        let length = i32::from_le_bytes(self.array()?);
        let count = length.unsigned_abs();
        if length < 0 {
            let units: Vec<u16> =
                self.records(count, 2)?.chunks_exact(2).map(|unit| u16::from_le_bytes([unit[0], unit[1]])).collect();
            return Some(String::from_utf16_lossy(&units).trim_end_matches('\0').to_owned());
        }
        Some(String::from_utf8_lossy(self.records(count, 1)?).trim_end_matches('\0').to_owned())
    }
}

fn read_at(file: &mut File, offset: u64, size: u64) -> Option<Vec<u8>> {
    let end = offset.checked_add(size)?;
    if size > MAX_INDEX || end > file.metadata().ok()?.len() {
        return None;
    }
    let mut bytes = vec![0; usize::try_from(size).ok()?];
    file.seek(SeekFrom::Start(offset)).ok()?;
    file.read_exact(&mut bytes).ok()?;
    Some(bytes)
}

// IoStore tables.

const TOC_MAGIC: &[u8] = b"-==--==--==--==-";
const TOC_HEADER: usize = 144;
const TOC_ENTRY: usize = 12;
const EXPORT_BUNDLE: u8 = 1;
const ENCRYPTED: u8 = 1 << 1;
const SIGNED: u8 = 1 << 2;

struct Toc {
    file: File,
    entries: Vec<u8>,
    /// Where the index of paths begins and its size, when it can be read.
    index: Option<(u64, u64)>,
}

impl Toc {
    /// The header and the ids, which are in the clear even when the rest is not.
    fn open(path: &Path) -> Option<Self> {
        let mut file = File::open(path).ok()?;
        let mut header = [0; TOC_HEADER];
        file.read_exact(&mut header).ok()?;
        let number = |at: usize| u32::from_le_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]]);
        let (start, count) = (number(20), number(24));
        if !header.starts_with(TOC_MAGIC) || !(TOC_HEADER as u32..=4096).contains(&start) || count > MAX_ENTRIES {
            return None;
        }
        let entries = read_at(&mut file, start.into(), u64::from(count) * TOC_ENTRY as u64)?;
        let flags = header[80];
        let product = |count: u32, size: u32| u64::from(count) * u64::from(size);
        let blocks = number(28);
        // Offsets and lengths, the seeds of the perfect hash, compression blocks and the names of their methods.
        let parts = [
            u64::from(start),
            product(count, TOC_ENTRY as u32 + 10),
            product(number(84), 4),
            product(number(96), 4),
            product(blocks, number(32)),
            product(number(36), number(40)),
        ];
        let mut at = parts.into_iter().fold(0, u64::saturating_add);
        if flags & SIGNED != 0 {
            let size = u32::from_le_bytes(read_at(&mut file, at, 4)?.try_into().ok()?);
            at = at.saturating_add(4 + product(size, 2)).saturating_add(product(blocks, 20));
        }
        let size = u64::from(number(48));
        let index = (flags & ENCRYPTED == 0 && size > 0).then_some((at, size));
        Some(Self { file, entries, index })
    }

    fn entry(&self, place: usize) -> Option<(u64, u8)> {
        let entry = self.entries.get(place.checked_mul(TOC_ENTRY)?..)?.first_chunk::<TOC_ENTRY>()?;
        let [id @ .., _, _, _, kind] = entry;
        Some((u64::from_le_bytes(*id), *kind))
    }

    fn ids(&self) -> impl Iterator<Item = u64> {
        let entries = (0..self.entries.len() / TOC_ENTRY).filter_map(|place| self.entry(place));
        entries.filter(|(_, kind)| *kind == EXPORT_BUNDLE).map(|(id, _)| id)
    }

    fn paths(&mut self) -> Option<Vec<(String, u32)>> {
        let (at, size) = self.index?;
        directory_index(&read_at(&mut self.file, at, size)?)
    }
}

/// The ids of the assets a table lists. Works for the tables of the game too, whose paths are encrypted.
pub(super) fn table_ids(path: &Path) -> Option<Vec<u64>> {
    Some(Toc::open(path)?.ids().collect())
}

/// The files of a directory index with the entry of the table each stands for.
fn directory_index(bytes: &[u8]) -> Option<Vec<(String, u32)>> {
    const NONE: u32 = u32::MAX;
    let mut cursor = Cursor(bytes);
    let mount = cursor.text()?;
    let mut table = |size: usize| -> Option<Vec<&[u8]>> {
        let count = cursor.u32()?;
        Some(cursor.records(count, size)?.chunks_exact(size).collect())
    };
    let (folders, files) = (table(16)?, table(12)?);
    let names = (0..cursor.u32()?).map(|_| cursor.text()).collect::<Option<Vec<_>>>()?;
    let field = |record: &[u8], place: usize| Cursor(&record[place * 4..]).u32().unwrap_or(NONE);

    let (mut found, mut length) = (Vec::with_capacity(files.len()), 0);
    let mut seen = vec![false; folders.len()];
    let mut open = vec![(0_u32, mount)];
    while let Some((place, above)) = open.pop() {
        let Some(folder) = folders.get(place as usize) else { continue };
        // Each folder is in one list only. A second visit means a loop.
        if std::mem::replace(&mut seen[place as usize], true) || above.len() > MAX_PATH {
            return None;
        }
        let path = match names.get(field(folder, 0) as usize) {
            Some(name) => format!("{above}{name}/"),
            None => above.clone(),
        };
        if field(folder, 2) != NONE {
            open.push((field(folder, 2), above));
        }
        if field(folder, 1) != NONE {
            open.push((field(folder, 1), path.clone()));
        }
        let mut next = field(folder, 3);
        while let Some(file) = files.get(next as usize) {
            let name = names.get(field(file, 0) as usize)?;
            length += path.len() + name.len();
            if found.len() == files.len() || length as u64 > MAX_INDEX {
                return None;
            }
            found.push((format!("{path}{name}"), field(file, 2)));
            next = field(file, 1);
        }
    }
    Some(found)
}

fn read_table(path: &Path) -> Option<Contents> {
    let mut toc = Toc::open(path)?;
    let mut assets: HashMap<u64, Asset> = toc.ids().map(|id| (id, Asset { id, ..Default::default() })).collect();
    let paths = toc.paths();
    let is_named = |assets: &HashMap<u64, Asset>| assets.values().all(|asset| !asset.path.is_empty());
    for (path, entry) in paths.unwrap_or_default() {
        let Some((id, EXPORT_BUNDLE)) = toc.entry(entry as usize) else { continue };
        if let (Some(asset), Some((path, _))) = (assets.get_mut(&id), asset_path(&path)) {
            asset.kind = kind_of(&path);
            asset.path = path;
        }
    }
    let reading = if is_named(&assets) { Reading::Named } else { Reading::IdsOnly };
    Some(Contents { reading, assets: in_order(assets) })
}

/// By kind and path.
pub fn sort(assets: &mut [Asset]) {
    assets.sort_by(|left, right| (left.kind, &left.path, left.id).cmp(&(right.kind, &right.path, right.id)));
}

/// The assets that several of these lists have, together for the same lists: their places and what they share.
pub fn shared<'a, L: IntoIterator<Item = &'a Asset>>(lists: impl IntoIterator<Item = L>) -> Vec<(Vec<usize>, Vec<Asset>)> {
    // By id: the asset, under its name if one of the lists gives it.
    let mut found: HashMap<u64, (&Asset, Vec<usize>)> = HashMap::new();
    for (place, list) in lists.into_iter().enumerate() {
        for asset in list {
            let (known, places) = found.entry(asset.id).or_insert((asset, Vec::new()));
            if known.path.is_empty() {
                *known = asset;
            }
            if places.last() != Some(&place) {
                places.push(place);
            }
        }
    }
    let mut shared: HashMap<Vec<usize>, Vec<Asset>> = HashMap::new();
    for (asset, places) in found.into_values().filter(|(_, places)| places.len() > 1) {
        shared.entry(places).or_default().push(asset.clone());
    }
    let mut shared: Vec<_> = shared.into_iter().collect();
    shared.iter_mut().for_each(|(_, assets)| sort(assets));
    shared.sort_by(|(left, _), (right, _)| left.cmp(right));
    shared
}

fn in_order(assets: HashMap<u64, Asset>) -> Vec<Asset> {
    let mut assets: Vec<_> = assets.into_values().collect();
    sort(&mut assets);
    assets
}

// Pak files.

const PAK_MAGIC: u32 = 0x5a6f_12e1;
/// The sizes of the block at the end by version. It begins with an encryption key's id from version 7 on, and the
/// names of compression methods follow it from version 8 on.
const PAK_FOOTERS: [(u64, std::ops::RangeInclusive<u32>); 6] =
    [(221, 8..=11), (222, 9..=9), (189, 8..=8), (61, 7..=7), (45, 4..=6), (44, 1..=3)];

struct PakIndex {
    version: u32,
    offset: u64,
    size: u64,
    /// Versions 8 come in two forms with different entries.
    short_method: bool,
}

/// Nothing for an encrypted index as well.
fn pak_index(file: &mut File) -> Option<PakIndex> {
    let length = file.metadata().ok()?.len();
    PAK_FOOTERS.into_iter().find_map(|(size, versions)| {
        let footer = read_at(file, length.checked_sub(size)?, size)?;
        let mut cursor = Cursor(&footer);
        if *versions.start() >= 7 {
            cursor.take(16)?;
        }
        let encrypted = *versions.start() >= 4 && cursor.byte()? != 0;
        if cursor.u32()? != PAK_MAGIC {
            return None;
        }
        let version = cursor.u32().filter(|version| versions.contains(version))?;
        let (offset, index) = (cursor.u64()?, cursor.u64()?);
        cursor.take(20)?;
        let frozen = size == 222 && cursor.byte()? != 0;
        let is_readable = !encrypted && !frozen;
        is_readable.then_some(PakIndex { version, offset, size: index, short_method: size == 189 })
    })
}

/// The files of a `.pak` with the folder it is mounted at.
fn pak_files(path: &Path) -> Option<Vec<String>> {
    let mut file = File::open(path).ok()?;
    let index = pak_index(&mut file)?;
    let bytes = read_at(&mut file, index.offset, index.size)?;
    let mut cursor = Cursor(&bytes);
    let mount = cursor.text()?;
    let count = cursor.u32()?;
    let mut found = Vec::new();
    if index.version >= 10 {
        // The seed, then the place, size and hash of two more indexes, each behind a word that says whether it exists.
        cursor.u64()?;
        if cursor.u32()? != 0 {
            cursor.take(36)?;
        }
        if cursor.u32()? == 0 {
            return None;
        }
        let bytes = read_at(&mut file, cursor.u64()?, cursor.u64()?)?;
        let mut cursor = Cursor(&bytes);
        let mut length = 0;
        for _ in 0..cursor.u32()? {
            let folder = cursor.text()?;
            for _ in 0..cursor.u32()? {
                let name = cursor.text()?;
                cursor.u32()?;
                length += mount.len() + folder.len() + name.len();
                if length as u64 > MAX_INDEX {
                    return None;
                }
                found.push(format!("{mount}{}{name}", folder.trim_start_matches('/')));
            }
        }
        return Some(found);
    }
    for _ in 0..count {
        let name = cursor.text()?;
        // Offset, size on disk and size in memory.
        cursor.take(24)?;
        let method = if index.short_method { cursor.byte()?.into() } else { cursor.u32()? };
        if index.version == 1 {
            cursor.u64()?;
        }
        cursor.take(20)?;
        if index.version >= 3 {
            if method != 0 {
                let blocks = cursor.u32()?;
                cursor.records(blocks, 16)?;
            }
            cursor.take(5)?;
        }
        found.push(format!("{mount}{name}"));
    }
    Some(found)
}

/// What packing tools leave in every `.pak`. It replaces nothing anyone sees.
fn is_packing_note(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    let extension = name.rsplit_once('.').map_or("", |(_, extension)| extension);
    name == "chunknames" || name.starts_with("assetregistry") || ["txt", "json", "uplugin", "uproject"].contains(&extension)
}

fn read_pak(path: &Path) -> Option<Contents> {
    let assets = pak_files(path)?.into_iter().filter(|path| !is_packing_note(path)).filter_map(|path| {
        let (path, id) = asset_path(&path)?;
        Some((id, Asset { id, kind: kind_of(&path), path }))
    });
    Some(Contents { reading: Reading::Named, assets: in_order(assets.collect()) })
}

// Names.

/// The name the game knows a file by, and its id. Nothing for the parts of an asset that lie beside its main file.
fn asset_path(raw: &str) -> Option<(String, u64)> {
    let raw = raw.replace('\\', "/");
    let path = raw.trim_start_matches("../").trim_start_matches('/');
    let extension = path.rsplit_once('.').map(|(_, extension)| extension.to_ascii_lowercase()).unwrap_or_default();
    match extension.as_str() {
        "uexp" | "ubulk" | "uptnl" | "m" => return None,
        "uasset" | "umap" => {}
        _ => return Some((path.to_owned(), package_id(&format!("file:{path}")))),
    }
    let stem = &path[..path.len() - extension.len() - 1];
    let name = match stem.split_once("/Content/") {
        // The project's own content, the engine's, and that of a plugin under its name.
        Some(("Engine", rest)) => format!("/Engine/{rest}"),
        Some((root, rest)) if root.contains("/Plugins/") => format!("/{}/{rest}", root.rsplit('/').next()?),
        Some((_, rest)) => format!("/Game/{rest}"),
        None => format!("/{stem}"),
    };
    let id = package_id(&name);
    Some((name, id))
}

/// Unreal's naming habits first, then the folder an asset lies in.
fn kind_of(path: &str) -> AssetKind {
    use AssetKind::*;
    let mut parts = path.rsplit('/');
    let name = parts.next().unwrap_or(path);
    let folder = parts.next().unwrap_or_default().to_ascii_lowercase();
    if let Some((_, extension)) = name.rsplit_once('.') {
        return match extension.to_ascii_lowercase().as_str() {
            "bnk" | "wem" | "pck" | "wav" | "ogg" => Sound,
            _ => Other,
        };
    }
    let prefix = name.split_once('_').map(|(prefix, _)| prefix.to_ascii_uppercase()).unwrap_or_default();
    match prefix.as_str() {
        "SK" | "SKM" | "SM" => return Mesh,
        "T" | "TX" | "TC" | "RT" => return Texture,
        "M" | "MI" | "MIT" | "MIC" | "MF" | "ML" | "MPC" => return Material,
        "A" | "AS" | "AM" | "ABP" | "PPABP" | "BS" | "ANIM" => return Animation,
        "WBP" | "UI" | "UMG" => return Interface,
        "NS" | "NE" | "P" | "FX" | "VFX" => return Effect,
        "BP" | "BPC" | "CDA" | "PDA" | "DA" | "DT" | "ST" | "SG" => return Blueprint,
        "SC" | "SW" | "AK" => return Sound,
        _ => {}
    }
    match folder.as_str() {
        "texture" | "textures" => Texture,
        "material" | "materials" => Material,
        "mesh" | "meshes" => Mesh,
        "anim" | "anims" | "animation" | "animations" => Animation,
        "effect" | "effects" | "niagara" | "vfx" => Effect,
        "audio" | "sound" | "sounds" | "wwiseaudio" => Sound,
        "ui" | "umg" | "widgets" => Interface,
        _ => Other,
    }
}

// What was read already.

type Stamp = Option<(u64, SystemTime)>;

fn stamp(file: &Path) -> Stamp {
    let data = fs::metadata(file).ok()?;
    Some((data.len(), data.modified().ok()?))
}

/// What a package of the folder holds. Read once and again when its files change.
pub fn contents(root: &Path, package: &Package) -> Arc<Contents> {
    type Known = HashMap<PathBuf, ([Stamp; 2], Arc<Contents>)>;
    const KEPT: usize = 4096;
    static KNOWN: LazyLock<Mutex<Known>> = LazyLock::new(Default::default);
    let known = || KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    let part = |extension: &str| package.files.get(extension).map(|file| root.join(file));
    let (table, pak) = (part(".utoc"), part(".pak"));
    let Some(key) = table.clone().or_else(|| pak.clone()) else { return Arc::default() };
    let stamps = [&table, &pak].map(|file| file.as_deref().and_then(stamp));
    if let Some((_, contents)) = known().get(&key).filter(|(of, _)| *of == stamps) {
        return contents.clone();
    }
    let read = match (&table, &pak) {
        // The `.pak` beside a table may bring plain files along.
        (Some(table), pak) => read_table(table).map(|mut contents| {
            contents.assets.extend(pak.as_deref().and_then(read_pak).unwrap_or_default().assets);
            contents
        }),
        (None, Some(pak)) => read_pak(pak),
        (None, None) => None,
    };
    let contents = Arc::new(read.unwrap_or_default());
    let mut known = known();
    if known.len() >= KEPT {
        known.clear();
    }
    known.insert(key, (stamps, contents.clone()));
    contents
}

/// The packages that go into the game from a Mod, with what they hold. A file stands for the package it is part of.
pub fn of_mod(source: &Path) -> Vec<(Package, Arc<Contents>)> {
    let (folder, packages) = match files::package_of(source) {
        Some(package) => (source.parent().unwrap_or(source), vec![package]),
        None => (source, files::in_game(source)),
    };
    let read = |package: Package| {
        let contents = contents(folder, &package);
        (package, contents)
    };
    packages.into_iter().filter(|package| package.complete).map(read).collect()
}

/// Small packages in the real formats, for tests.
#[cfg(test)]
pub(crate) mod samples {
    use super::*;

    fn text(text: &str) -> Vec<u8> {
        let mut bytes = (text.len() as i32 + 1).to_le_bytes().to_vec();
        bytes.extend(text.as_bytes());
        bytes.push(0);
        bytes
    }

    fn words(words: &[u32]) -> Vec<u8> {
        words.iter().flat_map(|word| word.to_le_bytes()).collect()
    }

    /// A table with these assets of the game and an index of their paths, one folder below the other.
    pub fn table(paths: &[&str]) -> Vec<u8> {
        const NONE: u32 = u32::MAX;
        let (mut folders, mut files, mut names) = (vec![[NONE; 4]], Vec::new(), Vec::new());
        for (entry, path) in paths.iter().enumerate() {
            let mut parts: Vec<_> = path.trim_start_matches("/Game/").split('/').collect();
            let file = format!("{}.uasset", parts.pop().unwrap());
            let mut place = 0;
            for part in parts {
                names.push(part.to_owned());
                let next = folders.len();
                folders.push([names.len() as u32 - 1, NONE, folders[place][1], NONE]);
                folders[place][1] = next as u32;
                place = next;
            }
            names.push(file);
            // The first entry of the table is that of the container.
            files.push([names.len() as u32 - 1, folders[place][3], entry as u32 + 1]);
            folders[place][3] = files.len() as u32 - 1;
        }
        let mut index = text("../../../SilverPalace/Content/");
        index.extend(words(&[folders.len() as u32]));
        folders.iter().for_each(|folder| index.extend(words(folder)));
        index.extend(words(&[files.len() as u32]));
        files.iter().for_each(|file| index.extend(words(file)));
        index.extend(words(&[names.len() as u32]));
        names.iter().for_each(|name| index.extend(text(name)));
        let mut bytes = ids(&paths.iter().map(|path| package_id(path)).collect::<Vec<_>>());
        bytes[48..52].copy_from_slice(&(index.len() as u32).to_le_bytes());
        bytes.extend(index);
        bytes
    }

    /// A table that only lists ids.
    pub fn ids(ids: &[u64]) -> Vec<u8> {
        let count = ids.len() + 1;
        let mut bytes = vec![0; TOC_HEADER];
        bytes[..16].copy_from_slice(TOC_MAGIC);
        bytes[20..24].copy_from_slice(&(TOC_HEADER as u32).to_le_bytes());
        bytes[24..28].copy_from_slice(&(count as u32).to_le_bytes());
        bytes[80] = 8;
        for (id, kind) in [(99, 6)].into_iter().chain(ids.iter().map(|id| (*id, EXPORT_BUNDLE))) {
            bytes.extend(id.to_le_bytes());
            bytes.extend([0, 0, 0, kind]);
        }
        bytes.extend(vec![0; count * 10]);
        bytes
    }

    /// A `.pak` of version 11, or of version 3 for `old`, with nothing but the names of these files.
    pub fn pak(files: &[&str], old: bool) -> Vec<u8> {
        let mount = text("../../../SilverPalace/");
        let count = words(&[files.len() as u32]);
        let (mut bytes, version) = (Vec::new(), if old { 3 } else { 11 });
        if old {
            bytes.extend(mount.iter().chain(&count));
            for file in files {
                bytes.extend(text(file));
                bytes.extend([0; 24 + 4 + 20 + 5]);
            }
        } else {
            let start = mount.len() + 4 + 8 + 4 + 4 + 36;
            let mut names = count.clone();
            for file in files {
                let (folder, name) = file.rsplit_once('/').unwrap();
                names.extend(text(&format!("{folder}/")).into_iter().chain(words(&[1])).chain(text(name)).chain(words(&[0])));
            }
            bytes.extend(mount.iter().chain(&count));
            bytes.extend([0; 12]);
            bytes.extend(words(&[1, start as u32, 0, names.len() as u32, 0]));
            bytes.extend([0; 20]);
            bytes.extend(names);
        }
        let size = bytes.len() as u64;
        if !old {
            bytes.extend([0; 17]);
        }
        bytes.extend(words(&[PAK_MAGIC, version]).into_iter().chain(0_u64.to_le_bytes()).chain(size.to_le_bytes()));
        bytes.extend([0; 20]);
        if !old {
            bytes.extend([0; 160]);
        }
        bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::test_files::write;

    const BODY: &str = "/Game/ArtRes/CharRes/Hero/Alf/Default/Role/Meshes/Combat/SK_AlfDefault_C_Body01";
    const SKIN: &str = "/Game/ArtRes/CharRes/Hero/Alf/Default/Role/Textures/T_AlfDefault_Skin01_A_D";

    fn read(folder: &Path) -> Vec<(String, Reading, Vec<(String, AssetKind)>)> {
        let assets = |contents: &Contents| contents.assets.iter().map(|asset| (asset.path.clone(), asset.kind)).collect();
        of_mod(folder).iter().map(|(package, contents)| (package.name.clone(), contents.reading, assets(contents))).collect()
    }

    #[test]
    fn a_table_gives_names_and_kinds_and_only_ids_when_the_author_hid_them() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        for (name, table) in [("A_P", samples::table(&[SKIN, BODY, "/Game/Mine/thing"])), ("B_P", samples::ids(&[7]))] {
            write(root, &format!("{name}.utoc"), table);
            write(root, &format!("{name}.ucas"), "");
            write(root, &format!("{name}.pak"), samples::pak(&["Content/x/notes.txt"], false));
        }
        let named = [(BODY, AssetKind::Mesh), (SKIN, AssetKind::Texture), ("/Game/Mine/thing", AssetKind::Other)];
        let named = named.map(|(path, kind)| (path.to_owned(), kind)).to_vec();
        assert_eq!(read(root), [
            ("A_P".into(), Reading::Named, named),
            ("B_P".into(), Reading::IdsOnly, vec![(String::new(), AssetKind::Unnamed)]),
        ]);
        assert_eq!(table_ids(&root.join("A_P.utoc")).unwrap(), [package_id(SKIN), package_id(BODY), package_id("/Game/Mine/thing")]);
        // Read again only once the file is another one.
        write(root, "B_P.utoc", samples::table(&[SKIN]));
        assert_eq!(read(root)[1].1, Reading::Named);
    }

    #[test]
    fn a_pak_without_a_table_is_read_by_its_own_index() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let files = ["Content/WwiseAudio/Windows/10.bnk", "Content/UI/WBP_A.uasset", "Content/UI/WBP_A.uexp"];
        write(root, "new_P.pak", samples::pak(&files, false));
        write(root, "old_P.pak", samples::pak(&files, true));
        write(root, "secret_P.pak", "encrypted");
        let expected = vec![
            ("/Game/UI/WBP_A".to_owned(), AssetKind::Interface),
            ("SilverPalace/Content/WwiseAudio/Windows/10.bnk".to_owned(), AssetKind::Sound),
        ];
        assert_eq!(read(root), [
            ("new_P".into(), Reading::Named, expected.clone()),
            ("old_P".into(), Reading::Named, expected),
            ("secret_P".into(), Reading::Unreadable, Vec::new()),
        ]);
        // The same asset, whichever form it comes in.
        assert_eq!(of_mod(root)[0].1.assets[0].id, package_id("/Game/UI/WBP_A"));
    }

    #[test]
    fn damaged_files_are_refused_without_a_crash() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("x");
        let good = [samples::table(&[SKIN, BODY]), samples::pak(&["Content/a.ini"], false), samples::pak(&["Content/a.ini"], true)];
        for bytes in good {
            for at in 0..bytes.len() {
                for value in [0xff, 0x80, bytes[at] ^ 1] {
                    let mut bytes = bytes.clone();
                    bytes[at] = value;
                    fs::write(&file, &bytes).unwrap();
                    let _ = (read_table(&file), read_pak(&file));
                }
                fs::write(&file, &bytes[..at]).unwrap();
                let _ = (read_table(&file), read_pak(&file));
            }
        }
        // A folder that contains itself.
        let mut index = Vec::new();
        for word in [1, 0, 1, u32::MAX, 0, u32::MAX, u32::MAX, 0, 0] {
            index.extend(u32::to_le_bytes(word));
        }
        assert!(directory_index(&index).is_none());
    }

    #[test]
    fn paths_become_the_names_the_game_uses() {
        let name = |path: &str| asset_path(path).map(|(name, _)| name);
        assert_eq!(name("../../../SilverPalace/Content/UI/WBP_A.uasset").unwrap(), "/Game/UI/WBP_A");
        assert_eq!(name(r"..\..\..\Engine\Content\Maps\Entry.umap").unwrap(), "/Engine/Maps/Entry");
        assert_eq!(name("../../../SilverPalace/Plugins/Fx/Spark/Content/NS_A.uasset").unwrap(), "/Spark/NS_A");
        assert_eq!(name("../../../SilverPalace/Content/UI/WBP_A.uexp"), None);
        assert_eq!(kind_of("/Game/x/Materials/Skin"), AssetKind::Material);
        assert_eq!(kind_of("/Game/x/SK_Hair"), AssetKind::Mesh);
        assert_eq!(kind_of("/Game/x/hair"), AssetKind::Other);
    }
}
