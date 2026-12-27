//! Resolve the saved edition, client and launcher without modifying Steam.
use crate::{model::*, steam};
use anyhow::{Context, Result, ensure};
use base64::Engine;
use std::{
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    ptr,
};
use windows_sys::Win32::System::Registry::*;

pub fn steam_root() -> Result<PathBuf> {
    let mut buf = [0u16; 4096];
    for (hive, name, view) in [
        (HKEY_CURRENT_USER, "SteamPath", 0),
        (HKEY_LOCAL_MACHINE, "InstallPath", RRF_SUBKEY_WOW6432KEY),
        (HKEY_LOCAL_MACHINE, "InstallPath", RRF_SUBKEY_WOW6464KEY),
    ] {
        let mut bytes = size_of_val(&buf) as u32;
        let rc = unsafe {
            RegGetValueW(
                hive,
                wide(r"Software\Valve\Steam").as_ptr(),
                wide(name).as_ptr(),
                RRF_RT_REG_SZ | view,
                ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        if rc == 0 && bytes > 2 {
            let path = PathBuf::from(
                String::from_utf16_lossy(&buf[..bytes as usize / 2 - 1]).replace('/', "\\"),
            );
            if path.is_absolute() && path.join("steam.exe").is_file() {
                return Ok(path);
            }
        }
    }
    anyhow::bail!("未找到 Steam，请先安装并登录 Steam")
}

fn is_x64(path: &Path) -> bool {
    fn check(path: &Path) -> std::io::Result<bool> {
        let mut f = fs::File::open(path)?;
        let mut dos = [0; 64];
        f.read_exact(&mut dos)?;
        let offset = u32::from_le_bytes(dos[60..64].try_into().expect("four bytes"));
        if &dos[..2] != b"MZ" || offset < 64 {
            return Ok(false);
        }
        f.seek(SeekFrom::Start(offset.into()))?;
        let mut pe = [0; 6];
        f.read_exact(&mut pe)?;
        Ok(&pe == b"PE\0\0\x64\x86")
    }
    check(path).unwrap_or(false)
}
pub fn valid_manager(path: &Path) -> bool {
    if !(named(path, "Mira.exe") || named(path, "QAQ-Revival.exe"))
        || !path.is_absolute()
        || !is_x64(path)
    {
        return false;
    }
    let Some(dir) = path.parent() else {
        return false;
    };
    let app = dir.join(r"resources\app");
    app.join(r"out\main\index.js").is_file()
        && load::<serde_json::Value>(&app.join("package.json"))
            .is_ok_and(|p| p["name"] == "qaq-revival" && p["main"] == "./out/main/index.js")
}
fn channel(path: &Path, launcher: bool) -> Option<&'static str> {
    if path.metadata().ok()?.len() > 32 * 1024 * 1024 {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    let markers = if launcher {
        ["abYeZZ16BPluCFyT", "RhAij5MdwvTWpQ8N"]
    } else {
        ["u8sdk_hg_pc", "u8sdk_bilibili_pc"]
    };
    markers
        .into_iter()
        .zip(["official", "bilibili"])
        .find_map(|(marker, id)| {
            bytes
                .windows(marker.len())
                .any(|w| w == marker.as_bytes())
                .then_some(id)
        })
}
fn wuwa_launcher(path: &Path) -> bool {
    let Some(dirs) = path.parent().and_then(|p| p.read_dir().ok()) else {
        return false;
    };
    dirs.flatten()
        .map(|e| e.path())
        .filter(|p| p.join("launcher_main.dll").is_file())
        .any(|p| {
            let Ok(mut bytes) = fs::read(p.join(r"Assets\KRApp.conf")) else {
                return false;
            };
            if let Ok(value) = std::str::from_utf8(&bytes) {
                let value = value.trim_start_matches('\u{feff}').trim();
                if value.starts_with('{') {
                    bytes = value.as_bytes().to_vec()
                } else if let Ok(decoded) = base64::engine::general_purpose::STANDARD.decode(value)
                {
                    bytes = decoded.into_iter().map(|b| b ^ 0x63).collect();
                }
            }
            serde_json::from_slice::<serde_json::Value>(&bytes).is_ok_and(|v| v["gameId"] == "G152")
        })
}

pub fn client_status(profile: Profile, c: &RuntimeConfig) -> Result<()> {
    let game = &c.game;
    let launcher = &c.launcher;
    if c.launch_method == "qaqr" {
        ensure!(
            valid_manager(&c.qaqr_path),
            "未找到 Mira 安装目录中的 Mira.exe"
        );
    } else {
        ensure!(
            launcher.is_absolute()
                && launcher.is_file()
                && (profile.generic() && executable(launcher) && !same(game, launcher)
                    || profile
                        .launcher_files
                        .iter()
                        .any(|name| named(launcher, name))),
            "请选择{}的官方启动器",
            profile.name
        );
        match profile.id {
            "endfield" => ensure!(
                channel(launcher, true) == Some(c.channel_id.as_str()),
                "请选择与终末地服务器相符的启动器"
            ),
            "wuthering-waves" => ensure!(
                wuwa_launcher(launcher),
                "请选择鸣潮国服库洛启动器目录中的 launcher.exe"
            ),
            "neverness-to-everness" => {
                ensure!(same(launcher, game), "请选择与游戏路径相同的异环启动器")
            }
            _ => {}
        }
    }
    ensure!(
        game.is_absolute() && game.is_file(),
        "请先设置{}的游戏路径",
        profile.name
    );
    let root = profile.game_root(game)?;
    let valid = match profile.id {
        "endfield" => {
            ensure!(
                channel(&root.join("u8_channel.dll"), false) == Some(c.channel_id.as_str()),
                "终末地客户端渠道与所选服务器不一致"
            );
            root.join("UnityPlayer.dll").is_file()
                && root.join(r"U8Data\config\config.gryph").is_file()
                && fs::read_to_string(root.join(r"Endfield_Data\app.info"))
                    .is_ok_and(|s| s.contains("Hypergryph") && s.contains("Endfield"))
                && named(game, "Endfield.exe")
        }
        "wuthering-waves" => {
            profile.games.iter().any(|name| named(game, name))
                && root.join("Wuthering Waves.exe").is_file()
                && root.join(r"Client\Content\Paks").is_dir()
        }
        "zzz" => named(game, "ZenlessZoneZero.exe") && root.join("ZenlessZoneZero_Data").is_dir(),
        "neverness-to-everness" => profile.launcher_files.iter().any(|name| named(game, name)),
        _ => profile.generic() && executable(game) && executable(&c.image(profile)?),
    };
    ensure!(
        valid && (profile.generic() || is_x64(&profile.game_image(game)?)),
        "请检查{}的游戏路径和客户端文件",
        profile.name
    );
    Ok(())
}
fn executable(file: &Path) -> bool {
    file.is_absolute()
        && file.is_file()
        && file
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        && ![
            "Mira.exe",
            "QAQ-Revival.exe",
            "steam.exe",
            "steam-bridge.exe",
        ]
        .iter()
        .any(|name| named(file, name))
}
fn unique(mut files: impl Iterator<Item = PathBuf>) -> Option<PathBuf> {
    let first = files.next()?;
    files.all(|p| same(&p, &first)).then_some(first)
}

// Only inspect the install folder and common relative locations. A publisher may
// keep several games under its own launcher, so do not search the whole library.
fn find_game(dir: &Path, names: &[String]) -> Option<PathBuf> {
    unique(
        names
            .iter()
            .filter(|s| Path::new(s).file_name() == Some(s.as_ref()))
            .flat_map(|name| {
                ["", "Game", "Client", r"bin\Win64", "bin"].map(|d| dir.join(d).join(name))
            })
            .filter(|p| executable(p)),
    )
}

fn shipping_client(dir: &Path) -> Option<PathBuf> {
    if !dir.join("Engine").is_dir() {
        return None;
    }
    unique(
        dir.read_dir()
            .ok()?
            .flatten()
            .filter(|e| {
                e.file_type().is_ok_and(|t| t.is_dir())
                    && !e.file_name().eq_ignore_ascii_case("Engine")
            })
            .filter_map(|e| e.path().join(r"Binaries\Win64").read_dir().ok())
            .flatten()
            .flatten()
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .to_ascii_lowercase()
                    .ends_with("-win64-shipping.exe")
                    && e.file_type().is_ok_and(|t| t.is_file())
            })
            .map(|e| e.path()),
    )
}

