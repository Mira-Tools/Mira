use super::*;
use crate::model::{NTE_TW, PROFILES};
use serde_json::json;

const OWNER: u64 = 76_561_197_960_265_729;

// Some Windows app containers place %TEMP% behind a junction. The checked VDF path
// must start on a plain directory, including in these fixtures.
fn fixture_dir() -> std::io::Result<tempfile::TempDir> {
    tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR"))
}
const OPTIONS: &str = "\u{feff}// 中文\r\nUserLocalConfigStore { Software { Valve { Steam { apps { \
    4732690 { LaunchOptions \"-old\" } 42 { x 1 x 2 } } } } } }\r\n";

fn fixture(root: &Path) -> (Installation, PathBuf) {
    let path = config::path(root, OWNER);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, OPTIONS).unwrap();
    let state = Installation {
        steam_root: root.to_owned(),
        game_id: "endfield".into(),
        runtime_executable: root.join(r"应用 程序\steam-bridge.exe"),
        ..Default::default()
    };
    (state, path)
}

#[test]
fn launch_options_are_edited_per_game_and_only_the_installed_command_counts() -> Result<()> {
    let root = fixture_dir()?;
    let (mut state, path) = fixture(root.path());
    prepare(&mut state, OWNER)?;
    assert_eq!(state.original_launch_options.as_deref(), Some("-old"));
    assert!(!points_to_bridge(&state)?);
    apply(&state)?;
    assert!(points_to_bridge(&state)?);
    let quoted = state
        .managed_launch_options
        .replace('\\', "\\\\")
        .replace('"', "\\\"");
    assert_eq!(fs::read_to_string(&path)?, OPTIONS.replace("-old", &quoted));
    restore(&state)?;
    assert_eq!(fs::read_to_string(&path)?, OPTIONS);
    let mut other = Installation {
        game_id: NTE_TW.id.into(),
        app_id: NTE_TW.app_id,
        ..state.clone()
    };
    prepare(&mut other, OWNER)?;
    assert!(other.original_launch_options.is_none());
    apply(&other)?;
    assert!(points_to_bridge(&other)? && !points_to_bridge(&state)?);
    restore(&other)?;
    assert!(!points_to_bridge(&other)?);
    assert!(fs::read_to_string(&path)?.contains("42 { x 1 x 2 }"));
    Ok(())
}

#[test]
fn refuse_manual_edits_ambiguous_values_and_other_accounts() -> Result<()> {
    let root = fixture_dir()?;
    let (mut state, path) = fixture(root.path());
    prepare(&mut state, OWNER)?;
    for edited in [
        OPTIONS.replace("-old", "-manual"),
        OPTIONS.replace("LaunchOptions", "launchoptions \"other\" LaunchOptions"),
        OPTIONS.replace("4732690", "4732690 { } 4732690"),
        OPTIONS.replace("4732690", "4732690 {"),
    ] {
        fs::write(&path, &edited)?;
        assert!(apply(&state).is_err() && restore(&state).is_err());
        assert_eq!(fs::read_to_string(&path)?, edited);
    }
    fs::write(&path, OPTIONS)?;
    state.launch_options_path = config::path(root.path(), OWNER + 1);
    assert!(validate(&state).is_err());
    state.launch_options_path.clear();
    validate(&state)?;
    restore(&state)?;
    Ok(())
}

#[test]
fn refuse_links_and_concurrent_replacement() -> Result<()> {
    let root = fixture_dir()?;
    let (mut state, path) = fixture(root.path());
    prepare(&mut state, OWNER)?;
    let snapshot = Config::open(root.path(), OWNER, &path)?;
    fs::write(&path, "other")?;
    assert!(snapshot.replace("edit").is_err());
    assert_eq!(fs::read_to_string(&path)?, "other");
    drop(snapshot);
    fs::write(&path, OPTIONS)?;
    let linked = root.path().join("linked");
    match fs::hard_link(&path, &linked) {
        Ok(()) => {
            assert!(
                prepare(&mut state, OWNER).is_err()
                    && apply(&state).is_err()
                    && restore(&state).is_err()
            );
            fs::remove_file(linked)?;
        }
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {}
        Err(e) => return Err(e.into()),
    }
    let sub = root.path().join("mock");
    fs::create_dir(&sub)?;
    if std::os::windows::fs::symlink_dir(root.path().join("userdata"), sub.join("userdata")).is_ok()
    {
        assert!(Config::open(&sub, OWNER, &config::path(&sub, OWNER)).is_err());
    }
    assert_eq!(fs::read_to_string(&path)?, OPTIONS);
    Ok(())
}

