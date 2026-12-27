use super::*;
use crate::model::{PROFILES, system_program};
use std::fs;

fn order(p: Profile) -> Ticket {
    let pid = std::process::id();
    Ticket {
        app: p.app_id,
        pid,
        started: process::start_ticks(pid).unwrap(),
        at: SystemTime::now(),
        launch: true,
    }
}

#[test]
fn a_prepared_loader_must_belong_to_the_selected_game() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let game = root.join("Endfield.exe");
    let loader = root.join("EFMRLoader.exe");
    fs::write(&loader, [])?;
    let p = PROFILES[0];
    let config = RuntimeConfig {
        game: game.clone(),
        qaqr_user_data: root.into(),
        ..Default::default()
    };
    let mut request = Start {
        controller: Controller::Default,
        watch_exit: false,
        client: None,
        record_time: None,
        game_id: p.id.into(),
        game: game.clone(),
        user_data: root.into(),
        program: loader,
        folder: root.into(),
        arguments: vec![
            "--game".into(),
            game.display().to_string(),
            "--request".into(),
            "会话".into(),
        ],
    };
    assert!(request.eligible(p, &config)?);
    request.arguments[1] = root.join("other/Endfield.exe").display().to_string();
    assert!(!request.eligible(p, &config)?);
    request.arguments[1] = game.display().to_string();
    request
        .arguments
        .extend(["--start".into(), "manual".into()]);
    assert!(!request.eligible(p, &config)?);
    request.arguments.clear();
    request.program = system_program("sort.exe");
    assert!(!request.eligible(p, &config)?);
    Ok(())
}

#[test]
fn a_late_callback_cannot_launch_after_local_fallback() -> Result<()> {
    let ticket = order(PROFILES[1]);
    let server = listen(&ticket)?;
    assert!(accept(&server, Duration::from_millis(70)).is_err());
    drop(server);
    assert!(connect(&ticket).is_err());
    Ok(())
}

#[test]
fn spacewar_only_launches_the_selected_game_and_tracks_the_shipping_client() -> Result<()> {
    let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR"))?;
    let root = dir.path();
    let p = Profile::get("silver-palace", 0)?;
    let game = root.join("SilverPalaceClient.exe");
    let client = root.join(r"SilverPalace\Binaries\Win64\SilverPalaceClient-Win64-Shipping.exe");
    let loader = root.join("Aurora.exe");
    fs::write(&game, [])?;
    fs::write(&loader, [])?;
    let mut start = Start {
        game_id: p.id.into(),
        game: game.clone(),
        client: Some(client.clone()),
        watch_exit: true,
        record_time: None,
        program: loader,
        folder: root.into(),
        user_data: root.into(),
        arguments: vec!["--quick-start".into()],
        controller: Controller::Steam,
    };
    let config = start.shared_config(p)?;
    assert!(start.eligible(p, &config)?);
    assert_eq!(config.image(p)?, client);
    start.program = game;
    start.arguments.clear();
    assert!(start.eligible(p, &config)?);
    assert!(start.shared_config(PROFILES[0]).is_err());
    start.controller = Controller::Direct;
    assert!(start.shared_config(p).is_err());
    start.controller = Controller::Steam;
    start.client = Some(root.join("other.exe"));
    assert!(start.shared_config(p).is_err());
    Ok(())
}

