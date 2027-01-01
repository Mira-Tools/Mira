//! Every key SPF answers: its own, those of the camera and of movements, and those of the Mods, with who has a key that
//! several want. The only page that changes one; the others lead here.

use std::{collections::HashSet, sync::Arc};

use qaqr_core::{
    api::{
        endfield::{CameraAction, CameraField, CameraPad, PadField},
        games::Chord as CoreChord,
        install::ComponentSource,
        spf::{self, KeyChange, Saved, SpfField, SpfFile, SpfKey, SpfKeyRow, SpfKeySource, SpfKeyTarget, SpfKeys},
    },
    error::Result,
    i18n, task,
};
use qaqr_ui::prelude::*;

use super::state::{Spf, text};
use crate::{
    camera::CameraHost,
    endfield::efmr::keys::gamepad::{Gamepad, chord_picker, pad_menu},
    registry::{Head, SettingsPart, groups},
    status::{Status, handler},
};
/// Mods whose keys are shown at once. More are closed until one is opened.
const OPEN_MODS: usize = 4;
const SAVED: &str = "spf-saved";

/// Leads to the page of the keys, at one of its parts.
pub fn keys_button(part: &'static str) -> Button {
    Button::new("open-keys", text("keys.open"))
        .small()
        .icon(Lucide::Keyboard)
        .on_click(move |_, _, cx| session::open(Route::GameSettings(Some(format!("spf-hotkeys:{part}").into())), cx))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Filter {
    #[default]
    All,
    Of(SpfKeySource),
    Conflict,
}

impl Filter {
    const ALL: [Self; 7] = [
        Self::All,
        Self::Of(SpfKeySource::Framework),
        Self::Of(SpfKeySource::Camera),
        Self::Of(SpfKeySource::Motion),
        Self::Of(SpfKeySource::Looks),
        Self::Of(SpfKeySource::Mod),
        Self::Conflict,
    ];

    /// The name of its text, and the part of the page a link asks for.
    const fn name(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Of(SpfKeySource::Framework) => "framework",
            Self::Of(SpfKeySource::Camera) => "camera",
            Self::Of(SpfKeySource::Motion) => "motion",
            Self::Of(SpfKeySource::Looks) => "looks",
            Self::Of(SpfKeySource::Mod) => "mod",
            Self::Conflict => "conflict",
        }
    }

    fn keeps(self, row: &SpfKeyRow) -> bool {
        match self {
            Self::All => true,
            Self::Of(source) => row.source == source,
            Self::Conflict => row.is_in_conflict(),
        }
    }
}

/// The rows a filter and a search leave, as positions in the list.
#[derive(Clone, Debug, Default)]
struct Visible {
    own: [Vec<usize>; 4],
    mods: Vec<Vec<usize>>,
}

const OWN: [(SpfKeySource, &str); 4] = [
    (SpfKeySource::Framework, "framework"),
    (SpfKeySource::Camera, "camera"),
    (SpfKeySource::Motion, "motion"),
    (SpfKeySource::Looks, "looks"),
];

fn visible(keys: &SpfKeys, filter: Filter, query: &str) -> Visible {
    let query = query.trim().to_lowercase();
    let mut visible = Visible::default();
    for (index, row) in keys.rows.iter().enumerate().filter(|(_, row)| filter.keeps(row)) {
        let owner = row.owner.as_ref().map(|owner| owner.title.as_str()).unwrap_or_default();
        let key = row.key.as_ref().map(SpfKey::label).unwrap_or_default();
        let words = [row.label.as_str(), owner, key.as_str()];
        if !query.is_empty() && !words.iter().any(|word| word.to_lowercase().contains(&query)) {
            continue;
        }
        if let Some(place) = OWN.iter().position(|(source, _)| *source == row.source) {
            visible.own[place].push(index);
            continue;
        }
        let mod_of = |index: &usize| keys.rows[*index].owner.as_ref().map(|owner| &owner.mod_id);
        match visible.mods.iter_mut().find(|rows| rows.first().and_then(|first| mod_of(first)) == mod_of(&index)) {
            Some(rows) => rows.push(index),
            None => visible.mods.push(vec![index]),
        }
    }
    visible
}

