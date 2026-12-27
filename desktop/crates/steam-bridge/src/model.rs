//! On-disk names and field casing are shared by existing shortcuts, tasks and backup sets.
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Deserializer, Serialize, de::DeserializeOwned};
use std::{
    collections::BTreeMap,
    env,
    ffi::OsStr,
    fs, io,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr,
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, LocalFree},
    Security::{
        Authorization::ConvertSidToStringSidW, GetTokenInformation, TOKEN_QUERY, TOKEN_USER,
        TokenUser,
    },
    Storage::FileSystem::{MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW},
    System::{
        Registry::*,
        Threading::{GetCurrentProcess, OpenProcessToken},
    },
};
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const SPACEWAR: u32 = 480;
pub const SHARED: &str = "mira-spacewar";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Profile<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub app_id: u32,
    pub steam_name: &'a str,
    pub bridge_folder: &'static str,
    pub launchers: &'static [&'static str],
    pub games: &'static [&'static str],
    pub helpers: &'static [&'static str],
    pub launcher_files: &'static [&'static str],
}
const UNREAL: &[&str] = &["UnrealCEFSubProcess.exe", "CrashReportClient.exe"];
/// Existing installations retain their original AppIDs, folder names and client-specific checks.
pub const PROFILES: [Profile<'static>; 4] = [
    Profile {
        id: "endfield",
        name: "终末地",
        app_id: 4732690,
        steam_name: "Arknights: Endfield",
        bridge_folder: "Endfield Steam CN Bridge",
        launchers: &["Launcher.exe", "Games.exe", "QtWebEngineProcess.exe"],
        games: &["Endfield.exe"],
        helpers: &[
            "UnityCrashHandler64.exe",
            "PCGamePlatform.exe",
            "PlatformProcess.exe",
            "game_security_protection.exe",
            "BLWebBrowser.exe",
        ],
        launcher_files: &["Launcher.exe"],
    },
    Profile {
        id: "wuthering-waves",
        name: "鸣潮",
        app_id: 3513350,
        steam_name: "Wuthering Waves",
        bridge_folder: "Wuthering Waves Steam CN Bridge",
        launchers: &[
            "launcher.exe",
            "launcher_main.exe",
            "launcher_updater.exe",
            "msedgewebview2.exe",
        ],
        games: &["Wuthering Waves.exe", "Client-Win64-Shipping.exe"],
        helpers: UNREAL,
        launcher_files: &["launcher.exe"],
    },
    Profile {
        id: "zzz",
        name: "绝区零",
        app_id: 4162040,
        steam_name: "Zenless Zone Zero",
        bridge_folder: "Zenless Zone Zero Steam CN Bridge",
        launchers: &["launcher.exe", "HoYoPlay.exe", "HYP.exe"],
        games: &["ZenlessZoneZero.exe"],
        helpers: &["UnityCrashHandler64.exe"],
        launcher_files: &["launcher.exe", "HoYoPlay.exe", "HYP.exe"],
    },
    Profile {
        id: "neverness-to-everness",
        name: "异环",
        app_id: 4508340,
        steam_name: "NTE: Neverness to Everness",
        bridge_folder: "Neverness to Everness Steam CN Bridge",
        launchers: &[
            "NTELauncher.exe",
            "NTEGlobalLauncher.exe",
            "NTETWLauncher.exe",
            "NTEGame.exe",
            "NTEGlobal.exe",
            "NTEGlobalGame.exe",
            "NTETWGame.exe",
        ],
        games: &["HTGame.exe"],
        helpers: UNREAL,
        launcher_files: &[
            "NTELauncher.exe",
            "NTEGlobalLauncher.exe",
            "NTETWLauncher.exe",
        ],
    },
];
pub const NTE_TW: Profile<'static> = Profile {
    app_id: 4706890,
    steam_name: "Neverness to Everness",
    ..PROFILES[3]
};

