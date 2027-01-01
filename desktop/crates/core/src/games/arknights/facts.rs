//! What the list of all versions shows of each beside what it replaces.

use std::collections::{HashMap, HashSet};

use super::{GAME, described::is_page, history, import_log, layout::ModName, service, storage};
use crate::{
    characters::directories,
    games::settings::AddedTimes,
    mods::{
        metadata::{self, read_mod_metadata},
        store,
    },
    prelude::*,
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    pub tags: Vec<String>,
    pub notes: String,
    pub author: String,
    /// The page it is from.
    pub source_url: String,
    /// Milliseconds since 1970.
    pub added_at: i64,
    /// When it was last taken into use. Nothing for one that never was, as far as is known.
    pub used_at: Option<i64>,
    pub size: u64,
    /// The import it came with.
    pub import: Option<String>,
    pub pinned: bool,
}

pub type AllFacts = HashMap<ModName, Facts>;

/// The facts of every version, or of those of one character. Files are only counted, never read.
pub fn read(only: Option<&str>, cancel: &CancelToken) -> Result<AllFacts> {
    service::ready()?;
    let library = service::paths().library;
    let mut found = match only {
        Some(name) => directories::Inventory {
            entries: directories::resolve_character_folder(name, GAME).into_iter().collect(),
            ..Default::default()
        },
        None => directories::read_character_inventory(&library, GAME)?,
    };
    let mut added = AddedTimes::open(GAME);
    let mut versions = Vec::new();
    for character in &found.entries {
        let listing = found.listings.remove(&character.root).map(|listing| listing.mods);
        let own = listing.unwrap_or_else(|| directories::mod_folders(&character.root, GAME));
        let pinned: HashSet<_> = metadata::pinned_mods(&character.display_name, GAME).into_iter().collect();
        for version in own {
            let added_at = added.get(&character.display_name, &version.mod_name, &version.path).ms;
            let facts = Facts { added_at, pinned: pinned.contains(&version.mod_name), ..Default::default() };
            versions.push((ModName::new(&character.display_name, version.mod_name), version.path, facts));
        }
    }
    let folders: Vec<_> = versions.iter().map(|(_, folder, _)| folder.clone()).collect();
    let sizes = storage::sizes_of(&folders, cancel)?;
    let (used, imports) = (used_times()?, import_log::ids()?);
    // Most versions have neither an edit nor an author's file, and are not looked up one by one.
    let described = owners_of(&["metadata", "tagsSource"])?;
    let describe = |((name, folder, facts), size): ((ModName, PathBuf, Facts), u64)| {
        let owner = store::owner(&folder);
        let mut facts = Facts {
            size,
            used_at: used.get(&owner).map(|time| *time as i64),
            import: imports.get(&owner).cloned(),
            ..facts
        };
        if described.contains(&owner) || folder.join("tags.json").exists() {
            let metadata = read_mod_metadata(&folder);
            facts.tags = metadata.tags();
            facts.notes = metadata.notes().to_owned();
            facts.author = metadata.text("author").to_owned();
            facts.source_url = Some(metadata.text("sourceUrl")).filter(|link| is_page(link)).unwrap_or_default().to_owned();
        }
        (name, facts)
    };
    let describe = &describe;
    let rows = versions.into_iter().zip(sizes).map(|row| move || describe(row)).collect();
    cancel.check()?;
    let facts = task::parallel(rows, 8).into_iter().collect();
    if let Err(error) = added.save() {
        warn!("times Mods were added: {error:#}");
    }
    Ok(facts)
}

fn used_times() -> Result<HashMap<String, f64>> {
    store::with(|database| {
        let mut rows = database.prepare_cached("SELECT owner,value FROM preferences WHERE field=? AND typeof(value)='real'")?;
        let rows = rows.query_map([history::USED], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    })
}

fn owners_of(fields: &[&str]) -> Result<HashSet<String>> {
    store::with(|database| {
        let mut owners = HashSet::new();
        let mut rows = database.prepare_cached("SELECT owner FROM preferences WHERE field=?")?;
        for field in fields {
            for owner in rows.query_map([field], |row| row.get(0))? {
                owners.insert(owner?);
            }
        }
        Ok(owners)
    })
}

/// What the user changes of one or several versions. A missing field stays as it is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Edit {
    pub author: Option<String>,
    pub source_url: Option<String>,
    pub notes: Option<String>,
    /// Replaces the tags.
    pub tags: Option<Vec<String>>,
    /// Added to, and taken from, the tags each version has.
    pub add_tags: Vec<String>,
    pub remove_tags: Vec<String>,
}

