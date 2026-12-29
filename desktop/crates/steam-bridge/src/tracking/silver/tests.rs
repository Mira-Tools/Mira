use super::*;
use crate::model::system_program;
use anyhow::Result;
use std::{
    io::Write,
    os::windows::process::CommandExt,
    process::{Child, Command, Stdio},
    time::SystemTime,
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

#[test]
fn both_shutdown_logs_must_belong_to_the_current_client() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let logs = temp.path();
    let cef = logs.join("cef3.log");
    let net = logs.join("netsilver_20261227.log");
    let id = Receipt::new(std::process::id()).unwrap();
    let line =
        |pid| format!("[{pid}:20:1227/204557.453:WARNING] Pref observer found at shutdown.\n");
    fs::write(&cef, line(id.pid))?;
    assert!(!shutdown_logged(&id, logs));
    fs::write(
        &net,
        "SilverSocketWorker.cpp::SilverNet::ShutdownAllWorkers +220",
    )?;
    assert!(shutdown_logged(&id, logs));
    fs::write(&cef, line(id.pid * 10))?;
    assert!(!shutdown_logged(&id, logs));
    fs::write(&cef, line(id.pid))?;
    let later = Receipt {
        pid: id.pid,
        started: modified(&cef).unwrap() + 1,
    };
    assert!(!shutdown_logged(&later, logs));
    File::options()
        .write(true)
        .open(&net)?
        .set_modified(SystemTime::now() - Duration::from_secs(60))?;
    assert!(!shutdown_logged(
        &Receipt {
            pid: id.pid,
            started: 1
        },
        logs
    ));
    Ok(())
}

#[test]
fn cef_statistics_can_follow_the_shutdown_record() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let logs = temp.path();
    let id = Receipt::new(std::process::id()).unwrap();
    let mut cef = File::create(logs.join("cef3.log"))?;
    cef.write_all(b"ordinary log line\n".repeat(5000).as_slice())?;
    writeln!(
        cef,
        "[{}:35016:1229/233445.276:WARNING] Pref observer found at shutdown.",
        id.pid
    )?;
    cef.write_all(
        b"Histogram: Windows.ProcessorVirtualizationFirmwareEnabled\n"
            .repeat(6400)
            .as_slice(),
    )?;
    drop(cef);
    fs::write(
        logs.join("netsilver_today.log"),
        "SilverNet::ShutdownAllWorkers",
    )?;
    assert!(shutdown_logged(&id, logs));
    assert!(!shutdown_logged(
        &Receipt {
            pid: id.pid + 1,
            started: id.started
        },
        logs
    ));
    Ok(())
}

#[test]
fn activity_a_window_or_an_unknown_read_restarts_the_quiet_period() {
    let mut exit = Shutdown::default();
    let now = Instant::now();
    let first = Some((80, 12, 6));
    let changed = Some((80, 12, 7));
    assert!(!exit.observe(now, first));
    assert!(!exit.observe(now + QUIET, changed));
    assert!(!exit.observe(now + QUIET * 2, None));
    assert!(!exit.observe(now + QUIET * 3, changed));
    assert!(!exit.observe(now + QUIET * 4 - Duration::from_millis(1), changed));
    assert!(exit.observe(now + QUIET * 4, changed));
}

#[test]
fn steam_must_have_added_the_whole_chain_after_this_launch() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("gameprocess_log.txt");
    let mut out = File::create(&file)?;
    let line = |pid| format!("[time] AppID 480 adding PID {pid} as a tracked process\n");
    out.write_all(line(1).as_bytes())?;
    let trace = Trace {
        offset: out.metadata()?.len(),
        file,
    };
    for pid in [2, 3, 4] {
        out.write_all(line(pid).as_bytes())?;
    }
    assert!(!trace.tracked([1, 2, 3, 4]));
    for pid in [1, 2, 3, 40] {
        out.write_all(line(pid).as_bytes())?;
    }
    assert!(!trace.tracked([1, 2, 3, 4]));
    out.write_all(line(4).as_bytes())?;
    assert!(trace.tracked([1, 2, 3, 4]));
    Ok(())
}

// Real harmless processes give us the Windows creation time, path, activity
// and window behaviour. Only parent links are supplied by the fixture.
fn child(path: &Path, parent: u32, list: &mut Vec<Process>) -> Result<Child> {
    fs::create_dir_all(path.parent().unwrap())?;
    if !path.exists() {
        fs::copy(system_program("sort.exe"), path)?;
    }
    let child = Command::new(path)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    list.push(Process {
        pid: child.id(),
        parent,
        name: path.file_name().unwrap().to_string_lossy().into_owned(),
    });
    Ok(child)
}

#[test]
fn only_this_launchers_hidden_children_retire_after_the_client_exits() -> Result<()> {
    let temp = tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR"))?;
    let root = temp.path();
    let game = root.join("Silver Palace").join(BOOT);
    let image = root
        .join(r"Silver Palace\SilverPalace\Binaries\Win64")
        .join(CLIENT);
    let launcher = root.join(r"1.2.3\SilverPalaceLauncherCN.exe");
    let monitor = monitor_path(&game, &launcher).unwrap();
    assert!(
        monitor_path(
            &game,
            &root.join(r"elsewhere\sub\SilverPalaceLauncherCN.exe")
        )
        .is_none()
    );
    let mut list = Vec::new();
    let mut aurora = child(&root.join("Aurora.exe"), 0, &mut list)?;
    let first = Instance::read(aurora.id()).unwrap();
    let mut tray = child(&launcher, aurora.id(), &mut list)?;
    let mut owned = child(&monitor, tray.id(), &mut list)?;
    let mut other = child(&monitor, 0, &mut list)?;
    let mut boot = child(&game, tray.id(), &mut list)?;
    let mut client = child(&image, boot.id(), &mut list)?;
    let app = Profile::get("test-silver-session", 0)?;
    let session = Session::find(&first, &game, &image, &list, None).unwrap();
    assert_eq!(session.monitors.len(), 1);
    assert!(process::activity(client.id(), session.client.id.started).is_some());
    assert!(process::activity(client.id(), session.client.id.started + 1).is_none());
    let mut stale = Instance::read(other.id()).unwrap();
    stale.id.started += 1;
    stale.close_hidden(app);
    list[1].parent = 0;
    assert!(Session::find(&first, &game, &image, &list, None).is_none());
    session.retire(&first, app);
    assert!(client.try_wait()?.is_none() && tray.try_wait()?.is_none());
    drop(client.stdin.take());
    client.wait()?;
    let mut restart = child(&game, tray.id(), &mut list)?;
    session.retire(&first, app);
    assert!(restart.try_wait()?.is_none() && tray.try_wait()?.is_none());
    drop(restart.stdin.take());
    restart.wait()?;
    session.retire(&first, app);
    for child in [&mut aurora, &mut tray, &mut owned, &mut boot] {
        assert!(child.try_wait()?.is_some());
    }
    assert!(other.try_wait()?.is_none());
    drop(other.stdin.take());
    other.wait()?;
    Ok(())
}