fn recorded(chord: &Chord, plain: bool) -> std::result::Result<SpfKey, SharedString> {
    let core = CoreChord { ctrl: chord.ctrl, alt: chord.alt, shift: chord.shift, key: chord.code.to_owned() };
    let refused = || text(if plain { "keys.recordPlain" } else { "keys.recordHint" }).into();
    let key = SpfKey::from_chord(&core).filter(|_| !chord.win).ok_or_else(refused)?;
    let fits = if plain { !key.has_modifier() } else { !key.is_modifier() };
    if fits { Ok(key) } else { Err(refused()) }
}

pub struct KeysPage {
    spf: Entity<Spf>,
    keys: Entity<Status<Arc<SpfKeys>>>,
    filter: Filter,
    query: SharedString,
    /// What the filter and the search leave, for the list it was made from.
    visible: Option<(Arc<SpfKeys>, Arc<Visible>)>,
    /// Mods the user opened or closed.
    turned: HashSet<String>,
    /// The row that is being saved.
    saving: Option<String>,
}

impl KeysPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let keys = Status::new(&[ComponentSource::Spf], || Ok(Arc::new(spf::keys())), window, cx);
        cx.observe(&keys, |page: &mut Self, _, cx| {
            page.visible = None;
            cx.notify();
        })
        .detach();
        let spf = Spf::of(window, cx);
        // A Mod that was changed on another page or in the game shows with the next look at the list.
        Self { spf, keys, filter: Filter::All, query: "".into(), visible: None, turned: HashSet::new(), saving: None }
    }

    fn choose(&mut self, filter: Filter, cx: &mut Context<Self>) {
        self.filter = filter;
        self.visible = None;
        self.turned.clear();
        cx.notify();
    }

    fn visible(&mut self, keys: &Arc<SpfKeys>) -> Arc<Visible> {
        match &self.visible {
            Some((known, visible)) if Arc::ptr_eq(known, keys) => visible.clone(),
            _ => {
                let visible = Arc::new(visible(keys, self.filter, &self.query));
                self.visible = Some((keys.clone(), visible.clone()));
                visible
            }
        }
    }

    fn save(
        &mut self,
        id: String,
        work: impl FnOnce() -> Result<Saved<SpfKeys>> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.saving.is_some() {
            return;
        }
        self.saving = Some(id);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let answer = task::attempt(work).await;
            let _ = this.update(cx, |page, cx| {
                page.saving = None;
                match answer {
                    Ok(saved) => {
                        Spf::told(&saved.applied).key(SAVED).show(cx);
                        page.keys.update(cx, |keys, cx| keys.publish(Arc::new(saved.settings), cx));
                    }
                    Err(error) => Toast::error(&error).key(SAVED).show(cx),
                }
                page.spf.update(cx, |spf, cx| spf.refresh(cx));
                cx.notify();
            });
        })
        .detach();
    }

    fn change(&mut self, row: &SpfKeyRow, change: KeyChange, cx: &mut Context<Self>) {
        let target = row.target.clone();
        self.save(row.id.clone(), move || spf::set_key(&target, &change), cx);
    }

    fn editor(&self, keys: &SpfKeys, row: &SpfKeyRow, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        // Flying takes its keys alone.
        let plain = matches!(row.target, SpfKeyTarget::Camera(action) if spf::is_for_flight(action));
        let locked = match &row.target {
            SpfKeyTarget::Setting(field) => protects(keys, field.file()),
            SpfKeyTarget::Camera(_) => protects(keys, SpfFile::View),
            SpfKeyTarget::Mod { .. } => false,
        };
        let shown = row.key.as_ref().map(SpfKey::label).unwrap_or_default();
        let (set, clear, restore) = (row.clone(), row.clone(), row.clone());
        let id = SharedString::from(format!("key-{}", row.id));
        let mut capture = KeyCapture::new(id, shown)
            .placeholder(text("keys.unset"))
            .disabled(locked)
            .busy(self.saving.as_deref() == Some(row.id.as_str()))
            .accept(move |chord: &Chord| recorded(chord, plain).map(drop))
            .on_change(cx.listener(move |page, chord: &Chord, _, cx| {
                if let Ok(key) = recorded(chord, plain) {
                    page.change(&set, KeyChange::Set(key), cx);
                }
            }));
        // Without its own key the panel could not be opened any more.
        if row.key.is_some() && row.target != SpfKeyTarget::Setting(SpfField::PanelKey) {
            capture = capture.on_clear(handler(cx, move |page, _, cx| page.change(&clear, KeyChange::Clear, cx)));
        }
        if row.is_changed() {
            capture = capture.on_restore(handler(cx, move |page, _, cx| page.change(&restore, KeyChange::Default, cx)));
        }
        capture
    }

    /// A row as another one calls it, without the Mod when that is the same.
    fn name(keys: &SpfKeys, id: &str, from: &SpfKeyRow) -> String {
        match keys.row(id) {
            Some(SpfKeyRow { label, owner: Some(owner), .. }) if from.owner.as_ref() != Some(owner) => {
                format!("{} · {label}", owner.title)
            }
            Some(row) => row.label.clone(),
            None => id.to_owned(),
        }
    }

    fn row(&self, keys: &SpfKeys, index: usize, cx: &mut Context<Self>) -> SettingRow {
        let row = &keys.rows[index];
        let hint = match &row.target {
            SpfKeyTarget::Setting(field) => format!("desktop.spf.keys.hints.{}", field.name()),
            SpfKeyTarget::Camera(CameraAction::Freeze) => "desktop.spf.keys.hints.freeze".into(),
            SpfKeyTarget::Camera(action @ (CameraAction::Toggle | CameraAction::Hold)) => {
                format!("settings.efmrKeys.hints.{}", action.name())
            }
            _ => String::new(),
        };
        let mut words: Vec<String> = Vec::new();
        words.extend(i18n::exists(&hint).then(|| t!(hint)));
        words.extend(row.inactive.map(|inactive| text(&format!("keys.inactive.{}", inactive.name()))));
        words.extend(row.reverse.then(|| text("keys.back")));
        if row.is_changed()
            && let Some(default) = &row.default
        {
            words.push(t!("desktop.spf.keys.author", key = default.label()));
        }
        let mut element = SettingRow::new(SharedString::from(row.id.clone()), row.label.clone());
        if !words.is_empty() {
            element = element.description(words.join(" · "));
        }
        if let Some(winner) = &row.taken_by {
            element = element.note(Tone::Warning, t!("desktop.spf.keys.takenBy", name = Self::name(keys, winner, row)));
        } else if !row.together.is_empty() {
            let names: Vec<_> = row.together.iter().map(|id| Self::name(keys, id, row)).collect();
            let names = names.join(&t!("common.listSeparator"));
            element = element.note(Tone::Warning, t!("desktop.spf.keys.together", names = names));
        }
        element.control(self.editor(keys, row, cx))
    }

    fn own(&self, keys: &SpfKeys, visible: &Visible, cx: &mut Context<Self>) -> Vec<SettingGroup> {
        let mut parts = Vec::new();
        for ((_, name), rows) in OWN.into_iter().zip(&visible.own) {
            if rows.is_empty() {
                continue;
            }
            let hint = format!("desktop.spf.keys.{name}Hint");
            let mut group = SettingGroup::new(text(&format!("keys.{name}")));
            if i18n::exists(&hint) {
                group = group.description(t!(hint));
            }
            parts.push(group.children(rows.iter().map(|index| self.row(keys, *index, cx)).collect::<Vec<_>>()));
            if name == "camera" && self.query.is_empty() && self.filter != Filter::Conflict {
                parts.extend(self.gamepad(cx));
            }
        }
        parts
    }

    /// The camera's buttons, which its settings hold beside the keys.
    fn gamepad(&self, cx: &mut Context<Self>) -> Option<SettingGroup> {
        let camera = self.spf.read(cx).held(cx)?.camera.clone();
        let pad = CameraPad::new(|field| camera.word(CameraField::Pad(field)).map(str::to_owned))?;
        let on = camera.is_on(CameraField::PadToggle);
        let rebind = {
            let spf = self.spf.downgrade();
            move |changes: Vec<(PadField, String)>, cx: &mut App| {
                let changes = changes.into_iter().map(|(field, value)| (CameraField::Pad(field), value.as_str().into()));
                let changes = changes.collect();
                let _ = spf.update(cx, |spf, cx| spf.set_camera(changes, cx));
            }
        };
        let mut group = SettingGroup::new(t!("settings.efmrKeys.sources.cameraPad"))
            .description(t!("settings.efmrKeys.pad.hint"));
        if !pad.is_default() {
            let rebind = rebind.clone();
            group = group.action(
                Button::new("reset-pad", t!("settings.efmrKeys.pad.reset")).small().ghost().icon(Lucide::Undo2).on_click(
                    move |_, _, cx| {
                        let all = PadField::ALL.into_iter().map(|field| (field, field.default_value().to_owned()));
                        rebind(all.collect(), cx);
                    },
                ),
            );
        }
        let picture = {
            let pad = pad.clone();
            let rebind = rebind.clone();
            Gamepad::new(pad.clone()).chord(on).on_pick(move |input, position, window, cx| {
                let (pad, rebind) = (pad.clone(), rebind.clone());
                open_menu_at(position, move |_, _| pad_menu(&pad, input, rebind.clone()), window, cx);
            })
        };
        let spf = self.spf.downgrade();
        let switch = SettingRow::new("pad-switch", t!("settings.efmrKeys.camera.pad_pad_toggle"))
            .description(t!("desktop.gamepad.switchHint"))
            .control(chord_picker(&pad, false, rebind))
            .control(Switch::new("pad-switch", on).on_change(move |on: &bool, _, cx| {
                let change = vec![(CameraField::PadToggle, (*on).into())];
                let _ = spf.update(cx, |spf, cx| spf.set_camera(change, cx));
            }));
        Some(group.child(div().py(px(14.)).child(picture)).child(switch))
    }

    fn mods(&self, keys: &SpfKeys, visible: &Visible, cx: &mut Context<Self>) -> SettingGroup {
        let mut group = SettingGroup::new(text("keys.mod")).description(text("keys.modHint"));
        if self.query.is_empty() && self.filter != Filter::Conflict {
            let spf = self.spf.downgrade();
            let on = self.spf.read(cx).held(cx).is_some_and(|held| held.settings.is_on(SpfField::MenuOnly));
            let list = self.keys.downgrade();
            let menu_only = SettingRow::new("menu-only", text("keys.menu_only"))
                .description(text("keys.menu_onlyHint"))
                .control(Switch::new("menu-only", on).disabled(protects(keys, SpfFile::Main)).on_change(
                    move |on: &bool, _, cx| {
                        let (on, list) = (*on, list.clone());
                        let work = move || spf::set(&[(SpfField::MenuOnly, Some(on.into()))]);
                        let _ = spf.update(cx, |spf, cx| spf.run(work, |saved| Some(Spf::told(&saved.applied)), cx));
                        // The rows say which of them answer.
                        cx.spawn(async move |cx| {
                            cx.background_executor().timer(std::time::Duration::from_millis(400)).await;
                            let _ = list.update(cx, |list, cx| list.refresh(cx));
                        })
                        .detach();
                    },
                ));
            group = group.child(menu_only);
        }
        if visible.mods.is_empty() {
            let words = if self.query.is_empty() { text("keys.none") } else { t!("common.status.noResults") };
            return group.child(EmptyState::new(Lucide::Keyboard, words));
        }
        // A search shows what it found; a long list starts closed.
        let open = !self.query.is_empty() || visible.mods.len() <= OPEN_MODS || self.filter == Filter::Conflict;
        let entries = visible.mods.iter().filter_map(|rows| {
            let owner = keys.rows[*rows.first()?].owner.clone()?;
            let open = open != self.turned.contains(&owner.mod_id);
            let (id, mod_id) = (owner.mod_id.clone(), owner.mod_id.clone());
            let answers = Switch::new(SharedString::from(format!("answers-{}", owner.mod_id)), owner.answers)
                .small()
                .disabled(self.saving.is_some())
                .on_change(cx.listener(move |page, on: &bool, _, cx| {
                    let (mod_id, on) = (mod_id.clone(), *on);
                    page.save(mod_id.clone(), move || spf::set_mod_keys(&mod_id, on), cx);
                }));
            let mut entry = Disclosure::new(SharedString::from(owner.mod_id.clone()), owner.title.clone())
                .detail(rows.len().to_string())
                .trailing(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_size(text::SMALL)
                        .text_color(cx.tokens().fg3)
                        .child(text("keys.answers"))
                        .child(answers),
                )
                .open(open)
                .on_toggle(cx.listener(move |page, _: &bool, _, cx| {
                    if !page.turned.remove(&id) {
                        page.turned.insert(id.clone());
                    }
                    cx.notify();
                }));
            if open {
                entry = entry.children(rows.iter().map(|index| self.row(keys, *index, cx)).collect::<Vec<_>>());
            }
            Some(entry)
        });
        let entries: Vec<_> = entries.collect();
        group.children(entries)
    }

    fn toolbar(&self, keys: &SpfKeys, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let conflicts = keys.conflicts();
        let filters = Filter::ALL.into_iter().fold(Segmented::new("key-filter", self.filter), |filters, filter| {
            let filters = filters.option(filter, text(&format!("keys.filters.{}", filter.name())));
            if filter == Filter::Conflict && conflicts > 0 { filters.count(conflicts.to_string()) } else { filters }
        });
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(10.))
            .child(filters.on_change(cx.listener(|page, filter: &Filter, _, cx| page.choose(*filter, cx))))
            .child(div().flex_1().min_w(px(200.)).child(
                SearchField::new("key-search", self.query.clone()).placeholder(text("keys.search")).on_change(cx.listener(
                    |page, query: &SharedString, _, cx| {
                        page.query = query.clone();
                        page.visible = None;
                        cx.notify();
                    },
                )),
            ))
    }
}