const TAG: usize = 40;
const TAGS: usize = 30;

fn clean_tags(tags: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut clean: Vec<String> = Vec::new();
    for tag in tags {
        let tag: String = tag.trim().trim_start_matches(['#', '＃']).trim().chars().take(TAG).collect();
        if !tag.is_empty() && !clean.iter().any(|known| known.eq_ignore_ascii_case(&tag)) {
            clean.push(tag);
        }
    }
    clean.truncate(TAGS);
    clean
}

/// Saves an edit of each version. What they replace stays as it is.
pub fn edit(names: &[ModName], edit: &Edit) -> Result<()> {
    let source = edit.source_url.as_deref().map(str::trim);
    ensure!(source.is_none_or(|link| link.is_empty() || is_page(link)), t!("desktop.ark.versions.badAddress"));
    let cut = |text: &str, most: usize| text.trim().chars().take(most).collect::<String>();
    store::transaction(|| {
        for name in names {
            let folder = service::resolve_mod(&name.character_name, &name.mod_name)?;
            let mut patch = Map::new();
            if let Some(author) = &edit.author {
                patch.insert("author".into(), cut(author, 80).into());
            }
            if let Some(notes) = &edit.notes {
                patch.insert("notes".into(), cut(notes, 4000).into());
            }
            if let Some(source) = source {
                patch.insert("sourceUrl".into(), source.into());
            }
            let is_removed = |tag: &String| edit.remove_tags.iter().any(|other| other.eq_ignore_ascii_case(tag));
            if let Some(tags) = &edit.tags {
                patch.insert("tags".into(), json!(clean_tags(tags.clone())));
            } else if !edit.add_tags.is_empty() || !edit.remove_tags.is_empty() {
                let own = metadata::read_mod_tags(&folder).into_iter().filter(|tag| !is_removed(tag));
                patch.insert("tags".into(), json!(clean_tags(own.chain(edit.add_tags.clone()))));
            }
            if !patch.is_empty() {
                metadata::update_metadata(&folder, patch.into())?;
            }
        }
        Ok(())
    })?;
    announce(names);
    Ok(())
}

/// Pins versions to the top of their part, or lets go of them.
pub fn pin(names: &[ModName], pinned: bool) -> Result<()> {
    let mut characters: HashMap<&str, Vec<&str>> = HashMap::new();
    for name in names {
        characters.entry(&name.character_name).or_default().push(&name.mod_name);
    }
    for (character, versions) in characters {
        let mut all = metadata::pinned_mods(character, GAME);
        all.retain(|name| !versions.contains(&name.as_str()));
        if pinned {
            all.splice(0..0, versions.iter().map(|name| (*name).to_owned()));
        }
        metadata::set_pinned_mods(character, &all, GAME)?;
    }
    announce(names);
    Ok(())
}

fn announce(names: &[ModName]) {
    use crate::desktop::notifications::{ALL_CHARACTERS, ModsChanged, notify_mods_changed};
    let first = names.first().map(|name| name.character_name.as_str());
    let same = first.filter(|first| names.iter().all(|name| name.character_name == *first));
    notify_mods_changed(ModsChanged {
        mod_name: names.first().filter(|_| names.len() == 1).map(|name| name.mod_name.clone()),
        resources_unchanged: true,
        ..ModsChanged::of(GAME, same.unwrap_or(ALL_CHARACTERS))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_are_trimmed_and_kept_once() {
        let tags = ["#夏日 ", "", "Swim", "swim", "＃ 礼服"].map(str::to_owned);
        assert_eq!(clean_tags(tags), ["夏日", "Swim", "礼服"]);
    }
}
