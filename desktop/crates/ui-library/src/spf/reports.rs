//! What is wrong with manifests, file by file, on a sheet.

use std::{path::Path, rc::Rc};

use qaqr_core::{
    api::{
        desktop,
        spf::{self, LoadError, Severity, said},
        spf_mods::Report,
    },
    task,
};
use qaqr_ui::{label::tooltip, prelude::*};

/// Something wrong in a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    /// The Mod, or the file where that is not known.
    pub title: SharedString,
    pub file: SharedString,
    /// 0 for the whole file.
    pub line: u32,
    pub severity: Severity,
    pub text: SharedString,
    /// The line itself.
    pub source: SharedString,
}

impl From<LoadError> for Finding {
    fn from(error: LoadError) -> Self {
        // One without a Mod is about SPF's own settings, or about a work that cannot be played.
        let is_settings = error.file.ends_with(".ini") && !error.file.ends_with("set.ini");
        let (title, text) = match (error.mod_id.is_empty(), is_settings) {
            (false, _) => (error.mod_id, error.text),
            (true, true) => (t!("desktop.spf.errors.settings"), said::setting(&error.text)),
            (true, false) => (t!("desktop.spf.pages.motion"), said::movement(&error.text)),
        };
        Self {
            title: title.into(),
            file: error.file.into(),
            line: error.line,
            severity: error.severity,
            text: text.into(),
            source: error.source.trim().to_owned().into(),
        }
    }
}

/// The findings of a checked Mod. They are named by the file, as it is the same Mod.
pub(super) fn of_reports(reports: Vec<Report>, folder: &Path) -> Vec<Finding> {
    let of_report = |report: Report| {
        let place = report.file.strip_prefix(folder).unwrap_or(&report.file).display().to_string();
        let file = report.file.display().to_string();
        report.messages.into_iter().map(move |message| Finding {
            title: place.clone().into(),
            file: file.clone().into(),
            line: message.line,
            severity: message.severity,
            text: message.text.into(),
            source: SharedString::default(),
        })
    };
    reports.into_iter().flat_map(of_report).collect()
}

/// Opens the file of a finding in the program the user edits such files with.
fn open_file(file: SharedString, window: &mut Window, cx: &mut App) {
    window
        .spawn(cx, async move |cx| {
            let path = file.to_string();
            if let Err(error) = task::attempt(move || desktop::open_path_in_explorer(Path::new(&path))).await {
                let _ = cx.update(|window, cx| Toast::error(&error).show_in(window, cx));
            }
        })
        .detach();
}

/// A row for each, as settings have them.
pub fn rows(findings: &[Finding]) -> Vec<SettingRow> {
    let row = |(index, finding): (usize, &Finding)| {
        let tone = if finding.severity == Severity::Error { Tone::Danger } else { Tone::Warning };
        let file = finding.file.rsplit(['\\', '/']).next().unwrap_or_default().to_owned();
        let place = match finding.line {
            0 => file,
            line => t!("desktop.spf.diagnostics.place", file = file, line = line),
        };
        let path = finding.file.clone();
        SettingRow::new(("finding", index), finding.title.clone())
            .description(place)
            .note(tone, finding.text.clone())
            .when(!finding.file.is_empty(), |row| {
                row.control(
                    IconButton::new(("open-finding", index), Lucide::FolderOpen, t!("desktop.spf.errors.open"))
                        .small()
                        .on_click(move |_, window, cx| open_file(path.clone(), window, cx)),
                )
            })
            .when(!finding.source.is_empty(), |row| row.child(Source(finding.source.clone())))
    };
    findings.iter().enumerate().map(row).collect()
}

#[derive(IntoElement)]
struct Source(SharedString);

impl RenderOnce for Source {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let tokens = cx.tokens();
        div()
            .id("source")
            .mb(px(8.))
            .px(px(10.))
            .py(px(6.))
            .truncate()
            .rounded(radius::CONTROL)
            .bg(tokens.field)
            .font_family(theme::FONT_MONO)
            .text_size(text::SMALL)
            .text_color(tokens.fg2)
            .tooltip(tooltip(self.0.clone()))
            .child(self.0)
    }
}

struct Errors {
    found: Option<Rc<Vec<Finding>>>,
    truncated: bool,
    error: Option<SharedString>,
}

impl Errors {
    fn read(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let answer = task::attempt(spf::errors).await;
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok(answer) => {
                        this.truncated = answer.truncated;
                        this.found = Some(Rc::new(answer.errors.into_iter().map(Finding::from).collect()));
                        this.error = None;
                    }
                    Err(error) => this.error = Some(error.to_string().into()),
                }
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for Errors {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(error) = self.error.clone() {
            let this = cx.weak_entity();
            return InlineError::new(error)
                .on_retry(move |_, cx| {
                    let _ = this.update(cx, |this, cx| this.read(cx));
                })
                .into_any_element();
        }
        let Some(found) = self.found.clone() else {
            return Skeleton::new().height(px(120.)).corner(radius::CARD).into_any_element();
        };
        if found.is_empty() {
            return EmptyState::new(Lucide::CircleCheck, t!("desktop.spf.diagnostics.noErrors")).into_any_element();
        }
        let more = self.truncated.then(|| t!("desktop.spf.diagnostics.truncated", count = found.len()));
        SettingGroup::new("").children(rows(&found)).children(more.map(|text| Notice::new(Tone::Info, text))).into_any_element()
    }
}

/// Shows what SPF found in the Mods of the running game.
pub fn show_errors(window: &mut Window, cx: &mut App) {
    let errors = cx.new(|cx| {
        let mut errors = Errors { found: None, truncated: false, error: None };
        errors.read(cx);
        errors
    });
    Sheet::new(t!("desktop.spf.diagnostics.errors")).width(px(560.)).body(errors).open(window, cx);
}

#[cfg(test)]
mod tests {
    use super::{Finding, LoadError, Path, Report, Severity, of_reports};
    use qaqr_core::api::spf_mods::Message;

    #[test]
    fn a_checked_file_is_named_by_its_place_in_the_mod() {
        let message = Message { severity: Severity::Warning, line: 4, text: "Unknown field".into() };
        let report = Report { file: r"D:\Mods\Coat\more\x.spf.ini".into(), messages: vec![message], ..Default::default() };
        let found = of_reports(vec![report], Path::new(r"D:\Mods\Coat"));
        assert_eq!((found[0].title.as_ref(), found[0].line, found[0].severity), (r"more\x.spf.ini", 4, Severity::Warning));
    }

    #[test]
    fn what_belongs_to_no_mod_says_what_it_is_about() {
        let title = |mod_id: &str, file: &str| {
            Finding::from(LoadError { mod_id: mod_id.into(), file: file.into(), ..Default::default() }).title.to_string()
        };
        let settings = qaqr_core::t!("desktop.spf.errors.settings");
        let motion = qaqr_core::t!("desktop.spf.pages.motion");
        assert_eq!([title("Coat", r"D:\a\mod.ini"), title("", r"D:\SPF\view.ini"), title("", "")], ["Coat".to_owned(), settings, motion]);
    }
}
