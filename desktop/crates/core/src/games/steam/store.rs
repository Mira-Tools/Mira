//! The Steam store is only consulted when the user views an unbound game's settings.
//! The installed bridge, background sync and game launches depend only on local data.
use super::bridge::{SteamCandidate, SteamGameStatus};
use crate::{games::definitions, net, prelude::*};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

fn normalized(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

#[derive(Deserialize)]
struct Results {
    items: Vec<Item>,
}
#[derive(Deserialize)]
struct Item {
    id: u32,
    name: String,
    #[serde(rename = "type")]
    kind: String,
}
#[derive(Deserialize)]
struct Answer {
    success: bool,
    data: Option<Details>,
}
#[derive(Deserialize)]
struct Details {
    steam_appid: u32,
    name: String,
    #[serde(rename = "type")]
    kind: String,
    platforms: Platforms,
    release_date: Release,
}
#[derive(Deserialize)]
struct Platforms {
    windows: bool,
}
#[derive(Deserialize)]
struct Release {
    coming_soon: bool,
}

fn read<T: serde::de::DeserializeOwned>(url: &str) -> Result<T> {
    let bytes = net::get(url).timeout(Duration::from_secs(4)).no_redirects().bytes(2 << 20)?;
    Ok(serde_json::from_slice(&bytes)?)
}

fn details(id: u32) -> Result<Option<SteamCandidate>> {
    let mut data: HashMap<String, Answer> =
        read(&format!("https://store.steampowered.com/api/appdetails?appids={id}&l=english"))?;
    Ok(data
        .remove(&id.to_string())
        .filter(|item| item.success)
        .and_then(|item| item.data)
        .filter(|d| d.steam_appid == id && d.kind == "game" && d.platforms.windows && !d.release_date.coming_soon)
        .map(|d| SteamCandidate { app_id: id, name: d.name, ..Default::default() }))
}

fn matches(results: Results, titles: &[String]) -> Vec<u32> {
    let mut ids = Vec::new();
    for item in results.items {
        if item.id != 0 && item.kind == "app" && titles.contains(&normalized(&item.name)) && !ids.contains(&item.id) {
            ids.push(item.id);
        }
    }
    ids
}

fn search(game: &definitions::GameDefinition) -> Result<Vec<SteamCandidate>> {
    let english = game.id.replace('-', " ");
    let names = [normalized(&english), normalized(game.name), normalized(game.short_name)];
    let mut url = net::Url::parse("https://store.steampowered.com/api/storesearch/")?;
    let mut ids = Vec::new();
    for (lang, title) in [("english", english.as_str()), ("schinese", game.name)] {
        url.query_pairs_mut().clear().append_pair("term", title).append_pair("l", lang);
        let results = matches(read(url.as_str())?, &names);
        ids.extend(results);
        if !ids.is_empty() || names[0] == names[1] {
            break;
        }
    }
    // A generic or very common name should be resolved by an explicit store link.
    if ids.len() > 4 {
        return Ok(Vec::new());
    }
    let mut found = Vec::new();
    for id in ids {
        if let Some(item) = details(id)? {
            found.push(item)
        }
    }
    Ok(found)
}

type Cache = HashMap<&'static str, (Instant, Vec<SteamCandidate>)>;
static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Default::default);

fn lookup(def: &'static definitions::GameDefinition, refresh: bool) -> Result<Vec<SteamCandidate>> {
    let cache = || CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if !refresh
        && let Some((at, items)) = cache().get(def.id)
        && at.elapsed() < Duration::from_secs(3600)
    {
        return Ok(items.clone());
    }
    let result = search(def)?;
    cache().insert(def.id, (Instant::now(), result.clone()));
    Ok(result)
}

pub(super) fn suggest(game: &mut SteamGameStatus, refresh: bool) {
    if game.metadata_ready {
        return;
    }
    if let Some(id) = game.app_id {
        match details(id) {
            Ok(Some(info)) => game.steam_name = Some(info.name),
            Ok(None) => game.metadata_error = Some(t!("settings.steam.noWindowsGame")),
            Err(_) => game.store_unavailable = true,
        }
        return;
    }
    // Custom game names may be private. Search their local cache only, unless the user supplies an AppID.
    let Some(def) = definitions::builtin_game(&game.game_id) else { return };
    if !game.candidates.is_empty() {
        return;
    }
    match lookup(def, refresh) {
        Ok(items) => {
            if let [one] = items.as_slice() {
                game.app_id = Some(one.app_id);
                game.steam_name = Some(one.name.clone());
            }
            game.choice_required = items.len() > 1;
            game.candidates = items;
        }
        Err(error) => {
            warn!("Steam store search for {}: {error:#}", def.id);
            game.store_unavailable = true;
        }
    }
}

/// Accept an AppID or the game's official store URL, including a localized title and tracking query.
pub fn parse_app_id(text: &str) -> Option<u32> {
    let text = text.trim();
    let id = if let Ok(url) = net::Url::parse(text) {
        if !matches!(url.scheme(), "http" | "https") || url.host_str() != Some("store.steampowered.com") {
            return None;
        }
        let mut parts = url.path_segments()?;
        if parts.next()? != "app" {
            return None;
        }
        parts.next()?.parse::<u32>().ok()?
    } else {
        text.parse::<u32>().ok()?
    };
    (id != 0).then_some(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn store_matches_only_full_titles_and_accepts_official_links() {
        let input = r#"{"items":[{"id":7,"name":"Star: Port","type":"app"},{"id":8,"name":"Star Port Soundtrack","type":"app"},{"id":9,"name":"Star Port","type":"bundle"},{"id":10,"name":"Star Port 2","type":"app"}]}"#;
        assert_eq!(matches(serde_json::from_str(input).unwrap(), &[normalized("star-port")]), [7]);
        assert_eq!(parse_app_id("https://store.steampowered.com/app/7/Star_Port/?l=schinese"), Some(7));
        assert_eq!(parse_app_id(" 7 "), Some(7));
        for wrong in ["0", "-1", "https://example.org/app/7", "https://store.steampowered.com/sub/7", "7/.."] {
            assert_eq!(parse_app_id(wrong), None);
        }
    }
}
