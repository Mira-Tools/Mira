#![windows_subsystem = "windows"]

mod detect;
mod install;
mod model;
mod process;
mod runtime;
mod steam;
mod tracking;

use anyhow::{Context, Result, bail, ensure};
use model::*;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::HashSet, env, path::Path, process::ExitCode, ptr};
use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};

#[derive(Deserialize, Debug, Copy, Clone, PartialEq)]
#[serde(rename_all = "kebab-case")]
enum Action {
    Status,
    Apply,
    Restore,
    AutoSync,
    Notify,
    Timing,
    SetupSpacewar,
    RestoreSpacewar,
}
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Request {
    action: Action,
    games: Vec<GameRequest>,
}

fn describe(req: &GameRequest, catalog: &steam::discovery::Catalog) -> Value {
    let scan = match detect::scan(req, catalog) {
        Ok(s) => s,
        Err(e) => {
            // Keep the override field usable if a pasted AppID was invalid or the cache is missing.
            let profile = Profile::get(&req.game_id, 0).ok();
            return json!({"gameId":req.game_id,"error":format!("{e:#}"),
                "generic":profile.is_some_and(|p|p.generic()),
                "installed":profile.is_some_and(|p|p.state_path().is_file()),
                "options":{"appId":req.app_id}});
        }
    };
    let c = scan.config;
    let error = scan
        .installation
        .as_ref()
        .and_then(|s| tracking::route_error(scan.profile, s));
    let app_id = (c.app_id != 0 && !scan.choice_required).then_some(c.app_id);
    let name = scan
        .metadata
        .as_ref()
        .map(|m| m.name.as_str())
        .or_else(|| (!scan.profile.generic()).then_some(scan.profile.steam_name));
    json!({
        "error":error,
        "gameId":c.game_id,"appId":app_id,"gamePath":c.game,"steamRoot":c.steam_root,
        "generic":scan.profile.generic(),"candidates":scan.candidates,"steamName":name,"choiceRequired":scan.choice_required,
        "steamExecutable":scan.metadata.as_ref().map(|m|&m.executable),
        "installed":scan.installation.is_some(),"phase":scan.installation.as_ref().map(|s|&s.phase),
        "accountKnown":scan.account.is_some(),"owned":scan.account.is_some_and(|a|a.owned),
        "accountError":scan.account_error,"clientReady":scan.client_ready,"clientStatus":scan.game_status,
        "metadataReady":scan.metadata.is_some(),"metadataError":scan.metadata_error,
        "options":{"appId":req.app_id,"client":c.client,"launchMethod":c.launch_method,"channelId":c.channel_id,"launcher":c.launcher,
            "qaqrSteamManaged":c.qaqr_steam_managed,"autoSync":c.auto_sync},
    })
}
fn execute(Request { action, games }: Request) -> Result<Value> {
    let mut seen = HashSet::new();
    ensure!(
        !games.is_empty()
            && games
                .iter()
                .all(|g| g.game_id != SHARED && seen.insert(&g.game_id))
            && (matches!(action, Action::Status | Action::Apply | Action::AutoSync)
                || games.len() == 1),
        "Steam 桥接请求无效"
    );
    let profiles = games
        .iter()
        .map(|g| Profile::get(&g.game_id, 0))
        .collect::<Result<Vec<_>>>()?;
    let catalog = steam::discovery::Catalog::default();
    match action {
        Action::Status => {
            return Ok(
                json!({"success":true,"games":games.iter().map(|g|describe(g,&catalog)).collect::<Vec<_>>()}),
            );
        }
        Action::Notify => {
            return Ok(json!({"success":true,"changed":tracking::notify(&games[0])?}));
        }
        Action::Timing => {
            return Ok(json!({"success":true,"timing":tracking::spacewar::status(&games[0])?}));
        }
        _ => {}
    }
    let Some(_guard) = process::lock(r"Local\EndfieldSteamBridgeManager")? else {
        if action == Action::AutoSync {
            return Ok(json!({"success":true,"deferred":true}));
        }
        bail!("Steam 桥接正在更新，请稍后重试")
    };
    let message = match action {
        Action::SetupSpacewar | Action::RestoreSpacewar => {
            tracking::spacewar::manage(&games[0], action == Action::SetupSpacewar)?;
            return Ok(json!({"success":true,"timing":tracking::spacewar::status(&games[0])?}));
        }
        Action::Apply => {
            let scans = games
                .iter()
                .map(|g| detect::scan(g, &catalog))
                .collect::<Result<Vec<_>>>()?;
            install::apply(&scans)?;
            "已应用 Steam 设置。下次打开 Steam 时生效。"
        }
        Action::Restore => {
            install::restore(profiles[0])?;
            "已恢复原来的 Steam 启动设置。下次打开 Steam 时生效。"
        }
        Action::AutoSync => {
            let user = games[0]
                .qaqr_user_data
                .as_deref()
                .context("缺少 Mira 配置目录")?;
            for &p in &profiles {
                if p.state_path().is_file() && p.config_path().is_file() {
                    let c: RuntimeConfig = load(&p.config_path())?;
                    let mut s: Installation = load(&p.state_path())?;
                    tracking::upgrade(Profile::get(p.id, c.app_id)?, &c, &mut s, user)?;
                }
            }
            let mut result =
                serde_json::to_value(install::auto_sync(&profiles, Some(user), 0, 0)?)?;
            result["success"] = true.into();
            return Ok(result);
        }
        _ => unreachable!(),
    };
    Ok(json!({"success":true,"message":message}))
}
fn api(input: &Path, output: &Path) -> Result<()> {
    let result = (|| {
        ensure!(input.metadata()?.len() <= 1024 * 1024, "Steam 桥接请求过大");
        execute(load(input)?)
    })();
    match result {
        Ok(answer) => save(output, &answer),
        Err(e) => {
            save(output, &json!({"success":false,"error":format!("{e:#}")}))?;
            Err(e)
        }
    }
}
fn main() -> ExitCode {
    let args = env::args_os().skip(1).collect::<Vec<_>>();
    if let [mode] = &args[..]
        && mode == "--start-game"
    {
        return match tracking::start_game() {
            Ok(route) => {
                println!("{route}");
                ExitCode::SUCCESS
            }
            Err(error) => {
                eprintln!("{error:#}");
                ExitCode::FAILURE
            }
        };
    }
    if let [mode, input, output] = &args[..]
        && mode == "--api"
    {
        return if api(Path::new(input), Path::new(output)).is_ok() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    let [mode, id, ..] = &args[..] else {
        return ExitCode::FAILURE;
    };
    let result = Profile::get(&id.to_string_lossy(), 0).and_then(|p| {
        if mode == "--bridge" && p.id == SHARED {
            tracking::spacewar::receive(&args[2..])
        } else if mode == "--bridge" {
            runtime::run(p)
        } else if mode == "--assist" && args.len() == 2 {
            runtime::assist(p)
        } else {
            bail!("Steam 桥接参数无效")
        }
    });
    if let Err(e) = result {
        if mode == "--bridge" {
            unsafe {
                MessageBoxW(
                    ptr::null_mut(),
                    wide(format!("{e:#}")).as_ptr(),
                    wide("Mira · Steam").as_ptr(),
                    MB_OK | MB_ICONERROR,
                );
            }
        }
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn manager_requests_and_old_runtime_records() {
        let req:Request=serde_json::from_value(json!({"Action":"notify","Games":[{"GameId":"wuthering-waves","Game":"D:/Wu/Wuthering Waves.exe","QaqrUserData":"D:/Test","ChannelId":null}]})).unwrap();
        assert_eq!(req.action, Action::Notify);
        let p = Profile::get(&req.games[0].game_id, 0).unwrap();
        assert_eq!(
            p.game_image(req.games[0].game.as_ref().unwrap()).unwrap(),
            Path::new(r"D:\Wu\Client\Binaries\Win64\Client-Win64-Shipping.exe")
        );
        let old: RuntimeConfig = serde_json::from_value(
            json!({"GameId":"endfield","Launcher":null,"AutoSync":null,"QaqrSteamManaged":true}),
        )
        .unwrap();
        assert!(old.auto_sync && old.qaqr_steam_managed);
        assert_eq!(
            Profile::get(&old.game_id, old.app_id).unwrap().app_id,
            4732690
        );
        assert!(Profile::get("endfield", 3513350).is_err());
    }
}
