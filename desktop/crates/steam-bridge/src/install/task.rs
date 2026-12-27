//! Steam invokes the per-user task when it needs to open Mira outside the game's process tree.
use std::{fs, os::windows::process::CommandExt, process::Command};

use anyhow::{Result, ensure};
use uuid::Uuid;
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

use crate::model::{Profile, system_program, user_sid};

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn scheduler() -> Command {
    let mut cmd = Command::new(system_program("schtasks.exe"));
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

fn run(cmd: &mut Command) -> Result<()> {
    let out = cmd.output()?;
    ensure!(
        out.status.success(),
        "设置 Steam 桥接计划任务失败：{}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(())
}

pub(super) fn register(profile: Profile) -> Result<()> {
    // Queuing lets the request to start Mira follow a repair that's just finishing.
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Steam Bridge: {name}</Description></RegistrationInfo>
  <Triggers/>
  <Principals><Principal id="Author"><UserId>{sid}</UserId><LogonType>InteractiveToken</LogonType>
    <RunLevel>HighestAvailable</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>Queue</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit><Enabled>true</Enabled>
  </Settings>
  <Actions Context="Author"><Exec><Command>{exe}</Command><Arguments>--assist {id}</Arguments>
    <WorkingDirectory>{home}</WorkingDirectory></Exec></Actions>
</Task>"#,
        name = escape(profile.steam_name),
        sid = user_sid()?,
        exe = escape(&profile.runtime_exe().to_string_lossy()),
        id = profile.id,
        home = escape(&profile.home().to_string_lossy()),
    );
    let data: Vec<_> = std::iter::once(0xfeff)
        .chain(xml.encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect();
    let file = profile.home().join(format!("task-{}.xml", Uuid::new_v4()));
    let task = profile.task_name()?;
    fs::write(&file, data)?;
    let result = run(scheduler()
        .args(["/create", "/tn", &task, "/xml"])
        .arg(&file)
        .arg("/f"));
    let _ = fs::remove_file(file);
    result
}

pub(super) fn delete(task: &str) -> Result<()> {
    if scheduler()
        .args(["/query", "/tn", task])
        .output()?
        .status
        .success()
    {
        run(scheduler().args(["/delete", "/tn", task, "/f"]))?;
    }
    Ok(())
}