fn inferred_client(p: Profile, launcher: &Path) -> Option<PathBuf> {
    let dir = launcher.parent()?;
    let found = match p.id {
        "endfield" => dir.join(r"games\Arknights Endfield\Endfield.exe"),
        "wuthering-waves" => dir.join(r"Wuthering Waves Game\Wuthering Waves.exe"),
        "neverness-to-everness" => launcher.to_owned(),
        "zzz" => {
            return ["ZenlessZoneZero Game", "ZenlessZoneZero"]
                .map(|d| dir.join("games").join(d).join(p.games[0]))
                .into_iter()
                .find(|p| p.is_file());
        }
        _ => return None,
    };
    found.is_file().then_some(found)
}

pub fn scan<'a>(req: &'a GameRequest, catalog: &steam::discovery::Catalog) -> Result<Scan<'a>> {
    scan_for(Profile::get(&req.game_id, 0)?, req, catalog)
}

pub fn scan_for<'a>(
    base: Profile<'a>,
    req: &GameRequest,
    catalog: &steam::discovery::Catalog,
) -> Result<Scan<'a>> {
    let installation = base
        .state_path()
        .try_exists()?
        .then(|| load::<Installation>(&base.state_path()))
        .transpose()?;
    let existing = base.config_path().try_exists()?;
    let mut c = if existing {
        load::<RuntimeConfig>(&base.config_path())?
    } else {
        RuntimeConfig {
            launch_method: "qaqr".into(),
            auto_sync: true,
            ..Default::default()
        }
    };
    let steam = steam_root()?;
    let pinned = installation
        .as_ref()
        .map(|s| if s.app_id == 0 { c.app_id } else { s.app_id })
        .filter(|id| *id != 0);
    ensure!(
        pinned.zip(req.app_id).is_none_or(|(a, b)| a == b),
        "请先恢复原来的 Steam 设置，再更换条目"
    );
    let selected = pinned.or(req.app_id).filter(|id| *id != 0);
    let mut candidates = Vec::new();
    let mut choice_required = false;
    let mut profile = Profile::get(base.id, selected.unwrap_or_default())?;
    if base.generic() && installation.is_none() {
        candidates = catalog.candidates(&steam, req);
        if selected.is_none() {
            if let Some(id) = steam::discovery::select(&candidates) {
                profile = Profile::get(base.id, id)?;
            } else {
                choice_required = !candidates.is_empty();
            }
        }
    } else if base.id == NTE_TW.id && installation.is_none() {
        for p in [PROFILES[3], NTE_TW] {
            candidates.push(Candidate {
                app_id: p.app_id,
                name: if p == NTE_TW {
                    "异环 · 台港澳版"
                } else {
                    "异环 · 国际版"
                }
                .into(),
                ..Default::default()
            });
        }
        if selected.is_none()
            && let (Ok(a), Ok(tw)) = (
                steam::account(&steam, PROFILES[3]),
                steam::account(&steam, NTE_TW),
            )
        {
            if tw.owned && (!a.owned || tw.installed && !a.installed) {
                profile = NTE_TW;
            }
            choice_required = a.owned && tw.owned && a.installed == tw.installed;
        }
    }
    let account = (profile.app_id != 0)
        .then(|| steam::account(&steam, profile))
        .transpose();
    c.game_id = profile.id.into();
    c.app_id = profile.app_id;
    c.steam_root = steam;
    c.task_name = profile.task_name()?;
    c.qaqr_path = resolved_manager(req.qaqr_path.as_deref().unwrap_or(&c.qaqr_path));
    c.qaqr_user_data = req
        .qaqr_user_data
        .clone()
        .unwrap_or_else(|| profile_dir(&c));
    c.launch_method = req.launch_method.clone().unwrap_or(c.launch_method);
    if c.launch_method.is_empty() {
        c.launch_method = "official".into()
    }
    ensure!(
        matches!(c.launch_method.as_str(), "official" | "qaqr"),
        "不支持的启动方式"
    );
    c.auto_sync = req.auto_sync.unwrap_or(c.auto_sync);
    c.qaqr_steam_managed = req.qaqr_steam_managed.unwrap_or(c.qaqr_steam_managed);
    c.launcher = req
        .launcher
        .clone()
        .or_else(|| c.launcher.is_file().then(|| c.launcher.clone()))
        .or_else(|| req.suggested_launcher.clone())
        .unwrap_or_default();
    c.game = req
        .game
        .clone()
        .or_else(|| c.game.is_file().then(|| c.game.clone()))
        .or_else(|| inferred_client(profile, &c.launcher))
        .unwrap_or_default();
    if profile.id == "neverness-to-everness" && req.launcher.is_none() {
        c.launcher = c.game.clone()
    }
    if profile.generic() {
        if let Some(client) = req.client.as_ref() {
            c.client = (!client.as_os_str().is_empty()).then(|| client.clone());
        }
        if c.game.as_os_str().is_empty()
            && let Some(client) = &c.client
            && executable(client)
        {
            c.game = client.clone();
        }
    }
    c.channel_id = if profile.id == "endfield" {
        req.channel_id
            .clone()
            .or_else(|| {
                c.game
                    .parent()
                    .and_then(|dir| channel(&dir.join("u8_channel.dll"), false))
                    .map(str::to_owned)
            })
            .or_else(|| (!c.channel_id.is_empty()).then_some(c.channel_id))
            .unwrap_or_else(|| "official".into())
    } else {
        "official".into()
    };
    ensure!(
        matches!(c.channel_id.as_str(), "official" | "bilibili"),
        "不支持的服务器"
    );
    let metadata = if profile.app_id == 0 {
        Ok(None)
    } else {
        steam::metadata(&c.steam_root, profile).map(Some)
    };
    let native = if let Ok(Some(meta)) = &metadata {
        let native = steam::discovery::native_folder(&c.steam_root, profile, &meta.executable)?;
        if profile.generic() {
            let starter = Path::new(&meta.executable);
            let file = starter.file_name().context("缺少启动程序")?;
            let filename = file.to_string_lossy().to_lowercase();
            let is_launcher = filename.contains("launcher")
                || matches!(
                    filename.as_str(),
                    "start.exe" | "launch.exe" | "bootstrap.exe"
                );
            if let Some(dir) = &native {
                let actual = dir.join(starter);
                if c.game.as_os_str().is_empty() {
                    if !is_launcher {
                        c.game = actual.clone()
                    } else if let Some(client) = find_game(dir, &req.executables) {
                        c.game = client
                    }
                }
                if c.launcher.as_os_str().is_empty() && is_launcher {
                    c.launcher = actual
                }
            }
            if c.launcher.as_os_str().is_empty()
                && is_launcher
                && let Some(root) = c.game.parent()
            {
                let choices: Vec<_> = root
                    .ancestors()
                    .take(3)
                    .map(|p| p.join(file))
                    .filter(|f| executable(f) && !same(f, &c.game))
                    .collect();
                if choices.len() == 1 {
                    c.launcher = choices[0].clone()
                }
            }
        }
        native
    } else {
        None
    };
    if profile.generic()
        && c.client.is_none()
        && req.client.is_none()
        && let Some(dir) = c.game.parent().filter(|p| p.is_absolute())
    {
        c.client = shipping_client(dir);
    }
    let status = client_status(profile, &c).and_then(|_| {
        if let Ok(Some(meta)) = &metadata
            && native.is_none()
        {
            ensure!(
                c.source(profile, &meta.executable)?.is_file(),
                "Steam 需要真实启动文件，请检查官方启动器和游戏路径"
            );
        }
        Ok(())
    });
    Ok(Scan {
        profile,
        candidates,
        choice_required,
        config: c,
        installation,
        metadata_error: metadata.as_ref().err().map(|e| e.to_string()),
        metadata: metadata.ok().flatten(),
        account_error: account.as_ref().err().map(|e| e.to_string()),
        account: account.ok().flatten(),
        client_ready: status.is_ok(),
        game_status: status.err().map(|e| e.to_string()).unwrap_or_default(),
    })
}
