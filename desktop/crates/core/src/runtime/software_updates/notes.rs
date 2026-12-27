//! The release history embedded in this build. Only upgrades of the manager open it automatically.

use super::{Service, VERSION, newer_version, parts, service};
use crate::{
    logger,
    support::history::{Area, Level, LogFilter},
};

const HISTORIES: [(&str, &str); 4] = [
    ("zh", include_str!("../../../../../../docs/updates/zh.md")),
    ("en", include_str!("../../../../../../docs/updates/en.md")),
    ("fr", include_str!("../../../../../../docs/updates/fr.md")),
    ("ru", include_str!("../../../../../../docs/updates/ru.md")),
];

fn localized() -> (&'static str, &'static str) {
    let language = crate::i18n::language().split('-').next().unwrap_or_default();
    HISTORIES.into_iter().find(|(code, _)| *code == language).unwrap_or(HISTORIES[0])
}

#[derive(Debug)]
pub struct Change {
    pub kind: String,
    pub text: String,
}

#[derive(Debug)]
pub struct ManagerRelease {
    pub version: String,
    pub details: String,
    pub changes: Vec<Change>,
}

#[derive(Debug)]
pub struct ComponentUpdate {
    pub name: String,
    pub from: String,
    pub to: String,
    pub changes: Vec<Change>,
}

#[derive(Default, Debug)]
pub struct UpdateNotes {
    pub releases: Vec<ManagerRelease>,
    pub components: Vec<ComponentUpdate>,
}

impl UpdateNotes {
    pub fn history() -> Self {
        Self::between(localized().1, "0.0.0", VERSION)
    }

    /// The current GitHub release has the same layout. Older releases use free-form Markdown.
    pub fn preview(version: &str, body: &str) -> Option<Self> {
        let body = body.replace("\r\n", "\n");
        let text = match body.split_once("\n---\n") {
            Some((_, chinese)) if localized().0 == "zh" => format!("## v{version}\n{chinese}"),
            Some((english, _)) => english.to_owned(),
            None => body,
        };
        let notes = Self::between(&text, "0.0.0", version);
        (notes.releases.len() == 1 && notes.releases[0].version == version).then_some(notes)
    }

    fn between(source: &str, from: &str, to: &str) -> Self {
        let mut notes = Self::default();
        let mut selected = false;
        let mut component = None;
        for line in source.lines().map(str::trim) {
            if let Some(version) = line.strip_prefix("## v") {
                component = None;
                selected = newer_version(version, from) && !newer_version(version, to);
                if selected {
                    let anchor = version.replace('.', "");
                    let language = localized().0;
                    notes.releases.push(ManagerRelease {
                        version: version.into(),
                        details: format!("https://github.com/Mira-Tools/Mira/blob/v{to}/docs/updates/{language}.md#v{anchor}"),
                        changes: Vec::new(),
                    });
                }
                continue;
            }
            if !selected {
                continue;
            }
            if let Some(summary) = line.strip_prefix("<summary>").and_then(|s| s.strip_suffix("</summary>")) {
                let Some((name, versions)) = summary.split_once('：').or_else(|| summary.split_once(" · ")) else { continue };
                let Some((old, new)) = versions.split_once(" 更新至 ").or_else(|| versions.split_once(" → ")) else { continue };
                // Newest first. Across skipped releases a component has one row and one version range.
                let index = notes.components.iter().position(|item| item.name == name).unwrap_or_else(|| {
                    notes.components.push(ComponentUpdate {
                        name: name.into(),
                        from: old.into(),
                        to: new.into(),
                        changes: Vec::new(),
                    });
                    notes.components.len() - 1
                });
                notes.components[index].from = old.into();
                component = Some(index);
            } else if line == "</details>" {
                component = None;
            } else if let Some((kind, text)) = line.strip_prefix("- **").and_then(|s| s.split_once("** ")) {
                let change = Change { kind: kind.into(), text: text.into() };
                if let Some(index) = component {
                    notes.components[index].changes.push(change);
                } else if let Some(release) = notes.releases.last_mut() {
                    release.changes.push(change);
                }
            }
        }
        notes.releases.retain(|release| !release.changes.is_empty());
        notes
    }
}

