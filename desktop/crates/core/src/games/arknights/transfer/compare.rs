//! Which versions are on the phone, here, or in both places.

use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
    fs,
    sync::Arc,
};

use super::{
    super::{
        files,
        identity::{self, Known},
        layout::{self, ModName},
        library::Category,
        names::Names,
        placement, service,
    },
    client::RemoteMod,
};
use crate::{
    mods::{metadata, store},
    prelude::*,
    support::collate,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Side {
    #[default]
    Phone,
    Here,
    Both,
}

/// A line of the comparison.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    /// The phone's id of the version, or [`ModName::id`] of one that is only here.
    pub id: String,
    pub side: Side,
    pub name: String,
    pub author: String,
    /// The operator, or what kind of thing it is.
    pub group: String,
    /// The part, with the item it is of where that is no operator.
    pub part: String,
    pub size: u64,
    pub in_use: bool,
    pub remote: Option<Arc<RemoteMod>>,
    pub version: Option<ModName>,
    /// The untouched bundle of a version that is only here, the first of several. Several versions
    /// can come from one, which is sent once. Nothing for a version made of pictures.
    pub bundle: Option<PathBuf>,
    /// Why it cannot be sent.
    pub problem: Option<String>,
}

/// How much is transferred for these entries.
pub fn total_size<'a>(entries: impl IntoIterator<Item = &'a Entry>) -> u64 {
    let mut bundles = HashSet::new();
    let counted = entries.into_iter().filter(|entry| entry.bundle.as_ref().is_none_or(|bundle| bundles.insert(bundle)));
    counted.map(|entry| entry.size).sum()
}

impl RemoteMod {
    /// Its parts by the names both managers use.
    fn tokens(&self) -> Vec<String> {
        if self.bundle.is_empty() {
            return Vec::new();
        }
        let bundle = self.bundle.to_lowercase();
        if self.parts.is_empty() {
            return vec![format!("{bundle}|*")];
        }
        self.parts.iter().map(|part| format!("{bundle}|{part}")).collect()
    }

    /// The keys of its parts here.
    pub(super) fn part_keys(&self) -> Vec<String> {
        self.tokens().iter().filter_map(|token| identity::part_key(token)).collect()
    }
}

/// Where a part is listed: its group, and its name in there.
pub(super) fn described(key: &str, names: &Names) -> (String, String) {
    let place = placement::place(key, names, "");
    match (place.category, place.part) {
        (Category::Operators, part) => (place.item, part.unwrap_or_default()),
        (category, Some(part)) => (category.folder().into(), format!("{} · {part}", place.item)),
        (category, None) => (category.folder().into(), place.item),
    }
}

/// The versions here with what tells whether the phone has them too.
struct Library {
    versions: Vec<Known>,
    /// The versions of each bundle.
    by_bundle: HashMap<String, Vec<usize>>,
    hashes: HashMap<String, String>,
}

impl Library {
    fn read() -> Result<Self> {
        service::ready()?;
        let library = service::paths().library;
        let versions: Vec<Known> = identity::by_part(&library)?.into_values().flatten().collect();
        let mut by_bundle: HashMap<String, Vec<usize>> = HashMap::new();
        for (index, version) in versions.iter().enumerate() {
            let bundle = version.part.split("::").next().unwrap_or_default();
            by_bundle.entry(bundle.to_owned()).or_default().push(index);
        }
        Ok(Self { versions, by_bundle, hashes: identity::known_source_hashes()? })
    }

    /// Whether a version here came from the same bundle. A hash is only taken of a file that has
    /// the size one of the phone's had.
    fn is_same(&self, version: &Known, remote: &RemoteMod) -> bool {
        let is_theirs = |hash: &str| {
            [&remote.source, &remote.sha1].into_iter().any(|own| !own.is_empty() && own.eq_ignore_ascii_case(hash))
        };
        if let Some(hash) = self.hashes.get(&store::owner(&version.folder)) {
            return is_theirs(hash);
        }
        let size = identity::source_bundle(&version.folder).and_then(|file| Some(fs::metadata(file).ok()?.len()));
        size.is_some_and(|size| [remote.source_size, remote.size].contains(&size))
            && identity::source_hash(&version.folder).is_some_and(|hash| is_theirs(&hash))
    }

