//! The sets of an operator: what its parts show, saved under a name and put on again as a whole.
//! A set is a preset that changes these parts alone.

use std::{collections::HashSet, rc::Rc, sync::Arc};

use qaqr_core::{
    api::{
        arknights_preview::LibraryMod,
        presets::{self as api, Preset, PresetDraft, PresetMod, PresetUpdate},
    },
    games::arknights::{
        identity::PartSet,
        layout::ModName,
        view::parts::Parts,
    },
    task,
    view::presets as view,
};
use qaqr_ui::prelude::*;
use qaqr_ui_library::presets::{self, PresetsEvent};

use crate::library::{ArknightsLibrary, Directory};

/// Which presets of chosen parts are what is in use now. Worked out when the library or the
/// presets change; the pages that show it observe it.
#[derive(Default)]
pub struct WornSets {
    /// By the preset's id.
    found: HashSet<String>,
    directory: Rc<Directory>,
    working: Option<Task<()>>,
}

struct Current(Entity<WornSets>);

impl Global for Current {}

impl WornSets {
    pub fn global(cx: &mut App) -> Entity<Self> {
        if let Some(current) = cx.try_global::<Current>() {
            return current.0.clone();
        }
        let sets = cx.new(|cx: &mut Context<Self>| {
            let (library, presets) = (ArknightsLibrary::global(cx), presets::shared(cx));
            cx.observe(&library, |this, library, cx| {
                if !Rc::ptr_eq(&this.directory, library.read(cx).directory()) {
                    this.find(cx);
                }
            })
            .detach();
            cx.subscribe(&presets, |this, _, event: &PresetsEvent, cx| {
                if *event == PresetsEvent::Changed {
                    this.find(cx);
                }
            })
            .detach();
            let mut this = Self::default();
            this.find(cx);
            this
        });
        cx.set_global(Current(sets.clone()));
        sets
    }

    pub fn has(&self, id: &str) -> bool {
        self.found.contains(id)
    }

    fn find(&mut self, cx: &mut Context<Self>) {
        self.directory = ArknightsLibrary::global(cx).read(cx).directory().clone();
        let presets = presets::shared(cx).read(cx).all().iter().filter(|preset| preset.only).cloned();
        let (presets, mods) = (presets.collect::<Vec<_>>(), self.directory.mods.clone());
        if presets.is_empty() && self.found.is_empty() {
            return;
        }
        self.working = Some(cx.spawn(async move |this, cx| {
            let found = task::run(move || worn(&presets, &mods)).await;
            let _ = this.update(cx, |this, cx| {
                if this.found != found {
                    this.found = found;
                    cx.notify();
                }
            });
        }));
    }
}

fn worn(presets: &[Preset], mods: &[Arc<LibraryMod>]) -> HashSet<String> {
    let enabled = mods.iter().filter(|entry| entry.enabled);
    let names: HashSet<(&str, &str)> =
        enabled.clone().map(|entry| (entry.character_name.as_str(), entry.mod_name.as_str())).collect();
    let used: PartSet = enabled.flat_map(|entry| &entry.bundles).map(|part| &part.key).collect();
    let is_on = |name: &ModName| names.contains(&(name.character_name.as_str(), name.mod_name.as_str()));
    let own = presets.iter().filter(|preset| view::is_worn(preset, is_on, &used));
    own.map(|preset| preset.id.clone()).collect()
}

/// What the parts of an operator show now: the versions in use, and the parts that have versions
/// and show the game's own.
fn recorded(parts: &Parts) -> (Vec<PresetMod>, Vec<String>) {
    let (mut mods, mut originals) = (Vec::new(), Vec::new());
    for part in parts.iter().filter(|part| !part.blocked && !part.versions.is_empty()) {
        let used = part.versions.iter().filter(|version| version.enabled);
        let used: Vec<_> = used.map(|version| version.owner()).collect();
        if used.is_empty() {
            originals.push(part.key.clone());
        }
        mods.extend(used.into_iter().map(|name| PresetMod::new(&name.character_name, &name.mod_name).of_part(&part.key)));
    }
    let mut seen = HashSet::new();
    mods.retain(|entry: &PresetMod| seen.insert((entry.character_name.clone(), entry.mod_name.clone())));
    (mods, originals)
}

/// The button with the sets of an operator, for the header of its parts.
pub(super) fn button(operator: SharedString, parts: Rc<Parts>, cx: &mut App) -> IconButton {
    let sets = presets::shared(cx);
    let worn = WornSets::global(cx);
    let is_worn = sets.read(cx).all().iter().any(|preset| is_of(preset, &operator) && worn.read(cx).has(&preset.id));
    let busy = sets.read(cx).applying().is_some();
    IconButton::new("sets", Lucide::Shirt, t!("desktop.ark.sets.title"))
        .active(is_worn)
        .loading(busy)
        .menu(move |_, cx| menu(&operator, &parts, cx))
        .align_end()
}

