//! What SPF has of a Mod of Silver Palace: what the manifest says, its keys, and what was chosen in it.

use qaqr_core::{
    api::{
        games::Chord as CoreChord,
        mods::Mod,
        spf::{KeyChange, SpfKey, SpfKeyRow},
        spf_mods::{self, SpfMod},
    },
    task,
};
use qaqr_ui::{label::tooltip, prelude::*};

use super::{ModDetails, section_head};
use crate::{mods::say, spf::Finding};

/// What a pressed combination is to SPF, which takes no modifier alone and not the Windows key.
fn recorded(chord: &Chord) -> Result<SpfKey, SharedString> {
    let core = CoreChord { ctrl: chord.ctrl, alt: chord.alt, shift: chord.shift, key: chord.code.to_owned() };
    let key = SpfKey::from_chord(&core).filter(|key| !chord.win && !key.is_modifier());
    key.ok_or_else(|| t!("desktop.spf.keys.recordHint").into())
}

/// The problems of a Mod, the worst first.
fn findings(page: &SpfMod) -> Vec<Finding> {
    page.errors.iter().cloned().map(Finding::from).collect()
}

impl ModDetails {
    /// Reads what SPF has of the selected Mod, along with its pictures and keys.
    pub(super) fn load_spf(&mut self, cx: &mut Context<Self>) {
        let (reading, mods) = (self.reading, self.mods.read(cx));
        let folder = mods.selected().filter(|item| item.pak && mods.is_silver_palace()).map(|item| item.path.clone());
        let Some(folder) = folder else {
            self.spf = None;
            return;
        };
        cx.spawn(async move |this, cx| {
            let page = task::attempt(move || Ok(spf_mods::page(&folder))).await;
            let _ = this.update(cx, |this, cx| {
                if this.reading != reading {
                    return;
                }
                this.saving_key = None;
                if let (Ok(page), Some(name)) = (page, this.name.clone()) {
                    this.mods.update(cx, |mods, _| mods.set_paused_known(&name, page.paused));
                    this.spf = Some(page);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn change_key(&mut self, row: &SpfKeyRow, change: KeyChange, cx: &mut Context<Self>) {
        if self.saving_key.is_some() {
            return;
        }
        self.saving_key = Some(row.id.clone());
        cx.notify();
        let target = row.target.clone();
        cx.spawn(async move |this, cx| {
            let result = task::attempt(move || spf_mods::set_key(&target, &change)).await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(applied) if applied.applied => say::success(t!("desktop.spf.applied"), cx),
                    Ok(_) => say::success(t!("desktop.spf.saved"), cx),
                    Err(error) => say::error(error.to_string(), cx),
                }
                this.load(false, cx);
            });
        })
        .detach();
    }

    /// The notices above everything else of a Mod.
    pub(super) fn spf_notices(&mut self, item: &Mod, cx: &mut Context<Self>) -> Vec<Notice> {
        let Some(page) = &self.spf else { return Vec::new() };
        let mut notices = Vec::new();
        let found = findings(page);
        if let Some(first) = found.first() {
            let is_error = found.iter().any(|finding| finding.severity == qaqr_core::api::spf::Severity::Error);
            let place = match first.line {
                0 => first.text.to_string(),
                line => {
                    let file = first.file.rsplit(['\\', '/']).next().unwrap_or_default().to_owned();
                    format!("{}\n{}", t!("desktop.spf.diagnostics.place", file = file, line = line), first.text)
                }
            };
            let all = Button::new("all-errors", t!("desktop.spf.mods.more"))
                .small()
                .ghost()
                .on_click(|_, window, cx| crate::spf::show_errors(window, cx));
            notices.push(
                Notice::new(if is_error { Tone::Danger } else { Tone::Warning }, place)
                    .title(t!("desktop.spf.mods.errorsTitle", count = found.len()))
                    .action(all),
            );
        }
        if page.paused {
            let name = SharedString::from(item.name.clone());
            let resume = Button::new("resume", t!("desktop.spf.mods.resume")).small().on_click(cx.listener(move |this, _, _, cx| {
                this.mods.update(cx, |mods, cx| mods.pause_in_game(&name, false, cx));
            }));
            notices.push(Notice::new(Tone::Info, t!("desktop.spf.mods.pausedNote")).action(resume));
        }
        notices
    }

    /// What the author says about the Mod.
    fn manifest(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let tokens = cx.tokens().clone();
        let page = self.spf.as_ref()?;
        let line = |label: String, value: String| {
            div()
                .flex()
                .items_start()
                .line_height(px(20.))
                .child(div().flex_none().w(px(72.)).text_color(tokens.fg3).child(label))
                .child(div().flex_1().min_w_0().text_color(tokens.fg2).child(value))
        };
        let separator = t!("common.listSeparator");
        // Several manifests of one Mod mostly say the same.
        let all = |of: fn(&qaqr_core::api::spf::Declared) -> &str| {
            let mut words: Vec<&str> = page.manifests.iter().map(of).filter(|word| !word.is_empty()).collect();
            words.dedup();
            Some(words.join(&separator)).filter(|words| !words.is_empty())
        };
        let mut needs: Vec<String> = page.manifests.iter().flat_map(|declared| declared.requires.clone()).collect();
        let versions = page.manifests.iter().map(|declared| &declared.min_spf_version).filter(|version| !version.is_empty());
        needs.extend(versions.map(|version| t!("desktop.spf.mods.minSpf", version = version)));
        needs.dedup();
        let lines: Vec<_> = [
            (t!("desktop.spf.mods.author"), all(|declared| &declared.author)),
            (t!("desktop.spf.mods.version"), all(|declared| &declared.version)),
            (t!("desktop.spf.mods.requires"), Some(needs.join(&separator)).filter(|needs| !needs.is_empty())),
        ]
        .into_iter()
        .filter_map(|(label, value)| Some(line(label, value?)))
        .collect();
        let about = all(|declared| &declared.description);
        (!lines.is_empty() || about.is_some()).then(|| {
            let about = about.map(|about| div().pt(px(2.)).line_height(px(20.)).text_color(tokens.fg2).child(about));
            div().flex().flex_col().gap(px(4.)).children(lines).children(about)
        })
    }

    fn spf_key(&self, row: &SpfKeyRow, locked: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let tokens = cx.tokens().clone();
        let id = SharedString::from(format!("spf-{}", row.id));
        let shown = row.key.as_ref().map(SpfKey::label).unwrap_or_default();
        let (set, clear, restore) = (row.clone(), row.clone(), row.clone());
        // Room for the keys and for what can be done with them.
        let more = row.key.as_ref().map_or(0, |key| key.to_string().matches('+').count()) + usize::from(row.is_changed());
        let mut capture = KeyCapture::new(id.clone(), shown)
            .placeholder(t!("desktop.spf.keys.unset"))
            .width(px(112. + 38. * more.min(3) as f32))
            .disabled(locked)
            .busy(self.saving_key.as_deref() == Some(row.id.as_str()))
            .accept(|chord: &Chord| recorded(chord).map(drop))
            .on_change(cx.listener(move |this, chord: &Chord, _, cx| {
                if let Ok(key) = recorded(chord) {
                    this.change_key(&set, KeyChange::Set(key), cx);
                }
            }));
        let this = cx.weak_entity();
        if row.key.is_some() {
            let this = this.clone();
            capture = capture.on_clear(move |_, cx| {
                let _ = this.update(cx, |this, cx| this.change_key(&clear, KeyChange::Clear, cx));
            });
        }
        if row.is_changed() {
            capture = capture.on_restore(move |_, cx| {
                let _ = this.update(cx, |this, cx| this.change_key(&restore, KeyChange::Default, cx));
            });
        }
        // Who else has the key, and what it was.
        let mut remarks = Vec::new();
        remarks.extend(row.reverse.then(|| t!("desktop.spf.keys.back")));
        if let Some(default) = row.default.as_ref().filter(|_| row.is_changed()) {
            remarks.push(t!("desktop.spf.keys.author", key = default.label()));
        }
        remarks.extend(row.inactive.map(|inactive| t!(format!("desktop.spf.keys.inactive.{}", inactive.name()))));
        let name = |id: &String| {
            let own = self.spf.iter().flat_map(|page| &page.keys).find(|other| other.id == *id).map(|other| other.label.clone());
            own.unwrap_or_else(|| framework_name(id))
        };
        let conflict = match &row.taken_by {
            Some(winner) => Some(t!("desktop.spf.keys.takenBy", name = name(winner))),
            None if row.together.is_empty() => None,
            None => {
                let names: Vec<_> = row.together.iter().map(name).collect();
                Some(t!("desktop.spf.keys.together", names = names.join(&t!("common.listSeparator"))))
            }
        };
        let quiet = |words: String, color: Hsla| div().text_size(text::SMALL).line_height(px(18.)).text_color(color).child(words);
        div()
            .py(px(4.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .id(SharedString::from(format!("{id}-label")))
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(tokens.fg2)
                            .tooltip(tooltip(row.label.clone()))
                            .child(row.label.clone()),
                    )
                    .child(div().flex_none().child(capture)),
            )
            .when(!remarks.is_empty(), |words| words.child(quiet(remarks.join(" · "), tokens.fg3)))
            .children(conflict.map(|words| quiet(words, tokens.warning)))
    }

    fn spf_keys(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let tokens = cx.tokens().clone();
        let page = self.spf.as_ref().filter(|page| !page.keys.is_empty())?;
        let locked = page.waits;
        let rows: Vec<_> = page.keys.iter().map(|row| self.spf_key(row, locked, cx).into_any_element()).collect();
        let note = locked.then(|| {
            let words = t!("desktop.spf.mods.keysWait");
            div().text_size(text::SMALL).line_height(px(18.)).text_color(tokens.fg3).child(words)
        });
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(section_head(t!("desktop.spf.mods.keys"), &tokens))
                .children(note)
                .children(rows),
        )
    }

    /// What the player chose, where that is not the author's own.
    fn chosen(&self, item: &Mod, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let tokens = cx.tokens().clone();
        let page = self.spf.as_ref().filter(|page| !page.chosen.is_empty())?;
        let name = SharedString::from(item.name.clone());
        let reset = Button::new("reset-choices", t!("desktop.spf.mods.resetChoices"))
            .small()
            .ghost()
            .disabled(page.waits)
            .on_click(cx.listener(move |this, _, _, cx| this.mods.update(cx, |mods, cx| mods.reset_choices(&name, cx))));
        let line = |item: &spf_mods::ChosenItem| {
            div()
                .flex()
                .gap(px(8.))
                .line_height(px(22.))
                .child(div().flex_1().min_w_0().truncate().text_color(tokens.fg2).child(item.label.clone()))
                .child(div().max_w(relative(0.5)).truncate().child(item.value.clone()))
        };
        Some(
            div()
                .flex()
                .flex_col()
                .child(section_head(t!("desktop.spf.mods.chosen"), &tokens).child(reset))
                .children(page.chosen.iter().map(line).collect::<Vec<_>>()),
        )
    }

    /// The parts below the title of a Mod of Silver Palace.
    pub(super) fn spf_parts(&mut self, item: &Mod, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut parts = Vec::new();
        parts.extend(self.manifest(cx).map(IntoElement::into_any_element));
        parts.extend(self.spf_keys(cx).map(IntoElement::into_any_element));
        parts.extend(self.chosen(item, cx).map(IntoElement::into_any_element));
        parts
    }
}

/// A key of SPF's own by the id of its row, `setting:toggle_global_pause` or `camera:toggle`.
fn framework_name(id: &str) -> String {
    use qaqr_core::api::spf::{CameraAction, FRAMEWORK, SpfField, camera_label, setting_label};
    if let Some(key) = id.strip_prefix("setting:")
        && let Some(field) = FRAMEWORK.into_iter().chain(SpfField::ALL.iter().copied()).find(|field| field.key() == key)
    {
        return setting_label(field);
    }
    let action = id.strip_prefix("camera:").and_then(|name| CameraAction::ALL.into_iter().find(|action| action.name() == name));
    action.map_or_else(|| id.to_owned(), camera_label)
}
