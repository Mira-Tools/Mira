//! Checking the manifest of a Mod, and making one for a Mod that is only a package.

use std::path::PathBuf;

use qaqr_core::{
    api::spf_mods::{self, Report},
    task,
};
use qaqr_ui::prelude::*;

use super::reports::{Finding, of_reports, rows};

struct Findings(Vec<Finding>);

impl Render for Findings {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        SettingGroup::new("").children(rows(&self.0))
    }
}

/// Reads the manifests of a Mod by the rules of the game and shows what is wrong, or says that nothing is.
pub fn check(title: SharedString, folder: PathBuf, window: &mut Window, cx: &mut App) {
    const MESSAGE: &str = "spf-check";
    Toast::new(t!("desktop.spf.manifest.checking")).key(MESSAGE).progress(None).show_in(window, cx);
    window
        .spawn(cx, async move |cx| {
            let place = folder.clone();
            let result = task::attempt(move || spf_mods::check(&place)).await;
            let _ = cx.update(|window, cx| match result.map(|reports| of_reports(reports, &folder)) {
                Ok(found) if found.is_empty() => {
                    Toast::new(t!("desktop.spf.manifest.fine", name = title)).success().key(MESSAGE).show_in(window, cx);
                }
                Ok(found) => {
                    Toast::dismiss(MESSAGE, cx);
                    let findings = cx.new(|_| Findings(found));
                    Sheet::new(t!("desktop.spf.manifest.found")).subtitle(title).width(px(560.)).body(findings).open(window, cx);
                }
                Err(error) => Toast::error(&error).key(MESSAGE).show_in(window, cx),
            });
        })
        .detach();
}

/// A manifest that was made, before it is written.
struct Draft {
    report: Report,
    notes: Vec<Finding>,
    saving: bool,
}

impl Render for Draft {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = cx.tokens().clone();
        let lines = self.report.text.lines().map(|line| {
            let color = if line.starts_with('[') {
                tokens.accent_text
            } else if line.starts_with([';', '#']) {
                tokens.fg3
            } else {
                tokens.fg2
            };
            div().min_h(px(18.)).text_color(color).child(line.to_owned())
        });
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(div().text_color(tokens.fg2).line_height(px(20.)).child(t!("desktop.spf.manifest.draftHint")))
            .when(!self.notes.is_empty(), |page| page.child(SettingGroup::new("").children(rows(&self.notes))))
            .child(
                div()
                    .p(px(12.))
                    .rounded(radius::CARD)
                    .bg(tokens.field)
                    .font_family(theme::FONT_MONO)
                    .text_size(text::SMALL)
                    .line_height(px(18.))
                    .children(lines.collect::<Vec<_>>()),
            )
    }
}

/// Makes a manifest from the packages of a Mod and shows it. It is written when the user agrees.
pub fn draft(title: SharedString, character: SharedString, folder: PathBuf, window: &mut Window, cx: &mut App) {
    const MESSAGE: &str = "spf-draft";
    Toast::new(t!("desktop.spf.manifest.drafting")).key(MESSAGE).progress(None).show_in(window, cx);
    window
        .spawn(cx, async move |cx| {
            let place = folder.clone();
            let result = task::attempt(move || spf_mods::draft(&place)).await;
            let _ = cx.update(|window, cx| match result {
                Ok(report) => {
                    Toast::dismiss(MESSAGE, cx);
                    show(title, character, folder, report, window, cx);
                }
                Err(error) => Toast::error(&error).key(MESSAGE).show_in(window, cx),
            });
        })
        .detach();
}

fn show(
    title: SharedString,
    character: SharedString,
    folder: PathBuf,
    report: Report,
    window: &mut Window,
    cx: &mut App,
) {
    let notes = of_reports(vec![Report { text: String::new(), ..report.clone() }], &folder);
    let draft = cx.new(|_| Draft { report, notes, saving: false });
    let body = draft.clone();
    let own: std::rc::Rc<std::cell::RefCell<Option<LayerHandle>>> = Default::default();
    let closing = own.clone();
    let handle = Sheet::new(t!("desktop.spf.manifest.draftTitle"))
        .subtitle(title)
        .width(px(560.))
        .body(body)
        .buttons(move |_, cx| {
            let (draft, character, folder, closing) = (draft.clone(), character.clone(), folder.clone(), closing.clone());
            let save = DialogButton::new(t!("desktop.spf.manifest.write")).primary().keep_open().busy(draft.read(cx).saving);
            let save = save.on_click(move |window, cx| {
                let text = draft.update(cx, |draft, cx| {
                    cx.notify();
                    (!std::mem::replace(&mut draft.saving, true)).then(|| draft.report.text.clone())
                });
                let Some(text) = text else { return };
                let (draft, character, folder, closing) = (draft.clone(), character.clone(), folder.clone(), closing.clone());
                window
                    .spawn(cx, async move |cx| {
                        let result = task::attempt(move || spf_mods::write(&character, &folder, &text)).await;
                        let _ = cx.update(|window, cx| {
                            draft.update(cx, |draft, cx| {
                                draft.saving = false;
                                cx.notify();
                            });
                            match result {
                                Ok(_) => {
                                    if let Some(handle) = closing.borrow().clone() {
                                        handle.close(window, cx);
                                    }
                                    Toast::new(t!("desktop.spf.manifest.written")).success().show_in(window, cx);
                                }
                                Err(error) => Toast::error(&error).show_in(window, cx),
                            }
                        });
                    })
                    .detach();
            });
            vec![DialogButton::cancel(), save]
        })
        .open(window, cx);
    *own.borrow_mut() = Some(handle);
}