impl<'a> Profile<'a> {
    pub fn get(id: &'a str, app_id: u32) -> Result<Self> {
        ensure!(
            app_id != SPACEWAR || id == SHARED,
            "Spacewar（480）是共享计时条目，请在 Steam 页的游玩时长中设置。"
        );
        let mut fixed = PROFILES.into_iter().chain([NTE_TW]);
        if let Some(profile) = fixed
            .clone()
            .find(|p| p.id == id && (app_id == 0 || app_id == p.app_id))
        {
            return Ok(profile);
        }
        ensure!(
            !fixed.any(|p| p.id == id || p.app_id == app_id),
            "此 Steam 条目属于另一款游戏"
        );
        // IDs appear in a directory name, a scheduled task and Steam's launch options.
        ensure!(
            (1..=80).contains(&id.len())
                && id.as_bytes()[0].is_ascii_alphanumeric()
                && id.bytes().all(|b| b.is_ascii_lowercase()
                    || b.is_ascii_digit()
                    || matches!(b, b'-' | b'_')),
            "游戏标识无效"
        );
        Ok(Self {
            id,
            name: "这款游戏",
            app_id,
            steam_name: "这款游戏",
            bridge_folder: "",
            launchers: &[],
            games: &[],
            helpers: &[],
            launcher_files: &[],
        })
    }
    pub fn generic(self) -> bool {
        self.bridge_folder.is_empty()
    }
    pub fn directory(self) -> String {
        if self.generic() {
            format!("Mira Steam Bridge {}", self.app_id)
        } else {
            self.bridge_folder.to_owned()
        }
    }
    pub fn home(self) -> PathBuf {
        let root = PathBuf::from(env::var_os("LOCALAPPDATA").unwrap_or_default())
            .join("EndfieldSteamBridge");
        if self.generic() {
            root.join("games").join(format!("game-{}", self.id))
        } else if self.id == "endfield" {
            root
        } else {
            root.join(self.id)
        }
    }
    pub fn runtime_exe(self) -> PathBuf {
        self.home().join(r"app\steam-bridge.exe")
    }
    pub fn config_path(self) -> PathBuf {
        self.home().join("runtime.json")
    }
    pub fn state_path(self) -> PathBuf {
        self.home().join("installation.json")
    }
    pub fn task_name(self) -> Result<String> {
        let mut name = format!("EndfieldSteamBridge-{}", user_sid()?);
        if self.id != "endfield" {
            name.push('-');
            name.push_str(self.id);
        }
        Ok(name)
    }
    pub fn manifest_name(self) -> String {
        format!("appmanifest_{}.acf", self.app_id)
    }
    pub fn game_root(self, game: &Path) -> Result<PathBuf> {
        let dir = game.parent().context("未设置游戏路径")?;
        if self.id == "wuthering-waves" && named(game, "Client-Win64-Shipping.exe") {
            return dir
                .ancestors()
                .nth(3)
                .map(Path::to_owned)
                .context("请检查鸣潮游戏路径");
        }
        if self.id == "neverness-to-everness"
            && dir
                .file_name()
                .zip(game.file_stem())
                .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
        {
            return dir
                .parent()
                .map(Path::to_owned)
                .context("请检查异环游戏路径");
        }
        Ok(dir.to_owned())
    }
    pub fn game_image(self, game: &Path) -> Result<PathBuf> {
        match self.id {
            "wuthering-waves" => Ok(self
                .game_root(game)?
                .join(r"Client\Binaries\Win64\Client-Win64-Shipping.exe")),
            "neverness-to-everness" => {
                let root = self.game_root(game)?;
                ["Client", r"fhd\Client", r"hd\Client"]
                    .into_iter()
                    .rev()
                    .map(|d| {
                        root.join(d)
                            .join(r"WindowsNoEditor\HT\Binaries\Win64\HTGame.exe")
                    })
                    .filter(|f| f.is_file())
                    .max_by_key(|f| f.metadata().and_then(|m| m.modified()).ok())
                    .context("未找到异环游戏客户端")
            }
            _ => Ok(game.to_owned()),
        }
    }
    pub fn validate_executable(self, executable: &str) -> Result<String> {
        let file = executable.replace('/', "\\");
        let path = Path::new(&file);
        ensure!(
            !file.split('\\').any(|p| p.is_empty()
                || p == "."
                || p.ends_with([' ', '.'])
                || p.contains(['<', '>', ':', '"', '|', '?', '*'])
                || p.chars().any(char::is_control)),
            "Steam 启动路径无效"
        );
        let allowed = if self.generic() {
            path.extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("exe"))
                && path.file_stem().is_some_and(|s| !s.is_empty())
        } else if self.id == "endfield" {
            file.eq_ignore_ascii_case("Endfield.exe")
        } else {
            self.launcher_files
                .iter()
                .chain(self.games)
                .any(|name| named(path, name))
        };
        ensure!(allowed, "{}的 Steam 启动文件已变化，请更新 Mira", self.name);
        Ok(file)
    }
    pub fn launch_source(self, executable: &str, launcher: &Path, game: &Path) -> Result<PathBuf> {
        let file = self.validate_executable(executable)?;
        if self
            .launcher_files
            .iter()
            .any(|name| named(Path::new(&file), name))
        {
            ensure!(
                self.launcher_files.iter().any(|name| named(launcher, name)),
                "请选择{}的官方启动器",
                self.name
            );
            return Ok(launcher.to_owned());
        }
        if self.id == "wuthering-waves" && named(Path::new(&file), self.games[0]) {
            return Ok(self.game_root(game)?.join(self.games[0]));
        }
        self.game_image(game)
    }
}