fn is_of(preset: &Preset, operator: &str) -> bool {
    preset.operator.as_deref() == Some(operator)
}

fn menu(operator: &SharedString, parts: &Rc<Parts>, cx: &mut App) -> Menu {
    let shared = presets::shared(cx);
    let worn = WornSets::global(cx);
    let sets: Vec<Preset> = shared.read(cx).all().iter().filter(|preset| is_of(preset, operator)).cloned().collect();
    let can_save = parts.iter().any(|part| !part.blocked && !part.versions.is_empty());
    let save = {
        let (operator, parts) = (operator.clone(), parts.clone());
        MenuItem::new(t!("desktop.ark.sets.save"))
            .icon(Lucide::Plus)
            .disabled(!can_save)
            .on_click(move |_, window, cx| save(operator.clone(), &parts, window, cx))
    };
    let menu = Menu::new().width(px(250.));
    if sets.is_empty() {
        return menu.title(t!("desktop.ark.sets.empty")).item(save);
    }
    let choices = sets.iter().map(|preset| {
        let (id, missing) = (preset.id.clone(), !preset.wanted.is_empty());
        let item = MenuItem::choice(view::name(preset), worn.read(cx).has(&preset.id))
            .on_click(move |_, window, cx| presets::apply(&id, window, cx));
        if missing { item.trailing(t!("desktop.ark.sets.missingCount", count = preset.wanted.len())) } else { item }
    });
    let manage: Vec<_> = sets.iter().map(|preset| (preset.id.clone(), view::name(preset))).collect();
    let parts = parts.clone();
    let change = MenuItem::new(t!("desktop.ark.sets.manage")).icon(Lucide::Settings2).submenu(move |_, _| {
        let entries = manage.iter().map(|(id, name)| {
            let (id, parts) = (id.clone(), parts.clone());
            MenuItem::new(name.clone()).submenu(move |_, cx| one(&id, &parts, cx))
        });
        Menu::new().items(entries)
    });
    menu.items(choices).separator().item(save).item(change)
}

/// What can be done with one set. Updating takes what this page shows.
fn one(id: &str, parts: &Rc<Parts>, cx: &mut App) -> Menu {
    let (wanted, parts) = (id.to_owned(), parts.clone());
    let update = MenuItem::new(t!("desktop.ark.sets.update")).icon(Lucide::RefreshCw).on_click(move |_, window, cx| {
        let (mods, originals) = recorded(&parts);
        let change = PresetUpdate { mods: Some(mods), originals: Some(originals), ..Default::default() };
        let id = wanted.clone();
        window
            .spawn(cx, async move |cx| {
                let result = task::attempt(move || api::preset_update(&id, change)).await;
                let _ = cx.update(|window, cx| match result {
                    Ok(preset) => {
                        Toast::new(t!("desktop.ark.sets.saved", name = preset.name)).success().show_in(window, cx);
                    }
                    Err(error) => Toast::error(&error).show_in(window, cx),
                });
            })
            .detach();
    });
    presets::manage(Menu::new().item(update), id, cx)
}

/// Asks for a name and records what the parts show now.
fn save(operator: SharedString, parts: &Parts, window: &mut Window, cx: &mut App) {
    let (mods, originals) = recorded(parts);
    let state = cx.new(|cx| InputState::new(window, cx).placeholder(t!("desktop.ark.sets.nameHint")));
    let focus = state.read(cx).focus_handle(cx);
    let shown = state.clone();
    let detail = t!("desktop.ark.sets.saveDetail", versions = mods.len(), originals = originals.len());
    Dialog::new(t!("desktop.ark.sets.saveTitle", name = operator))
        .subtitle(detail)
        .small()
        .focus(&focus)
        .body_with(move |_, _| TextField::of(&shown).max_length(60))
        .buttons(move |_, cx| {
            let name = state.read(cx).value().trim().to_owned();
            let draft = PresetDraft {
                name: name.clone(),
                mods: Some(mods.clone()),
                only: true,
                originals: originals.clone(),
                operator: Some(operator.to_string()),
                ..Default::default()
            };
            vec![
                DialogButton::cancel(),
                DialogButton::new(t!("common.actions.save")).primary().disabled(name.is_empty()).on_click(
                    move |window, cx| {
                        let draft = draft.clone();
                        window
                            .spawn(cx, async move |cx| {
                                let result = task::attempt(move || api::preset_create(draft)).await;
                                let _ = cx.update(|window, cx| match result {
                                    Ok(preset) => Toast::new(t!("desktop.ark.sets.saved", name = preset.name))
                                        .success()
                                        .show_in(window, cx),
                                    Err(error) => Toast::error(&error).show_in(window, cx),
                                });
                            })
                            .detach();
                    },
                ),
            ]
        })
        .open(window, cx);
}