    /// The versions here that are one of the phone's.
    fn counterparts(&self, remote: &RemoteMod) -> Vec<usize> {
        let tokens = remote.tokens();
        let shares = |version: &Known| {
            let own = identity::exchange_parts(&version.part);
            remote.parts.is_empty() || own.iter().any(|part| tokens.contains(part) || part.ends_with("|*"))
        };
        let candidates = self.by_bundle.get(&remote.bundle.to_lowercase()).into_iter().flatten().copied();
        candidates.filter(|index| shares(&self.versions[*index]) && self.is_same(&self.versions[*index], remote)).collect()
    }
}

/// A version that is only here, with what would be sent of it.
fn own_entry(version: &Known) -> Entry {
    let metadata = metadata::read_mod_metadata(&version.folder);
    let ModName { character_name, mod_name } = &version.name;
    let shown = Some(metadata.display_name()).filter(|name| !name.is_empty());
    let bundles = identity::source_bundles(&version.folder);
    let (size, problem) = match bundles.as_slice() {
        [_, ..] => (bundles.iter().filter_map(|bundle| Some(fs::metadata(bundle).ok()?.len())).sum(), None),
        [] => {
            let found = files::inspect(&version.folder).ok();
            let size = found.as_ref().map_or(0, |found| found.resources.iter().map(|file| file.size).sum());
            // AMR puts pictures into the bundles of operators only.
            let art = ["chararts/", "skinpack/"].iter().any(|start| version.part.starts_with(start));
            let pictures = found.is_some_and(|found| found.resources.iter().any(|file| file.extension == ".png"));
            (size, (!art || !pictures).then(|| t!("desktop.ark.transfer.onlyHere")))
        }
    };
    Entry {
        id: version.name.id(),
        side: Side::Here,
        name: shown.unwrap_or_else(|| layout::version_label(mod_name)).to_owned(),
        author: metadata.text("author").to_owned(),
        group: character_name.clone(),
        part: layout::part_label(mod_name),
        size,
        in_use: version.enabled,
        version: Some(version.name.clone()),
        bundle: bundles.into_iter().next(),
        problem,
        ..Default::default()
    }
}

fn remote_entry(remote: Arc<RemoteMod>, same: Option<&Known>, names: &Names) -> Entry {
    let places: Vec<_> = remote.part_keys().iter().map(|key| described(key, names)).collect();
    let (group, mut part) = places.first().cloned().unwrap_or_else(|| (Category::Other.folder().into(), remote.file.clone()));
    if places.len() > 1 {
        part = t!("desktop.ark.transfer.severalParts", part = part, count = places.len());
    }
    Entry {
        id: remote.id.clone(),
        side: if same.is_some() { Side::Both } else { Side::Phone },
        name: if remote.name.is_empty() { remote.file.clone() } else { remote.name.clone() },
        author: remote.author.clone(),
        group,
        part,
        size: remote.size,
        in_use: remote.in_use,
        version: same.map(|known| known.name.clone()),
        remote: Some(remote),
        ..Default::default()
    }
}

/// Operators by name, then the other kinds of things.
fn order(left: &Entry, right: &Entry) -> Ordering {
    let kind = |entry: &Entry| Category::of_folder(&entry.group).map_or(-1, |category| {
        Category::ALL.iter().position(|known| *known == category).unwrap_or_default() as i32
    });
    (kind(left).cmp(&kind(right)))
        .then_with(|| collate::compare(&left.group, &right.group))
        .then_with(|| collate::compare_natural(&left.part, &right.part))
        .then_with(|| collate::compare_natural(&left.name, &right.name))
}

/// Everything the phone and this library have, in the order of a list.
pub(super) fn compare(remote: Vec<RemoteMod>) -> Result<Vec<Entry>> {
    let (library, names) = (Library::read()?, service::names());
    let mut shared = HashSet::new();
    let mut entries: Vec<Entry> = remote
        .into_iter()
        .map(|version| {
            let same = library.counterparts(&version);
            shared.extend(same.iter().copied());
            remote_entry(Arc::new(version), same.first().map(|index| &library.versions[*index]), &names)
        })
        .collect();
    let own = library.versions.iter().enumerate().filter(|(index, _)| !shared.contains(index));
    entries.extend(own.map(|(_, version)| own_entry(version)));
    entries.sort_by(order);
    Ok(entries)
}
