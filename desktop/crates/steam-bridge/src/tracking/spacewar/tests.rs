use super::*;

#[test]
fn retry_after_saving_an_absent_option_replaces_only_the_exact_vdf() -> Result<()> {
    use std::{mem::offset_of, os::windows::ffi::OsStrExt};
    use windows_sys::Win32::Storage::FileSystem::FILE_RENAME_INFO;

    let temp = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR"))?;
    let owner = 123;
    // Reproduce the path alignment for which the old buffer had no spare UTF-16 unit.
    let root = (1..=4)
        .map(|n| temp.path().join("x".repeat(n)))
        .find(|root| {
            let path = root.join("userdata/123/config/localconfig.vdf");
            let name_bytes = path.as_os_str().encode_wide().count() * 2;
            (offset_of!(FILE_RENAME_INFO, FileName) + name_bytes).is_multiple_of(size_of::<usize>())
        })
        .context("missing aligned fixture")?;
    let folder = root.join("userdata/123/config");
    fs::create_dir_all(&folder)?;
    let file = folder.join("localconfig.vdf");
    let backup = root.join("pending.json");
    let exe = root.join("Mira/steam-bridge.exe");
    let before = r#""UserLocalConfigStore" { "Software" { "Valve" { "Steam" { "Apps" {
        "480" { "nested" { "key" "value" } "Playtime" "4" }
        "4732690" { "LaunchOptions" "endfield" }
        "3513350" { "LaunchOptions" "wuwa" }
    } } } } }"#;
    fs::write(&file, before)?;
    let mut pending = Installation {
        game_id: SHARED.into(),
        app_id: SPACEWAR,
        steam_root: root.clone(),
        runtime_executable: exe.clone(),
        ..Default::default()
    };
    steam::prepare(&mut pending, owner)?;
    assert_eq!(pending.original_launch_options, None);
    save(&backup, &pending)?;
    assert!(!steam::points_to_bridge(&pending)?);
    steam::validate(&pending)?;
    change(&root, owner, &exe, &backup, Some(load(&backup)?), true)?;
    assert!(steam::points_to_bridge(&pending)?);
    assert_eq!(fs::read_dir(&folder)?.count(), 1);
    let mut written = steam::parse(&fs::read_to_string(&file)?)?;
    let app = &mut written["userlocalconfigstore"]["software"]["valve"]["steam"]["apps"]["480"];
    assert_eq!(
        app.as_object_mut()
            .unwrap()
            .remove("launchoptions")
            .unwrap(),
        pending.managed_launch_options
    );
    assert_eq!(written, steam::parse(before)?);
    change(&root, owner, &exe, &backup, Some(pending), false)?;
    assert_eq!(fs::read_dir(&folder)?.count(), 1);
    assert_eq!(
        steam::parse(&fs::read_to_string(&file)?)?,
        steam::parse(before)?
    );
    Ok(())
}

#[test]
fn the_shared_entry_is_reserved_and_game_ids_never_enter_the_steam_command() -> Result<()> {
    assert!(Profile::get("silver-palace", SPACEWAR).is_err());
    let p = shared()?;
    assert_eq!(p.app_id, SPACEWAR);
    assert_eq!(p.manifest_name(), "appmanifest_480.acf");
    let game = Profile::get("silver-palace", 0)?;
    assert_ne!(game.home(), p.home());
    let ticket = Pending {
        game_id: game.id.into(),
        ticket: Ticket {
            app: SPACEWAR,
            pid: 1,
            started: 3,
            at: SystemTime::now(),
            launch: true,
        },
    };
    let bytes = serde_json::to_vec(&ticket)?;
    let pending: Pending = serde_json::from_slice(&bytes)?;
    assert!(pending.ticket.fresh(p));
    assert!(!pending.ticket.fresh(game));
    assert!(!String::from_utf8(bytes)?.contains("program"));
    Ok(())
}

#[test]
fn sharing_only_changes_the_real_spacewar_launch_option_and_can_be_undone() -> Result<()> {
    let root = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR"))?;
    let root = root.path();
    let config = root.join("userdata/123/config/localconfig.vdf");
    let acf = root.join("steamapps/appmanifest_480.acf");
    let example = root.join("steamapps/common/Spacewar").join(PROGRAM);
    let backup = root.join("backup/state.json");
    let exe = root.join("Mira/steam-bridge.exe");
    fs::create_dir_all(config.parent().unwrap())?;
    fs::create_dir_all(example.parent().unwrap())?;
    let before = r#""UserLocalConfigStore" { "Software" { "Valve" { "Steam" { "Apps" {
      "480" { "LaunchOptions" "-keep" "playtime" "2" }
      "4732690" { "LaunchOptions" "endfield" }
      "3513350" { "LaunchOptions" "wuwa" }
    } } } } }"#;
    let manifest = r#""AppState" { "appid" "480" "installdir" "Spacewar" }"#;
    fs::write(&config, before)?;
    assert_eq!(original(root)?, None);
    fs::write(&acf, manifest)?;
    assert!(original(root).is_err());
    fs::write(&example, b"example")?;
    assert_eq!(original(root)?, Some(example.clone()));
    change(root, 123, &exe, &backup, None, true)?;
    let state: Installation = load(&backup)?;
    assert_eq!(state.original_launch_options.as_deref(), Some("-keep"));
    assert!(
        state
            .managed_launch_options
            .ends_with("--bridge mira-spacewar -- %command%")
    );
    assert!(steam::points_to_bridge(&state)?);
    let changed = fs::read_to_string(&config)?;
    for untouched in [
        r#""playtime" "2""#,
        r#""LaunchOptions" "endfield""#,
        r#""LaunchOptions" "wuwa""#,
    ] {
        assert!(changed.contains(untouched));
    }
    fs::write(
        &config,
        changed.replace("mira-spacewar", "my-custom-launcher"),
    )?;
    assert!(change(root, 123, &exe, &backup, Some(state.clone()), false).is_err());
    assert!(backup.exists());
    fs::write(&config, changed)?;
    change(root, 123, &exe, &backup, Some(state), false)?;
    assert!(!backup.exists());
    assert_eq!(fs::read_to_string(config)?, before);
    assert_eq!(fs::read_to_string(acf)?, manifest);
    assert_eq!(fs::read(example)?, b"example");
    Ok(())
}