/// Older portable builds recorded the running version only in the startup log. Read it once
/// when no update transaction or saved version is available. The newest start is this one.
fn previous_start() -> Option<String> {
    let filter = LogFilter { area: Some(Area::System), level: Some(Level::Info), ..Default::default() };
    let page = logger::history().list(&filter).ok()?;
    let mut versions = page.rows.iter().filter_map(|row| {
        let version = row.title.strip_prefix("Mira ").or_else(|| row.title.strip_prefix("QAQR "))?;
        parts(version).map(|_| version)
    });
    if versions.next()? != VERSION {
        return None;
    }
    versions.next().map(str::to_owned)
}

impl Service {
    pub(super) fn upgrade_from(&self, confirmed: Option<String>, previous: impl FnOnce() -> Option<String>) -> Option<String> {
        let last = self.lock().saved.last_run_version.clone();
        if last != self.version && let Err(error) = self.update(|saved| saved.last_run_version.clone_from(&self.version)) {
            log::warn!("saving the running version: {error:#}");
        }
        let from = confirmed.or_else(|| if last.is_empty() { previous() } else { Some(last) })?;
        newer_version(&self.version, &from).then_some(from)
    }
}

/// Called once by the main window, after it confirms a pending update.
pub fn after_upgrade() -> Option<UpdateNotes> {
    let service = service();
    let installer = service.installer.as_ref()?;
    if installer.state().interrupted {
        return None;
    }
    let from = service.upgrade_from(installer.confirmed_from(), previous_start)?;
    let notes = UpdateNotes::between(localized().1, &from, VERSION);
    (!notes.releases.is_empty() || !notes.components.is_empty()).then_some(notes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skipped_versions_are_grouped_with_one_range_per_component() {
        let history = r#"## v2.1.0
- **新增** 近期更新
## v2.0.5
- **改进** 导入
<summary>EFMR：1.1.0.296 更新至 1.1.0.304</summary>
- **新增** 手柄
</details>
## v2.0.4
- **新增** 换装
<summary>EFMR：1.1.0.289 更新至 1.1.0.296</summary>
- **改进** 菜单
</details>
## v2.0.3
- **改进** 首次启动"#;
        let notes = UpdateNotes::between(history, "2.0.3", "2.1.0");
        let versions: Vec<_> = notes.releases.iter().map(|item| item.version.as_str()).collect();
        assert_eq!(versions, ["2.1.0", "2.0.5", "2.0.4"]);
        let efmr: Vec<_> = notes.components.iter().filter(|item| item.name == "EFMR").collect();
        assert_eq!(efmr.len(), 1);
        assert_eq!((efmr[0].from.as_str(), efmr[0].to.as_str()), ("1.1.0.289", "1.1.0.304"));
        assert_eq!(efmr[0].changes.len(), 2);
        assert!(UpdateNotes::between(history, "2.0.5", "2.1.0").components.is_empty());
        assert_eq!(UpdateNotes::between(history, "2.0.3", "2.0.4").releases.len(), 1);
        assert!(UpdateNotes::preview("2.1.0", "旧式说明").is_none());
    }

    #[test]
    fn the_bundled_history_includes_the_current_release() {
        for (language, history) in HISTORIES {
            let notes = UpdateNotes::between(history, "0.0.0", VERSION);
            assert_eq!(notes.releases[0].version, VERSION, "{language}");
            assert_eq!(notes.releases.len(), 5);
            assert!(notes.components.iter().all(|item| !item.changes.is_empty() && item.from != item.to));
        }
    }

    #[test]
    fn the_preview_shows_only_one_language() {
        let body = "## v2.1.0\r\n- **New** History\r\n\r\n---\r\n\r\n### Mira\r\n- **新增** 更新日志";
        let notes = UpdateNotes::preview("2.1.0", body).unwrap();
        assert_eq!(notes.releases[0].changes.len(), 1);
        assert_eq!(notes.releases[0].changes[0].text, "更新日志");
    }
}