pub fn named(path: &Path, name: &str) -> bool {
    path.file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case(name))
}
pub fn same(a: &Path, b: &Path) -> bool {
    let key = |p: &Path| {
        p.to_string_lossy()
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_lowercase()
    };
    !a.as_os_str().is_empty() && key(a) == key(b)
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct GameRequest {
    pub game_id: String,
    pub record_time: Option<bool>,
    pub app_id: Option<u32>,
    pub names: Vec<String>,
    pub executables: Vec<String>,
    pub client: Option<PathBuf>,
    pub game: Option<PathBuf>,
    pub suggested_launcher: Option<PathBuf>,
    pub qaqr_path: Option<PathBuf>,
    pub qaqr_user_data: Option<PathBuf>,
    pub launch_method: Option<String>,
    pub channel_id: Option<String>,
    pub launcher: Option<PathBuf>,
    pub qaqr_steam_managed: Option<bool>,
    pub auto_sync: Option<bool>,
}
impl From<&RuntimeConfig> for GameRequest {
    fn from(c: &RuntimeConfig) -> Self {
        Self {
            game_id: c.game_id.clone(),
            app_id: Some(c.app_id).filter(|id| *id > 0),
            client: c.client.clone(),
            game: Some(c.game.clone()),
            suggested_launcher: None,
            qaqr_path: Some(c.qaqr_path.clone()),
            qaqr_user_data: Some(profile_dir(c)),
            launch_method: Some(c.launch_method.clone()),
            channel_id: Some(c.channel_id.clone()),
            launcher: Some(c.launcher.clone()),
            qaqr_steam_managed: Some(c.qaqr_steam_managed),
            auto_sync: Some(c.auto_sync),
            ..Default::default()
        }
    }
}
fn nullable<'de, D: Deserializer<'de>, T: Deserialize<'de> + Default>(d: D) -> Result<T, D::Error> {
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}
fn yes() -> bool {
    true
}
fn auto<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(Option::<bool>::deserialize(d)?.unwrap_or(true))
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct RuntimeConfig {
    pub app_id: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client: Option<PathBuf>,
    #[serde(deserialize_with = "nullable")]
    pub launch_method: String,
    #[serde(deserialize_with = "nullable")]
    pub qaqr_path: PathBuf,
    #[serde(deserialize_with = "nullable")]
    pub qaqr_user_data: PathBuf,
    pub qaqr_steam_managed: bool,
    #[serde(default = "yes", deserialize_with = "auto")]
    pub auto_sync: bool,
    #[serde(deserialize_with = "nullable")]
    pub game_id: String,
    #[serde(deserialize_with = "nullable")]
    pub channel_id: String,
    #[serde(deserialize_with = "nullable")]
    pub launcher: PathBuf,
    pub game: PathBuf,
    pub steam_root: PathBuf,
    pub task_name: String,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Installation {
    pub app_id: u32,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub steam_name: String,
    /// A real Steam installation needs only the launch option. Its manifest stays with Steam.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub native_folder: Option<String>,
    #[serde(deserialize_with = "nullable")]
    pub launch_method: String,
    #[serde(deserialize_with = "nullable")]
    pub game_id: String,
    #[serde(deserialize_with = "nullable")]
    pub channel_id: String,
    pub version: String,
    pub steam_root: PathBuf,
    pub manifest_path: PathBuf,
    #[serde(deserialize_with = "nullable")]
    pub original_manifest_backup: PathBuf,
    #[serde(deserialize_with = "nullable")]
    pub previous_manifest_backup: PathBuf,
    pub bridge_directory: PathBuf,
    pub token: String,
    pub task_name: String,
    pub was_installed: bool,
    pub phase: String,
    #[serde(deserialize_with = "nullable")]
    pub managed_manifest_backup: PathBuf,
    pub executable: String,
    #[serde(deserialize_with = "nullable")]
    pub runtime_executable: PathBuf,
    #[serde(deserialize_with = "nullable")]
    pub steam_executable: String,
    #[serde(deserialize_with = "nullable")]
    pub launch_options_path: PathBuf,
    pub original_launch_options: Option<String>,
    #[serde(deserialize_with = "nullable")]
    pub managed_launch_options: String,
    pub steam_id: u64,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}
#[derive(Clone, Debug, Default)]
pub struct Metadata {
    pub name: String,
    pub build: String,
    pub executable: String,
    pub depots: BTreeMap<String, String>,
}
#[derive(Clone, Debug, Default)]
pub struct Account {
    pub steam_id: u64,
    pub owned: bool,
    pub installed: bool,
}
#[derive(Clone, Debug)]
pub struct Scan<'a> {
    pub profile: Profile<'a>,
    pub candidates: Vec<Candidate>,
    pub choice_required: bool,
    pub config: RuntimeConfig,
    pub installation: Option<Installation>,
    pub metadata: Option<Metadata>,
    pub metadata_error: Option<String>,
    pub account: Option<Account>,
    pub account_error: Option<String>,
    pub client_ready: bool,
    pub game_status: String,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    pub app_id: u32,
    pub name: String,
    pub executable: String,
    #[serde(skip)]
    pub exact: bool,
}

