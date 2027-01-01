//! The programs that come with SPF for people who make Mods: `spf_validate` says what is wrong with a manifest by the rules
//! the game has, `spf_convert` writes one for a Mod that is a package and nothing else.

use std::{fs, time::Duration};

use super::pipe::Severity;
use crate::{
    characters::inventory::without_disabled_prefix,
    install::component_packages::{Component, active_package},
    json_store,
    mods::store,
    prelude::*,
    system::launch::Program,
};

const CHECK: &str = "tools/spf_validate.exe";
const DRAFT: &str = "tools/spf_convert.exe";
const MANIFEST: &str = "mod.ini";
/// How it begins when another Mod is missing.
const NEEDS: &str = "It needs the mod ";

/// Which of them the package has. Earlier ones had none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tools {
    pub check: bool,
    pub draft: bool,
}

fn program(name: &str) -> Option<PathBuf> {
    let (bundle, _) = active_package(Component::Spf).ok()?;
    bundle.files.get(name).filter(|file| file.is_file()).cloned()
}

pub fn tools() -> Tools {
    Tools { check: program(CHECK).is_some(), draft: program(DRAFT).is_some() }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Message {
    pub severity: Severity,
    /// 0 for the whole file.
    pub line: u32,
    pub text: String,
}

/// What the programs say about a file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Report {
    pub file: PathBuf,
    pub messages: Vec<Message>,
    /// The manifest that was written for a Mod.
    pub text: String,
}

fn run<T: serde::de::DeserializeOwned>(program: Option<PathBuf>, folder: &Path, more: &[&str]) -> Result<T> {
    let program = program.with_context(|| t!("desktop.spf.tools.missing"))?;
    let output = Program::new(program).arg(folder).arg("--json").args(more).timeout(Duration::from_secs(60)).run()?;
    // They end with 1 when something is wrong and say what it is all the same.
    serde_json::from_slice(&output.stdout).map_err(|_| {
        let said = [output.error_text(), output.text()].into_iter().find(|text| !text.trim().is_empty());
        Error::msg(t!("desktop.spf.tools.failed", reason = said.unwrap_or_default().trim()))
    })
}

/// Reads every manifest of a Mod.
pub fn check(folder: &Path) -> Result<Vec<Report>> {
    let mut reports: Vec<Report> = run(program(CHECK), folder, &[])?;
    // It sees this Mod alone. Which others are on is said on the page of the Mod.
    reports.iter_mut().for_each(|report| report.messages.retain(|message| !message.text.starts_with(NEEDS)));
    Ok(reports)
}

/// A manifest for the packages of a Mod, which is not written yet.
pub fn draft(folder: &Path) -> Result<Report> {
    // The program would take the name as it is on the disk, also of a Mod that is off. It makes an id of it by itself.
    let name = folder.file_name().unwrap_or_default().to_string_lossy();
    let name = without_disabled_prefix(&name);
    let mut report: Report = run(program(DRAFT), folder, &["--id", name, "--name", name])?;
    if report.text.trim().is_empty() {
        let reason = report.messages.iter().find(|message| message.severity == Severity::Error).map(|message| message.text.as_str());
        bail!(t!("desktop.spf.tools.failed", reason = reason.unwrap_or_default()));
    }
    report.text = without_place(&report.text, folder);
    Ok(report)
}

/// The file may be shared, so it does not name the folders of this PC.
fn without_place(text: &str, folder: &Path) -> String {
    text.replace(&format!("{}\\", folder.display()), "")
}

/// Gives a Mod this manifest. One it has is kept with the backups of its scripts.
pub fn write(folder: &Path, text: &str) -> Result<PathBuf> {
    let file = folder.join(MANIFEST);
    if let Some(old) = fs::read(&file).ok().filter(|old| old != text.as_bytes()) {
        // The name by which the backups are listed.
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
        store::archive(&store::owner(folder), &format!("{MANIFEST}.qaqm-inibak-{stamp}"), &old)?;
    }
    json_store::write_text(&file, text)?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::test_files::write as put;

    #[test]
    fn a_draft_names_files_without_the_folders_of_this_pc() {
        let text = "; Source: D:\\Mods\\长靴\\a_P.utoc\n[Mod]\nname=长靴\n";
        assert_eq!(without_place(text, Path::new("D:\\Mods\\长靴")), "; Source: a_P.utoc\n[Mod]\nname=长靴\n");
    }

    #[test]
    fn what_the_programs_say_is_read() {
        let checked = json!([{ "file": "D:\\Mods\\甲\\mod.ini", "mods": [{ "id": "a", "name": "A" }], "messages": [
            { "severity": "warning", "line": 4, "text": "Unknown field" }, { "severity": "error", "line": 0, "text": "Broken" }] }]);
        let reports: Vec<Report> = serde_json::from_value(checked).unwrap();
        assert_eq!((reports[0].messages[0].severity, reports[0].messages[0].line), (Severity::Warning, 4));
        assert!(reports[0].messages[1].severity == Severity::Error && reports[0].text.is_empty());
    }

    #[test]
    fn a_manifest_that_is_replaced_stays_among_the_backups() {
        let folder = tempfile::tempdir().unwrap();
        put(folder.path(), "mod.ini", "[Mod]\nid=old\n");
        write(folder.path(), "[Mod]\nid=new\n").unwrap();
        write(folder.path(), "[Mod]\nid=new\n").unwrap();
        assert_eq!(fs::read_to_string(folder.path().join("mod.ini")).unwrap(), "[Mod]\nid=new\n");
        let kept: Vec<(String, String)> = store::with(|db| {
            let mut rows = db.prepare("SELECT name,hash FROM archive WHERE owner=?")?;
            let rows = rows.query_map([store::owner(folder.path())], |row| Ok((row.get(0)?, row.get(1)?)))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
        .unwrap();
        assert_eq!(kept.len(), 1);
        assert!(kept[0].0.starts_with("mod.ini.qaqm-inibak-"));
        assert_eq!(store::load_bytes(&kept[0].1).unwrap(), b"[Mod]\nid=old\n");
    }
}