/// Whether the file of a key cannot be changed.
fn protects(keys: &SpfKeys, file: SpfFile) -> bool {
    keys.protected.iter().any(|(protected, _)| *protected == file)
}

impl SettingsPart for KeysPage {
    fn head(&mut self, head: Head, _: &mut Window, cx: &mut Context<Self>) -> Head {
        let keys = self.keys.clone();
        let reading = keys.read(cx).is_reading();
        Spf::bar(&self.spf, head, "hotkeys", cx).action(
            IconButton::new("refresh", Lucide::RefreshCw, t!("common.actions.refresh"))
                .loading(reading)
                .on_click(move |_, _, cx| keys.update(cx, |keys, cx| keys.refresh(cx))),
        )
    }

    fn shown(&mut self, shown: bool, focus: Option<SharedString>, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(filter) = focus.and_then(|part| Filter::ALL.into_iter().find(|filter| filter.name() == part.as_ref())) {
            self.query = SharedString::default();
            self.choose(filter, cx);
        }
        self.spf.update(cx, |spf, cx| spf.show(shown, cx));
        // The other pages write the same files, so every visit reads the keys again.
        self.keys.update(cx, |keys, cx| keys.show(shown, cx));
    }
}

impl Render for KeysPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = cx.tokens().clone();
        let state = self.keys.read(cx);
        let (failure, list) = (state.failure(), state.value().cloned());
        let page = groups().children(failure);
        let Some(keys) = list else {
            let loading = self.keys.read(cx).is_loading();
            return page.when(loading, |page| page.child(super::super::placeholder_rows(6)));
        };
        let visible = self.visible(&keys);
        let wants_mods = matches!(self.filter, Filter::All | Filter::Of(SpfKeySource::Mod)) || !visible.mods.is_empty();
        let empty = visible.own.iter().all(Vec::is_empty) && !wants_mods;
        let source = keys.note.clone().unwrap_or_else(|| text(if keys.live { "keys.live" } else { "keys.disk" }));
        let own = self.own(&keys, &visible, cx);
        page.children(Spf::notes(&self.spf, &[SpfFile::Main, SpfFile::View, SpfFile::Motion], cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(self.toolbar(&keys, cx))
                    .child(div().text_size(text::SMALL).text_color(tokens.fg3).child(source)),
            )
            .children(own)
            .when(wants_mods, |page| page.child(self.mods(&keys, &visible, cx)))
            .when(empty, |page| {
                let words = if self.filter == Filter::Conflict && self.query.is_empty() {
                    text("keys.noConflicts")
                } else {
                    t!("common.status.noResults")
                };
                page.child(EmptyState::new(Lucide::Keyboard, words))
            })
    }
}