#[test]
fn silver_receipts_are_opt_in_and_identify_the_program_that_was_started() -> Result<()> {
    let temp = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR"))?;
    let root = temp.path();
    let p = Profile::get("silver-palace", 0)?;
    let game = root.join("SilverPalaceClient.exe");
    fs::copy(system_program("sort.exe"), &game)?;
    fs::write(root.join("input.txt"), "b\r\na\r\n")?;
    let mut request = serde_json::json!({
        "gameId": p.id, "game": game, "program": game, "userData": root, "folder": root,
        "controller": "steam", "arguments": ["input.txt"],
        "client": root.join(r"SilverPalace\Binaries\Win64\SilverPalaceClient-Win64-Shipping.exe")
    });
    let mut ticket = order(p);
    ticket.app = SPACEWAR;
    let mut sender = listen(&ticket)?;
    let mut host = connect(&ticket)?;
    accept(&sender, Duration::from_secs(2))?;
    for watch in [false, true] {
        if watch {
            request["watchExit"] = true.into();
        }
        write_message(&mut sender, &serde_json::to_vec(&request)?)?;
        let (mut child, _, receipt) = start_from_pipe(&mut host, p, None)?;
        assert_eq!(receipt.is_some(), watch);
        if let Some(receipt) = receipt {
            let ack = serde_json::to_value(receipt)?;
            assert_eq!(ack["pid"], child.id());
            assert_eq!(ack["started"].as_i64(), process::start_ticks(child.id()));
        }
        assert!(child.wait()?.success());
    }
    Ok(())
}

#[test]
fn store_and_spacewar_start_the_program_once_with_the_prepared_arguments() -> Result<()> {
    handoff(false)?;
    handoff(true)
}

fn handoff(shared: bool) -> Result<()> {
    let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR"))?;
    let root = dir.path();
    let p = if shared {
        Profile::get("new-game", 0)?
    } else {
        PROFILES[0]
    };
    let game = root.join("Mira Steam Fixture.exe");
    fs::copy(system_program("sort.exe"), &game)?;
    fs::write(root.join("input file.txt"), "b\r\na\r\n")?;
    let config = RuntimeConfig {
        game: game.clone(),
        qaqr_user_data: root.into(),
        ..Default::default()
    };
    let request = Start {
        watch_exit: false,
        controller: if shared {
            Controller::Steam
        } else {
            Controller::Default
        },
        client: None,
        record_time: None,
        game_id: p.id.into(),
        game: game.clone(),
        user_data: root.into(),
        program: game,
        folder: root.into(),
        arguments: vec![
            "input file.txt".into(),
            "/O".into(),
            "排序 output.txt".into(),
        ],
    };
    let ticket = order(p);
    let mut server = listen(&ticket)?;
    let receiver = thread::spawn(move || -> Result<()> {
        // Steam takes time to prepare the launch after Mira starts listening.
        thread::sleep(Duration::from_millis(80));
        let mut pipe = connect(&ticket)?;
        let (mut child, _, receipt) = start_from_pipe(&mut pipe, p, (!shared).then_some(&config))?;
        assert!(receipt.is_none());
        write_message(&mut pipe, &[])?;
        assert!(child.wait()?.success());
        Ok(())
    });
    assert_eq!(accept(&server, Duration::from_secs(4))?, std::process::id());
    write_message(&mut server, &serde_json::to_vec(&request)?)?;
    assert!(read_message(&mut server)?.is_empty());
    receiver.join().unwrap()?;
    assert_eq!(
        fs::read_to_string(root.join("排序 output.txt"))?
            .lines()
            .collect::<Vec<_>>(),
        ["a", "b"]
    );
    Ok(())
}

#[test]
fn input_and_timing_pick_only_one_entry_and_direct_never_uses_the_overlay() {
    use Controller::*;
    for timer in [None, Some(false), Some(true)] {
        assert_eq!(plan(true, Steam, timer), Plan::Dedicated);
        assert_eq!(plan(false, Steam, timer), Plan::Spacewar);
    }
    assert_eq!(plan(true, Default, None), Plan::Dedicated);
    assert_eq!(plan(true, Direct, None), Plan::Track);
    assert_eq!(plan(false, Default, None), Plan::Local);
    assert_eq!(plan(false, Direct, None), Plan::Local);
    for bound in [true, false] {
        assert_eq!(plan(bound, Default, Some(false)), Plan::Local);
        assert_eq!(plan(bound, Direct, Some(false)), Plan::Local);
        assert_eq!(plan(bound, Direct, Some(true)), Plan::Track);
    }
    assert_eq!(plan(false, Default, Some(true)), Plan::Track);
}
