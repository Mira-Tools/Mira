//! The enlarged pictures the game shows, found for pictures a preview shows already.
//!
//! The plain picture never waits for this. The tools say under which name the texture store keeps
//! the enlarged version of a picture; what the store does not have yet is for the enlarging
//! service, see [`enhance`](crate::games::arknights::enhance).

use super::*;
use crate::games::arknights::{
    enhance::EnhancePage,
    quality::{self, HdMode, Quality},
    resource_groups::logical_key,
    service,
};

/// Where the enlarged version of a picture is.
#[derive(Clone, Debug, PartialEq)]
pub enum Enlarged {
    /// The game shows the picture as it is.
    Never,
    /// A finished texture, and the name it is kept under.
    Ready { key: String, file: PathBuf, size: [u32; 2] },
    /// It can be made.
    Missing(Box<EnhancePage>),
}

/// A picture whose enlarged version is asked for.
#[derive(Clone, Debug)]
pub struct Wanted {
    pub page: Page,
    /// The bundle it is of, when the picture does not say so itself.
    pub bundle: String,
    /// The atlas it belongs to.
    pub atlas: Option<PathBuf>,
}

/// The file of a finished texture.
pub fn stored_file(key: &str) -> Option<PathBuf> {
    let is_key = key.len() == 64 && key.bytes().all(|byte| byte.is_ascii_hexdigit());
    is_key.then(|| service::paths().root.join("Textures").join(&key[..2]).join(format!("{key}.bct")))
}

/// How the game shows a part of this source after the next build: with the chosen enlargement, or
/// plain. `part` is the part's key or its bundle.
pub fn mode_of(quality: &Quality, source: &PreviewSource, part: &str) -> HdMode {
    let is_wanted = match source {
        PreviewSource::Mod { .. } => true,
        PreviewSource::File { .. } => false,
        // What several Mods make together comes out of the build as it is.
        source if source.is_effective() => false,
        _ => {
            let own = part.starts_with("chararts/char_") || part.starts_with("skinpack/char_");
            own && service::original_hd()
        }
    };
    if is_wanted && quality::permits(quality, part) { quality.mode } else { HdMode::Off }
}

/// Finds the enlarged versions of pictures. Waits for the tools, but computes nothing.
pub fn find(wanted: &[Wanted], mode: HdMode) -> Result<Vec<Enlarged>> {
    if mode == HdMode::Off || wanted.is_empty() || !service::supports_capability("texture-rows-v1") {
        return Ok(vec![Enlarged::Never; wanted.len()]);
    }
    let service::Paths { root, game, .. } = service::paths();
    let pages: Vec<_> = wanted
        .iter()
        .map(|own| {
            let from = own.page.from.clone().unwrap_or_default();
            let bundle = from["game"].as_str().unwrap_or(&own.bundle);
            json!({
                "bundle": logical_key(bundle).unwrap_or_default(), "target": own.page.target, "source": from,
                "atlas": own.atlas, "atlasPage": 0,
            })
        })
        .collect();
    let request = json!({ "action": "texture-rows", "runtime": root, "gamePath": game, "mode": mode, "pages": pages });
    let mut answer = super::super::preview_worker::request(request, Priority::Prefetch)?;
    let rows = answer["rows"].as_array_mut().map(std::mem::take).unwrap_or_default();
    ensure!(rows.len() == wanted.len(), t!("arknights.errors.workerFailed"));
    rows.into_iter()
        .map(|mut row| {
            if row.is_null() {
                return Ok(Enlarged::Never);
            }
            let is_there = row["available"] == true;
            if let Value::Object(row) = &mut row {
                row.remove("available");
            }
            let row = EnhancePage::deserialize(row)?;
            let file = stored_file(&row.key).context(t!("arknights.errors.workerFailed"))?;
            Ok(if is_there {
                Enlarged::Ready { size: [row.to_width, row.to_height], key: row.key, file }
            } else {
                Enlarged::Missing(Box::new(row))
            })
        })
        .collect()
}