#[cfg(test)]
mod tests {
    use qaqr_core::api::{
        endfield::CameraAction,
        spf::{SpfKey, SpfKeyOwner, SpfKeyRow, SpfKeySource, SpfKeyTarget, SpfKeys},
    };
    use qaqr_ui::prelude::Chord;

    use super::{Filter, recorded, visible};

    fn row(source: SpfKeySource, label: &str, key: &str, owner: Option<&str>) -> SpfKeyRow {
        SpfKeyRow {
            id: format!("{label}:{key}"),
            source,
            target: SpfKeyTarget::Camera(CameraAction::Toggle),
            label: label.into(),
            key: SpfKey::parse(key),
            default: None,
            owner: owner.map(|id| SpfKeyOwner { mod_id: id.into(), title: format!("Mod {id}"), folder: "".into(), answers: true }),
            reverse: false,
            inactive: None,
            taken_by: None,
            together: Vec::new(),
        }
    }

    #[test]
    fn a_filter_and_a_search_leave_the_rows_they_name() {
        let mut rows = vec![
            row(SpfKeySource::Framework, "Reload", "F10", None),
            row(SpfKeySource::Camera, "Toggle", "F7", None),
            row(SpfKeySource::Mod, "Sleeves", "Num 1", Some("Coat")),
            row(SpfKeySource::Mod, "Hat", "F7", Some("Hat")),
            row(SpfKeySource::Mod, "Belt", "none", Some("Coat")),
        ];
        rows[1].taken_by = Some("Hat:F7".into());
        let keys = SpfKeys { rows, ..Default::default() };
        let all = visible(&keys, Filter::All, "");
        assert_eq!((all.own, all.mods), ([vec![0], vec![1], vec![], vec![]], vec![vec![2, 4], vec![3]]));
        assert_eq!(visible(&keys, Filter::Conflict, "").own[1], [1]);
        assert_eq!(visible(&keys, Filter::Of(SpfKeySource::Mod), "coat").mods, [vec![2, 4]]);
        let found = visible(&keys, Filter::All, " f7 ");
        assert_eq!((found.own[1].len(), found.mods), (1, vec![vec![3]]));
    }

    #[test]
    fn flying_takes_no_combinations_and_nothing_else_a_modifier_alone() {
        let chord = |code, ctrl| Chord { code, ctrl, ..Default::default() };
        assert_eq!(recorded(&chord("KeyR", true), false).unwrap().to_string(), "Ctrl+R");
        assert!(recorded(&chord("KeyR", true), true).is_err() && recorded(&chord("ShiftLeft", false), false).is_err());
        assert_eq!(recorded(&chord("ShiftLeft", false), true).unwrap().to_string(), "Shift");
        assert!(recorded(&Chord { win: true, ..chord("KeyR", false) }, false).is_err());
    }
}