#[test]
fn ownership_is_local_to_the_account_and_library() -> Result<()> {
    let root = fixture_dir()?;
    let steam = root.path();
    let (_, path) = fixture(steam);
    let login = steam.join(r"config\loginusers.vdf");
    fs::create_dir_all(login.parent().unwrap())?;
    fs::write(
        &login,
        format!(
            "users {{ {OWNER} {{ MostRecent 1 }} {} {{ Timestamp 9 }} }}",
            OWNER + 1
        ),
    )?;
    assert!(account(steam, PROFILES[0])?.owned);
    assert!(!account(steam, NTE_TW)?.owned);
    let cache = path.with_file_name("librarycache");
    fs::create_dir(&cache)?;
    fs::write(cache.join("4706890.json"), "[]")?;
    assert!(account(steam, NTE_TW)?.owned);
    let library = steam.join("library two");
    fs::create_dir_all(library.join("steamapps"))?;
    fs::create_dir(steam.join("steamapps"))?;
    fs::write(
        steam.join(r"steamapps\libraryfolders.vdf"),
        render(&json!({"libraryfolders":{"0":steam,"1":{"path":library}}})),
    )?;
    let acf = library.join("steamapps").join(PROFILES[3].manifest_name());
    fs::write(
        &acf,
        format!("AppState {{ appid 4508340 LastOwner {} }}", OWNER + 1),
    )?;
    let local = account(steam, PROFILES[3])?;
    assert!(local.installed && !local.owned);
    fs::write(
        &acf,
        format!("AppState {{ appid 4508340 LastOwner {OWNER} }}"),
    )?;
    fs::write(
        &login,
        format!(
            "users {{ {OWNER} {{ Timestamp 9 }} {} {{ Timestamp 2 }} }}",
            OWNER + 1
        ),
    )?;
    assert!(account(steam, PROFILES[3])?.owned);
    fs::write(
        &login,
        format!("users {{ {OWNER} {{ }} {} {{ }} }}", OWNER + 1),
    )?;
    assert!(account(steam, PROFILES[3]).is_err());
    Ok(())
}

fn words(data: &mut Vec<u8>, values: &[u32]) {
    data.extend(values.iter().copied().flat_map(u32::to_le_bytes));
}

const KEYS: [&str; 12] = [
    "appinfo",
    "config",
    "launch",
    "0",
    "executable",
    "depots",
    "branches",
    "public",
    "buildid",
    "4732691",
    "manifests",
    "gid",
];

fn payload(indexed: bool, build: &str) -> Vec<u8> {
    let mut data = vec![];
    for index in [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 7, 11] {
        let value = match index {
            4 => Some("Endfield.exe"),
            8 => Some(build),
            11 => Some("987"),
            _ => None,
        };
        data.push(u8::from(value.is_some()));
        if indexed {
            words(&mut data, &[index as u32]);
        } else {
            data.extend_from_slice(KEYS[index].as_bytes());
            data.push(0);
        }
        if let Some(s) = value {
            data.extend_from_slice(s.as_bytes());
            data.push(0);
            let closing = match index {
                4 => 3,
                8 => 2,
                _ => 6,
            };
            data.extend(std::iter::repeat_n(8, closing));
        }
    }
    data
}

#[test]
fn read_legacy_and_sharded_caches_without_falling_back_on_corruption() -> Result<()> {
    let root = tempfile::tempdir()?;
    let steam = root.path();
    let profile = PROFILES[0];
    let cache = steam.join("appcache");
    assert!(find_metadata(steam, profile)?.is_none());
    fs::create_dir_all(cache.join("appinfo"))?;
    let table = KEYS.join("\0") + "\0";
    for version in [0x27, 0x28, 0x29] {
        let mut data = vec![];
        words(&mut data, &[0x07564400 + version, 1]);
        let body = payload(version == 0x29, "100");
        let header = if version == 0x27 { 40 } else { 60 };
        let size = header + body.len() as u32;
        if version == 0x29 {
            words(&mut data, &[28 + size, 0]);
        }
        words(&mut data, &[profile.app_id, size]);
        data.extend(vec![0; header as usize]);
        data.extend(body);
        words(&mut data, &[0]);
        if version == 0x29 {
            words(&mut data, &[KEYS.len() as u32]);
            data.extend_from_slice(table.as_bytes());
        }
        fs::write(cache.join("appinfo.vdf"), data)?;
        assert_eq!(metadata(steam, profile)?.build, "100");
    }
    let shard = cache.join(r"appinfo\appinfo_25.vdf");
    let mut data = vec![];
    let body = payload(true, "200");
    let size = 20 + body.len() as u32;
    words(
        &mut data,
        &[
            0x0756442a,
            1,
            0x25,
            256,
            2,
            164,
            KEYS.len() as u32,
            table.len() as u32,
            24 + size,
            0,
            0,
        ],
    );
    words(&mut data, &[208802, 0, 24, 68]);
    data.extend([0; 68]);
    words(&mut data, &[profile.app_id, 24, size, 64]);
    data.extend([0; 64]);
    data.extend_from_slice(table.as_bytes());
    data.extend([0; 44]);
    data.extend(body);
    fs::write(&shard, &data)?;
    let info = metadata(steam, profile)?;
    assert_eq!(info.build, "200");
    assert_eq!(info.depots["4732691"], "987");
    fs::write(shard, &data[..data.len() - 1])?;
    assert!(metadata(steam, profile).is_err());
    Ok(())
}
