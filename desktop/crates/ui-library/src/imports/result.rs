//! What became of everything: failures first, then where the rest is now.

use std::rc::Rc;

use qaqr_core::api::{
    arknights::{self, ModName, SwitchedVersion, UseOutcome, UseVersions},
    arknights_transfer::arknights_read_pack_presets,
    imports::{ImportResult, PackPresets},
};
use qaqr_ui::{label::tooltip, prelude::*};

use super::sheet::{INSET, ImportSheet};
use crate::{characters::Cover, presets::review_then};

impl ImportSheet {
    pub(super) fn result(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let count = self.flow.read(cx).outcomes.len();
        VirtualList::new("outcomes", &self.list, count, cx.processor(Self::outcome))
            .item_height(px(54.))
            .padding(INSET)
            .into_any_element()
    }

    fn outcome(&mut self, index: usize, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let tokens = cx.tokens().clone();
        let Some(outcome) = self.flow.read(cx).outcomes.get(index).cloned() else { return div().into_any_element() };
        let failed = outcome.error.is_some();
        let note = outcome.error.clone().or_else(|| outcome.result.as_deref().and_then(remark));
        let shown = |result: &&Rc<ImportResult>| result.success && (!result.integrated_package || !result.versions.is_empty());
        let place = outcome.result.as_ref().filter(shown).cloned();
        let library = self.library.read(cx);
        let character = library.character(&outcome.character);
        let cover = character.and_then(|character| character.cover.clone());
        let symbol = character.and_then(|character| library.symbol(character));
        let row = div()
            .id("outcome")
            .size_full()
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(10.))
            .rounded(radius::CONTROL)
            .child(if failed {
                icon(Lucide::CircleX, px(16.), tokens.danger)
            } else {
                icon(Lucide::Check, px(16.), tokens.success)
            })
            .child(
                div().flex_1().min_w_0().child(div().truncate().child(outcome.name.clone())).children(note.clone().map(
                    |note| {
                        let color = if failed { tokens.danger } else { tokens.fg3 };
                        div().truncate().text_size(text::TINY).text_color(color).child(note)
                    },
                )),
            )
            .when_some(note, |row, note| row.tooltip(tooltip(note)));
        match place {
            Some(result) => row
                .cursor_pointer()
                .hover(|style| style.bg(tokens.hover))
                .on_click(cx.listener(move |this, _, window, cx| this.show_installed(&result, window, cx)))
                .child(
                    div()
                        .w(px(150.))
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div().size(px(24.)).flex_none().child(
                                Cover::new(&outcome.character, cover.as_ref())
                                    .symbol(symbol)
                                    .rounded(px(7.))
                                    .letter(text::TINY),
                            ),
                        )
                        .child(div().min_w_0().truncate().text_color(tokens.fg2).child(outcome.character.clone())),
                )
                .child(icon(Lucide::ChevronRight, px(14.), tokens.fg3))
                .into_any_element(),
            None => row
                .child(div().max_w(px(220.)).truncate().text_color(tokens.fg2).child(outcome.character.clone()))
                .into_any_element(),
        }
    }

    /// Opens the character with the installed Mod selected.
    pub(super) fn show_installed(&mut self, result: &ImportResult, window: &mut Window, cx: &mut Context<Self>) {
        // A version for Arknights can be somewhere else than the character it was imported for.
        let (character, first) = match (result.versions.first(), result.installed_mods.first()) {
            (Some(version), _) => (&version.character_name, &version.mod_name),
            (None, Some(installed)) => (&result.character_name, &installed.mod_name),
            (None, None) => (&result.character_name, &result.mod_name),
        };
        let target = qaqr_ui::session::LibraryTarget {
            character: Some(character.clone().into()),
            game_mod: Some(first.clone().into()),
            resource: None,
        };
        super::close(window, cx);
        session::open(Route::Library(target), cx);
    }

    /// The character everything went to, when it is one.
    pub(super) fn only_place(&self, cx: &App) -> Option<ImportResult> {
        /// Nothing for a pack or a package that became versions of several characters.
        fn home(result: &ImportResult) -> Option<&str> {
            let mut versions = result.versions.iter().map(|version| version.character_name.as_str());
            match versions.next() {
                Some(first) => versions.all(|other| other == first).then_some(first),
                None => (!result.integrated_package).then_some(result.character_name.as_str()),
            }
        }
        let outcomes = &self.flow.read(cx).outcomes;
        let mut installed = outcomes.iter().filter_map(|outcome| outcome.result.as_ref().filter(|result| result.success));
        let first = installed.next()?;
        let place = home(first)?;
        let same = installed.all(|other| home(other) == Some(place));
        same.then(|| ImportResult { character_name: place.to_owned(), ..(**first).clone() })
    }

    /// Presets that came in the packages, once what they are about is in the library.
    pub(super) fn offer_presets(&self, cx: &mut Context<Self>) -> Option<Notice> {
        let outcomes = &self.flow.read(cx).outcomes;
        let results = outcomes.iter().filter_map(|outcome| outcome.result.as_ref()).filter(|result| result.success);
        let found: Vec<PackPresets> = results.filter_map(|result| result.presets.clone()).collect();
        let count: usize = found.iter().map(|presets| presets.count).sum();
        if count == 0 || matches!(self.presets, Using::Done(_)) {
            return None;
        }
        let add = Button::new("add-presets", t!("desktop.import.presets.add"))
            .small()
            .loading(self.presets == Using::Running)
            .on_click(cx.listener(move |this, _, window, cx| this.add_presets(found.clone(), window, cx)));
        Some(Notice::new(Tone::Info, t!("desktop.import.presets.found", count = count)).action(add))
    }

    fn add_presets(&mut self, found: Vec<PackPresets>, window: &mut Window, cx: &mut Context<Self>) {
        self.presets = Using::Running;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let plan = qaqr_core::task::attempt(move || arknights_read_pack_presets(&found)).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.presets = Using::No;
                let sheet = cx.weak_entity();
                let added = move |cx: &mut App| {
                    let _ = sheet.update(cx, |sheet, cx| {
                        sheet.presets = Using::Done(None);
                        cx.notify();
                    });
                };
                match plan {
                    Ok(plan) => review_then(plan, added, window, cx),
                    Err(error) => Toast::error(&error).show_in(window, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Versions for Arknights arrive switched off. What came in together can be used together.
    pub(super) fn new_versions(&self, cx: &App) -> Vec<ModName> {
        let outcomes = &self.flow.read(cx).outcomes;
        let results = outcomes.iter().filter_map(|outcome| outcome.result.as_ref()).filter(|result| result.success);
        let mut available = Vec::new();
        for result in results {
            let blocked: std::collections::HashSet<_> = result.unavailable_versions.iter().collect();
            available.extend(result.versions.iter().filter(|name| !blocked.contains(*name)).cloned());
        }
        available
    }

    pub(super) fn use_versions(&mut self, approval: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let request = UseVersions { r#use: self.new_versions(cx), approval, ..Default::default() };
        self.using = Using::Running;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = qaqr_core::task::attempt(move || arknights::arknights_use_versions(request)).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.using = match result {
                    Err(error) => {
                        Toast::error(&error).show_in(window, cx);
                        Using::No
                    }
                    Ok(UseOutcome::Done { used_count, reload_error, .. }) => {
                        if let Some(error) = reload_error {
                            Toast::new(t!("arknights.reloadToggleFailed", error = error)).warning().show_in(window, cx);
                        }
                        Using::Done(used_count)
                    }
                    Ok(UseOutcome::Confirm { approval, conflicts }) => {
                        this.ask_to_switch(approval, conflicts, window, cx);
                        Using::No
                    }
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn ask_to_switch(
        &mut self,
        approval: String,
        conflicts: Vec<SwitchedVersion>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sheet = cx.weak_entity();
        let names = conflicts.into_iter().map(|SwitchedVersion { name, enabled }| {
            let name = format!("{} · {}", name.character_name, name.mod_name);
            if enabled { t!("arknights.parts.willDisable", name = name) } else { t!("arknights.parts.willSkip", name = name) }
        });
        Question::new(t!("arknights.parts.conflictTitle"))
            .detail(t!("arknights.parts.conflictHint"))
            .lines(names)
            .action(t!("arknights.parts.confirmSwitch"))
            .then(window, cx, move |window, cx| {
                let _ = sheet.update(cx, |sheet, cx| sheet.use_versions(Some(approval), window, cx));
            });
    }
}

/// Whether the installed versions are in use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Using {
    #[default]
    No,
    Running,
    /// The number says how many are, when some excluded each other.
    Done(Option<usize>),
}

/// What the user should know about a Mod that was installed.
fn remark(result: &ImportResult) -> Option<SharedString> {
    if !result.unavailable_versions.is_empty() {
        return Some(t!("desktop.arknights.keptUnavailable", count = result.unavailable_versions.len()).into());
    }
    if let Some(original) = &result.duplicate_of {
        return Some(t!("desktop.import.renamed", name = original).into());
    }
    if result.shared_namespace {
        return Some(t!("characters.import.sharedSettings").into());
    }
    if !result.skipped_versions.is_empty() {
        return Some(t!("arknights.visual.skipped", count = result.skipped_versions.len()).into());
    }
    (result.multiple_mods && result.mod_count > 1)
        .then(|| t!("desktop.import.severalMods", count = result.mod_count).into())
}