impl RuntimeConfig {
    pub fn image(&self, p: Profile) -> Result<PathBuf> {
        if p.generic()
            && let Some(client) = &self.client
        {
            return Ok(client.clone());
        }
        p.game_image(&self.game)
    }

    pub fn source(&self, p: Profile, executable: &str) -> Result<PathBuf> {
        if !p.generic() {
            return p.launch_source(executable, &self.launcher, &self.game);
        }
        let file = p.validate_executable(executable)?;
        let name = Path::new(&file)
            .file_name()
            .context("缺少 Steam 启动程序")?;
        [
            &self.game,
            &self.launcher,
            self.client.as_ref().unwrap_or(&self.game),
        ]
        .into_iter()
        .find(|f| f.file_name().is_some_and(|n| n.eq_ignore_ascii_case(name)) && f.is_file())
        .cloned()
        .with_context(|| {
            format!(
                "Steam 需要 {}，请确认游戏程序或选择对应启动器",
                name.to_string_lossy()
            )
        })
    }
}

pub fn load<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let bytes = fs::read(path).with_context(|| format!("无法读取 {}", path.display()))?;
    Ok(serde_json::from_slice(
        bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes),
    )?)
}
pub fn wide(value: impl AsRef<OsStr>) -> Vec<u16> {
    value.as_ref().encode_wide().chain([0]).collect()
}
pub fn save(path: &Path, data: &impl Serialize) -> Result<()> {
    let dir = path.parent().context("无效的文件路径")?;
    fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".{}.tmp", uuid::Uuid::new_v4()));
    let bytes = serde_json::to_vec(data)?;
    fs::write(&tmp, bytes)?;
    // Rename on the same volume so a reader never sees a partially written request.
    if unsafe {
        MoveFileExW(
            wide(&tmp).as_ptr(),
            wide(path).as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    } == 0
    {
        let err = io::Error::last_os_error();
        let _ = fs::remove_file(tmp);
        return Err(err.into());
    }
    Ok(())
}

pub fn profile_dir(config: &RuntimeConfig) -> PathBuf {
    let path = &config.qaqr_user_data;
    if path.as_os_str().is_empty() {
        return PathBuf::from(env::var_os("APPDATA").unwrap_or_default()).join("QAQ-Revival");
    }
    config
        .qaqr_path
        .parent()
        .unwrap_or(Path::new(""))
        .join(path)
}
pub fn resolved_manager(path: &Path) -> PathBuf {
    if !path.is_file()
        && named(path, "QAQ-Revival.exe")
        && let Some(folder) = path.parent()
        && named(folder, "QAQ-Revival")
        && let Some(parent) = folder.parent()
    {
        let moved = parent.join(r"Mira\Mira.exe");
        if crate::detect::valid_manager(&moved) {
            return moved;
        }
    }
    path.to_owned()
}
pub fn system_program(name: &str) -> PathBuf {
    PathBuf::from(env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()))
        .join("System32")
        .join(name)
}
pub fn reg_dword(key: &str, name: &str) -> Option<u32> {
    let mut value = 0u32;
    let ok = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(key).as_ptr(),
            wide(name).as_ptr(),
            RRF_RT_REG_DWORD,
            ptr::null_mut(),
            (&mut value as *mut u32).cast(),
            &mut 4,
        )
    };
    (ok == 0).then_some(value)
}
pub fn user_sid() -> Result<String> {
    unsafe {
        let mut token = ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            bail!(io::Error::last_os_error())
        }
        let mut bytes = 0;
        GetTokenInformation(token, TokenUser, ptr::null_mut(), 0, &mut bytes);
        let mut buf = vec![0usize; (bytes as usize).div_ceil(size_of::<usize>())];
        let ok = GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), bytes, &mut bytes);
        CloseHandle(token);
        ensure!(ok != 0, "无法读取当前 Windows 账号");
        let mut sid = ptr::null_mut();
        if ConvertSidToStringSidW((*(buf.as_ptr() as *const TOKEN_USER)).User.Sid, &mut sid) == 0 {
            bail!(io::Error::last_os_error())
        }
        let mut len = 0;
        while *sid.add(len) != 0 {
            len += 1;
        }
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(sid, len));
        LocalFree(sid.cast());
        Ok(text)
    }
}
