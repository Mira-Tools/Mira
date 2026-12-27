//! Read Steam's catalogue once per detection batch. Ignore unrelated records and never
//! associate a game solely because it shares a generic launcher filename.
use super::{appinfo, manifest, parse};
use crate::model::*;
use anyhow::{Result, ensure};
use std::{
    cell::OnceCell,
    fs,
    path::{Path, PathBuf},
};

struct Entry {
    app_id: u32,
    name: String,
    names: Vec<String>,
    executable: String,
}

#[derive(Default)]
pub struct Catalog(OnceCell<Vec<Entry>>);

fn key(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn entry(id: u32, info: &serde_json::Value) -> Option<Entry> {
    let (name, exe) = appinfo::game(info)?;
    let mut names = vec![key(name)];
    if let Some(localized) = info["common"]["name_localized"].as_object() {
        names.extend(localized.values().filter_map(|s| s.as_str()).map(key));
    }
    Some(Entry {
        app_id: id,
        name: name.to_owned(),
        names,
        executable: exe.replace('/', "\\"),
    })
}

impl Catalog {
    pub fn candidates(&self, root: &Path, req: &GameRequest) -> Vec<Candidate> {
        let entries = self.0.get_or_init(|| {
            let mut found = Vec::new();
            let _ = appinfo::visit_games(root, |id, info| {
                if let Some(game) = entry(id, info) {
                    found.push(game)
                }
            });
            found
        });
        let names: Vec<_> = req
            .names
            .iter()
            .map(|n| key(n))
            .filter(|s| !s.is_empty())
            .collect();
        let mut executables = req.executables.clone();
        for file in [req.game.as_ref(), req.client.as_ref()]
            .into_iter()
            .flatten()
        {
            if let Some(name) = file.file_name().and_then(|n| n.to_str()) {
                executables.push(name.into());
            }
        }
        let mut found = Vec::new();
        for game in entries {
            let Ok(profile) = Profile::get(&req.game_id, game.app_id) else {
                continue;
            };
            let title = game.names.iter().any(|n| names.contains(n));
            let exe = Path::new(&game.executable);
            let Some(file) = exe.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            // The manifest can establish a match even if Mira and Steam use different regional
            // names. A generic filename alone can never do so.
            let installed = [req.game.as_deref(), req.client.as_deref()]
                .into_iter()
                .flatten()
                .filter(|path| named(path, file) && path.is_file())
                .any(|path| {
                    native_folder(root, profile, &game.executable)
                        .ok()
                        .flatten()
                        .is_some_and(|dir| same(path, &dir.join(exe)))
                });
            let related = executables.iter().any(|n| file.eq_ignore_ascii_case(n))
                && !matches!(
                    file.to_ascii_lowercase().as_str(),
                    "launcher.exe"
                        | "game.exe"
                        | "client.exe"
                        | "start.exe"
                        | "client-win64-shipping.exe"
                );
            if (!title && !installed && !related)
                || profile.validate_executable(&game.executable).is_err()
            {
                continue;
            }
            found.push(Candidate {
                app_id: game.app_id,
                name: game.name.clone(),
                executable: game.executable.clone(),
                exact: title || installed,
            });
        }
        found.sort_by_key(|c| (!c.exact, c.app_id));
        found.dedup_by_key(|c| c.app_id);
        found
    }
}

pub fn select(candidates: &[Candidate]) -> Option<u32> {
    match candidates {
        [one] if one.exact => Some(one.app_id),
        _ => None,
    }
}

/// For a real Steam install the existing file is Steam's starter. The manager must leave
/// both it and the manifest in place, including when the user removes the binding.
pub fn native_folder(steam: &Path, profile: Profile, exe: &str) -> Result<Option<PathBuf>> {
    if !profile.generic() {
        return Ok(None);
    }
    let acf = manifest(steam, profile)?;
    if !acf.is_file() {
        return Ok(None);
    }
    let data = parse(&fs::read_to_string(&acf)?)?;
    let app = &data["appstate"];
    ensure!(
        app["appid"] == profile.app_id.to_string(),
        "Steam 安装记录与条目不匹配"
    );
    let name = app["installdir"].as_str().unwrap_or_default();
    ensure!(valid_folder(name), "Steam 游戏目录无效");
    let folder = acf.with_file_name("common").join(name);
    if name.eq_ignore_ascii_case(&profile.directory()) {
        return Ok(None);
    }
    ensure!(
        folder.join(profile.validate_executable(exe)?).is_file(),
        "Steam 版游戏缺少启动文件，请先在 Steam 检查已安装文件"
    );
    Ok(Some(folder))
}

pub fn valid_folder(name: &str) -> bool {
    !name.is_empty()
        && !name.ends_with(['.', ' '])
        && !name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|'])
        && !name.chars().any(char::is_control)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_resolved_library_path_matches_across_names_but_another_copy_does_not() -> Result<()> {
        let root = tempfile::tempdir()?;
        let apps = root.path().join("steamapps");
        let path = apps.join(r"common\English Name\Game.exe");
        fs::create_dir_all(path.parent().unwrap())?;
        fs::write(&path, [])?;
        fs::write(
            apps.join("appmanifest_999.acf"),
            r#""AppState" { "appid" "999" "installdir" "English Name" }"#,
        )?;
        let catalog = Catalog::default();
        catalog
            .0
            .set(vec![Entry {
                app_id: 999,
                name: "English Name".into(),
                names: vec!["englishname".into()],
                executable: "Game.exe".into(),
            }])
            .ok()
            .unwrap();
        let mut req = GameRequest {
            game_id: "localized-title".into(),
            game: Some(path),
            names: vec!["另一个名字".into()],
            ..Default::default()
        };
        assert_eq!(select(&catalog.candidates(root.path(), &req)), Some(999));
        let other = root.path().join("Game.exe");
        fs::write(&other, [])?;
        req.game = Some(other);
        assert!(catalog.candidates(root.path(), &req).is_empty());
        Ok(())
    }

    #[test]
    fn discovery_only_accepts_released_windows_games() {
        let mut info = json!({"common":{"name":"Untitled","type":"Game","releasestate":"released"},"config":{"launch":{
            "0":{"executable":"bin/linux","config":{"oslist":"linux"}},
            "1":{"executable":"Win64\\New Game.exe","config":{"oslist":"windows"}}
        }}});
        assert_eq!(entry(1, &info).unwrap().executable, r"Win64\New Game.exe");
        info["common"]["releasestate"] = "prerelease".into();
        assert!(entry(1, &info).is_none());
        info["common"]["releasestate"] = "released".into();
        info["common"]["oslist"] = "macos,linux".into();
        assert!(entry(1, &info).is_none());
        info["common"]["oslist"] = "windows".into();
        for ty in ["Music", "Demo", "DLC", "Tool", "Application"] {
            info["common"]["type"] = ty.into();
            assert!(entry(1, &info).is_none());
        }
    }
    #[test]
    fn new_games_match_localized_titles_but_shared_launchers_and_ambiguous_editions_do_not_bind() {
        let add = |id, name: &str, exe: &str, kind: &str| {
            entry(
                id,
                &json!({"common":{"name":name,"type":kind,"name_localized":{"schinese":"星港纪行"}},"config":{"launch":{"0":{"executable":exe}}}}),
            )
        };
        let catalog = Catalog::default();
        let request = GameRequest {
            game_id: "new-rpg".into(),
            names: vec!["星港：纪行".into()],
            executables: vec!["launcher.exe".into()],
            ..Default::default()
        };
        let game = add(901, "Star Port", "Launcher.exe", "Game").unwrap();
        assert!(add(902, "Star Port", "Launcher.exe", "DLC").is_none());
        let other=entry(903,&json!({"common":{"name":"Elsewhere","type":"Game"},"config":{"launch":{"0":{"executable":"launcher.exe"}}}})).unwrap();
        assert!(catalog.0.set(vec![game, other]).is_ok());
        let mut choices = catalog.candidates(Path::new(""), &request);
        assert_eq!(select(&choices), Some(901));
        choices.push(Candidate {
            app_id: 904,
            exact: true,
            ..Default::default()
        });
        assert_eq!(select(&choices), None);
        choices.truncate(1);
        choices[0].exact = false;
        assert_eq!(select(&choices), None);
    }
}
