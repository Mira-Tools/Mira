//! What somebody else wrote down about a version: AMR over the network, or the list in an
//! archive.

use super::{identity, thumbnails};
use crate::{
    mods::{metadata, preview_gallery, store, store::StoreValue},
    prelude::*,
};

/// A picture counts as an older drawing of the manager: one it draws itself takes its place, and
/// it stays where there is nothing to draw.
const OLDER_DRAWING: f64 = 1.;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Description {
    pub name: String,
    pub author: String,
    pub note: String,
    pub tags: Vec<String>,
    pub link: String,
    /// The SHA-1 of the bundle the version was cut from elsewhere.
    pub source: String,
    pub picture: Option<Vec<u8>>,
}

pub(crate) fn is_sha1(text: &str) -> bool {
    text.len() == 40 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn cut(text: &str, most: usize) -> String {
    text.trim().chars().take(most).collect()
}

/// The format of a picture by its first bytes.
fn format_of(picture: &[u8]) -> Option<&'static str> {
    match picture {
        [0x89, b'P', b'N', b'G', ..] => Some("png"),
        [0xff, 0xd8, 0xff, ..] => Some("jpg"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("webp"),
        _ => None,
    }
}

impl Description {
    /// Writes it to the versions an import made of it.
    pub fn apply(&self, versions: &[PathBuf]) {
        for version in versions {
            if let Err(error) = self.write(version) {
                warn!("the description of {} was not kept: {error:#}", version.display());
            }
        }
    }

    fn write(&self, version: &Path) -> Result<()> {
        let mut fields = Map::new();
        let mut note = |field: &str, text: String| {
            if !text.is_empty() {
                fields.insert(field.into(), text.into());
            }
        };
        note("author", cut(&self.author, 120));
        note("notes", cut(&self.note, 4000));
        note("sourceUrl", if is_page(&self.link) { self.link.clone() } else { String::new() });
        // The folder has the name already, unless a folder cannot be called that.
        let name = cut(&self.name, 120);
        note("displayName", if folder_name(&name) == name { String::new() } else { name });
        let tags: Vec<_> = self.tags.iter().map(|tag| cut(tag, 60)).filter(|tag| !tag.is_empty()).take(50).collect();
        if !tags.is_empty() {
            fields.insert("tags".into(), json!(tags));
        }
        if !fields.is_empty() {
            metadata::update_metadata(version, fields.into())?;
        }
        if is_sha1(&self.source) {
            identity::remember_source_hash(version, &self.source.to_lowercase())?;
        }
        self.offer_picture(version)
    }

    fn offer_picture(&self, version: &Path) -> Result<()> {
        let Some((picture, format)) = self.picture.as_ref().and_then(|picture| Some((picture, format_of(picture)?))) else {
            return Ok(());
        };
        let owner = store::owner(version);
        let drawn = matches!(store::get(&owner, thumbnails::MARK)?, Some(StoreValue::Number(_)));
        let chosen = store::text(&owner, "selection")?.is_some_and(|selection| !selection.is_empty());
        if !drawn && !chosen {
            preview_gallery::set_custom_image(version, picture, format, Some(OLDER_DRAWING))?;
        }
        Ok(())
    }
}

/// An address a browser can open.
pub(crate) fn is_page(link: &str) -> bool {
    link.len() <= 2000 && url::Url::parse(link).is_ok_and(|url| matches!(url.scheme(), "http" | "https"))
}

/// The name as a folder can have it.
pub fn folder_name(name: &str) -> String {
    super::placement::safe_name(name, "Mod")
}
