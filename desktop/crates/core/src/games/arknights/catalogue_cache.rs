//! The story and operator catalogues depend on the same two game lists and reader.

use std::fs;

use super::{files, service, stat};
use crate::{
    json_store,
    mods::store,
    prelude::*,
    support::{hash, js},
};

/// An update may replace the manifest without changing the displayed version.
pub(super) fn key(game: &Path) -> String {
    let stamps = ["PersistentData/Bundles", "StreamingAssets/AB/Windows"].map(|folder| {
        let list = game
            .with_file_name("Arknights_Data")
            .join(folder)
            .join("hot_update_list.json");
        let stat = stat::read(&list).ok().flatten()?;
        Some(format!(
            "{}/{}/{}/{}",
            stat.file, stat.size, stat.modified_ns, stat.changed_ns
        ))
    });
    let identity = json!([
        game.to_string_lossy().to_lowercase(),
        stamps[0],
        stamps[1],
        service::tools_stamp()
    ]);
    hash::sha256(js::stringify(&identity))[..20].to_owned()
}

pub(super) fn file(game: &Path, name: &str) -> Result<PathBuf> {
    let file = store::directory().join("cache").join("arknights").join(name);
    files::assert_outside_game(&file, Some(game))?;
    Ok(file)
}

#[derive(Serialize, Deserialize)]
struct Record {
    key: String,
    hash: String,
    data: String,
}

pub(super) fn load<T: serde::de::DeserializeOwned>(file: &Path, key: &str) -> Option<T> {
    let record: Record = serde_json::from_slice(&fs::read(file).ok()?).ok()?;
    if record.key != key || hash::sha256(&record.data) != record.hash {
        return None;
    }
    serde_json::from_str(&record.data).ok()
}

pub(super) fn save(file: &Path, key: &str, data: &Value) -> Result<()> {
    let data = js::stringify(data);
    let record = Record {
        key: key.to_owned(),
        hash: hash::sha256(&data),
        data,
    };
    json_store::write(file, &record)
}
