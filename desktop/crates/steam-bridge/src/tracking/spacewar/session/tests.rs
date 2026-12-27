use super::*;
use crate::{
    model::{SPACEWAR, system_program},
    tracking::{Ticket, spacewar::follow},
};
use std::{
    os::windows::process::CommandExt,
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::SystemTime,
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

fn inbox(root: &Path) -> Inbox {
    let id = uuid::Uuid::new_v4();
    Inbox {
        path: root.join("playing.json"),
        gate: format!(r"Local\Mira-Test-Queue-{id}"),
        active: format!(r"Local\Mira-Test-Session-{id}"),
    }
}

fn request(game: &str, pid: u32, launch: bool) -> Pending {
    Pending {
        game_id: game.into(),
        ticket: Ticket {
            app: SPACEWAR,
            pid,
            started: process::start_ticks(pid).unwrap(),
            at: SystemTime::now(),
            launch,
        },
    }
}

fn client(root: &Path, name: &str) -> Result<Child> {
    let image = root.join(name);
    fs::copy(system_program("sort.exe"), &image)?;
    Ok(Command::new(image)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()?)
}

#[test]
fn two_clients_share_one_activation_until_both_exit() -> Result<()> {
    let root = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR"))?;
    let inbox = inbox(root.path());
    let timeout = Duration::from_secs(8);
    let (tx, rx) = mpsc::channel();
    let mut wakes = 0;
    thread::scope(|scope| -> Result<()> {
        let mut first = client(root.path(), "MiraTestClientA.exe")?;
        let mut second = client(root.path(), "MiraTestClientB.exe")?;
        inbox.send(
            request("test-a", first.id(), false),
            || false,
            || {
                wakes += 1;
                Ok(())
            },
        )?;
        let session = scope.spawn(|| {
            inbox.serve(|req| {
                let id = req.game_id.clone();
                tx.send(format!("start-{id}"))?;
                follow(req)?;
                tx.send(format!("end-{id}"))?;
                Ok(())
            })
        });
        assert_eq!(rx.recv_timeout(timeout)?, "start-test-a");
        inbox.send(
            request("test-b", second.id(), false),
            || true,
            || {
                wakes += 1;
                Ok(())
            },
        )?;
        assert_eq!(rx.recv_timeout(timeout)?, "start-test-b");
        assert_eq!(wakes, 1);
        assert!(first.wait()?.success());
        assert_eq!(rx.recv_timeout(timeout)?, "end-test-a");
        assert!(!session.is_finished() && process::locked(&inbox.active));
        assert!(second.wait()?.success());
        assert_eq!(rx.recv_timeout(timeout)?, "end-test-b");
        assert!(session.join().unwrap()?);
        Ok(())
    })?;
    assert!(!process::locked(&inbox.active));
    assert!(!inbox.path.exists());
    assert!(!inbox.serve(|_| unreachable!())?);
    Ok(())
}

#[test]
fn starts_during_steam_startup_queue_without_opening_another_entry() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let inbox = inbox(dir.path());
    let pid = std::process::id();
    let mut wake = 0;
    let mut post = |name, launch| {
        inbox.send(
            request(name, pid, launch),
            || false,
            || {
                wake += 1;
                Ok(())
            },
        )
    };
    post("new-game", true)?;
    post("another-game", false)?;
    assert_eq!(wake, 1);
    let (tx, rx) = mpsc::channel();
    assert!(inbox.serve(|req| {
        tx.send((req.game_id, req.ticket.launch))?;
        Ok(())
    })?);
    let mut seen: Vec<_> = rx.try_iter().collect();
    seen.sort();
    assert_eq!(
        seen,
        [("another-game".into(), false), ("new-game".into(), true)]
    );
    assert!(!inbox.path.exists());
    Ok(())
}

#[test]
fn failed_activation_and_expired_requests_cannot_start_games_later() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let inbox = inbox(dir.path());
    let ticket = || request("test", std::process::id(), true);
    assert!(
        inbox
            .send(ticket(), || false, || anyhow::bail!("Steam unavailable"))
            .is_err()
    );
    assert!(!inbox.path.exists());
    let mut old = ticket();
    old.ticket.started -= 1;
    save(&inbox.path, &old)?;
    assert!(inbox.serve(|_| unreachable!())?);
    assert!(!inbox.path.exists());
    Ok(())
}
