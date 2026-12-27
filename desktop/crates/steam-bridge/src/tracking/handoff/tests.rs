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
fn the_steam_side_starts_the_program_once_with_the_prepared_arguments() -> Result<()> {
    let dir = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR"))?;
    let root = dir.path();
    let p = PROFILES[0];
    let game = root.join("Mira Steam Fixture.exe");
    fs::copy(system_program("sort.exe"), &game)?;
    fs::write(root.join("input file.txt"), "b\r\na\r\n")?;
    let config = RuntimeConfig {
        game: game.clone(),
        qaqr_user_data: root.into(),
        ..Default::default()
    };
    let request = Start {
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
        let mut child = start_from_pipe(&mut pipe, p, &config)?;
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
