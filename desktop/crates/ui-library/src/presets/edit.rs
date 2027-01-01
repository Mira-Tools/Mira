//! Naming a preset, a new one or one that is there.

use std::collections::BTreeMap;

use qaqr_core::{
    api::presets::{self as api, Preset, PresetDraft, PresetMod, PresetUpdate},
    games::definitions::ARKNIGHTS,
    task,
};
use qaqr_ui::prelude::*;

use super::shared;

/// What only presets of Arknights can choose.
struct Parts {
    /// Using the preset changes what it records and nothing else.
    only: bool,
    /// The versions in use now, for a new preset. Nothing until they were read.
    current: Option<Vec<PresetMod>>,
    /// The characters whose versions are recorded, nothing for all.
    chosen: Option<Vec<SharedString>>,
}

struct Form {
    /// The preset that is changed, none for a new one.
    id: Option<String>,
    name: Entity<InputState>,
    note: Entity<InputState>,
    parts: Option<Parts>,
    busy: bool,
    error: Option<SharedString>,
    _changes: Subscription,
}

impl Parts {
    /// The characters that have versions in use, with their number.
    fn characters(&self) -> BTreeMap<&str, usize> {
        let mut characters = BTreeMap::new();
        for item in self.current.iter().flatten() {
            *characters.entry(item.character_name.as_str()).or_default() += 1;
        }
        characters
    }

    /// What is recorded. Nothing for everything that is in use.
    fn mods(&self) -> Option<Vec<PresetMod>> {
        let chosen = self.chosen.as_ref()?;
        let is_chosen = |item: &&PresetMod| chosen.iter().any(|name| **name == *item.character_name);
        Some(self.current.iter().flatten().filter(is_chosen).cloned().collect())
    }
}

impl Form {
    fn is_ready(&self, cx: &App) -> bool {
        let chosen = self.parts.as_ref().and_then(|parts| parts.chosen.as_ref());
        !self.busy && chosen.is_none_or(|chosen| !chosen.is_empty()) && !self.name.read(cx).value().trim().is_empty()
    }

    /// Reads which characters can be chosen.
    fn read(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async |this, cx| {
            let current = task::attempt(api::preset_current).await;
            let _ = this.update(cx, |this, cx| {
                match (current, &mut this.parts) {
                    (Ok(current), Some(parts)) => parts.current = Some(current.mods),
                    (Err(error), _) => this.error = Some(format!("{error:#}").into()),
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn save(&mut self, handle: LayerHandle, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_ready(cx) {
            return;
        }
        self.busy = true;
        self.error = None;
        cx.notify();
        let name = self.name.read(cx).value().trim().to_owned();
        let note = self.note.read(cx).value().trim().to_owned();
        let id = self.id.clone();
        let only = self.parts.as_ref().map(|parts| parts.only);
        let mods = self.parts.as_ref().and_then(Parts::mods);
        cx.spawn_in(window, async move |this, cx| {
            let created = id.is_none();
            let result = task::attempt(move || match id {
                Some(id) => api::preset_update(
                    &id,
                    PresetUpdate { name: Some(name), description: Some(note), only, ..Default::default() },
                ),
                None => api::preset_create(PresetDraft {
                    name,
                    description: note,
                    mods,
                    only: only.unwrap_or_default(),
                    ..Default::default()
                }),
            })
            .await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                match result {
                    Ok(preset) => {
                        let text = match created {
                            true => t!("mods.presets.created", name = preset.name),
                            false => t!("common.status.changesSaved"),
                        };
                        Toast::new(text).success().show_in(window, cx);
                        shared(cx).update(cx, |presets, cx| {
                            if created {
                                presets.announce_new(&preset.id, cx);
                            }
                            presets.reload(cx);
                        });
                        handle.close(window, cx);
                    }
                    Err(error) => this.error = Some(format!("{error:#}").into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn change(&mut self, change: impl FnOnce(&mut Parts), cx: &mut Context<Self>) {
        if let Some(parts) = &mut self.parts {
            change(parts);
            cx.notify();
        }
    }

    /// Everything in use, or the versions of some characters.
    fn scope(&self, parts: &Parts, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let characters = parts.characters();
        let chosen = parts.chosen.clone().unwrap_or_default();
        let options = characters.iter().filter(|(name, _)| !chosen.iter().any(|known| known.as_ref() == **name));
        let mut finder = Combobox::new("characters", None::<SharedString>)
            .placeholder(t!("desktop.ark.sets.addCharacter"))
            .wide()
            .on_change(cx.listener(|this, name: &SharedString, _, cx| {
                let name = name.clone();
                this.change(|parts| parts.chosen.get_or_insert_default().push(name), cx);
            }));
        for (name, count) in options {
            let name = SharedString::from((*name).to_owned());
            finder = finder.option(name.clone(), name).detail(t!("desktop.ark.sets.versions", count = count));
        }
        let names = chosen.iter().map(|name| {
            let taken = name.clone();
            Chip::new(name.clone(), name.clone()).on_remove(cx.listener(move |this, _, _, cx| {
                this.change(|parts| parts.chosen.get_or_insert_default().retain(|other| *other != taken), cx);
            }))
        });
        let is_some = parts.chosen.is_some();
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div().flex().child(
                    Segmented::new("scope", is_some)
                        .option(false, t!("desktop.ark.sets.everything"))
                        .option(true, t!("desktop.ark.sets.characters"))
                        .on_change(cx.listener(|this, some: &bool, _, cx| {
                            let some = *some;
                            this.change(
                                |parts| {
                                    parts.chosen = some.then(Vec::new);
                                    // A preset of a few characters is meant to leave the others alone.
                                    parts.only = some;
                                },
                                cx,
                            );
                        })),
                ),
            )
            .when(is_some, |place| {
                let place = if parts.current.is_some() { place.child(finder) } else { place.child(Skeleton::new()) };
                place.when(!chosen.is_empty(), |place| place.child(chips().children(names)))
            })
    }
}

impl Render for Form {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let parts = self.parts.as_ref();
        let scope = parts.filter(|_| self.id.is_none()).map(|parts| self.scope(parts, cx).into_any_element());
        let only = parts.map(|parts| {
            SettingRow::new("only", t!("desktop.ark.sets.only")).description(t!("desktop.ark.sets.onlyHint")).control(
                Switch::new("only-value", parts.only).on_change(cx.listener(|this, on: &bool, _, cx| {
                    let on = *on;
                    this.change(|parts| parts.only = on, cx);
                })),
            )
        });
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(TextField::of(&self.name).max_length(80).error(self.error.clone()))
            .child(TextField::of(&self.note).max_length(300))
            .children(scope)
            .children(only)
    }
}

fn open(title: String, hint: Option<String>, action: String, preset: Option<Preset>, window: &mut Window, cx: &mut App) {
    // A set of an operator always changes its own parts alone.
    let is_set = preset.as_ref().is_some_and(|preset| preset.operator.is_some());
    let only = preset.as_ref().is_some_and(|preset| preset.only);
    let parts = (cx.session().read(cx).is_game(ARKNIGHTS) && !is_set)
        .then(|| Parts { only, current: None, chosen: None });
    let (id, name, note) = preset.map_or_else(Default::default, |preset| (Some(preset.id), preset.name, preset.description));
    let form = cx.new(|cx| {
        let field = |text: String, hint: String, window: &mut Window, cx: &mut Context<Form>| {
            cx.new(|cx| InputState::new(window, cx).placeholder(hint).default_value(text))
        };
        let name = field(name, t!("mods.presets.namePlaceholder"), window, cx);
        let note = field(note, t!("mods.presets.optionalNotes"), window, cx);
        let changes = cx.observe(&name, |_, _, cx| cx.notify());
        let mut form = Form { _changes: changes, id, name, note, parts, busy: false, error: None };
        if form.parts.is_some() && form.id.is_none() {
            form.read(cx);
        }
        form
    });
    let focus = form.read(cx).name.read(cx).focus_handle(cx);
    let own: std::rc::Rc<std::cell::RefCell<Option<LayerHandle>>> = Default::default();
    let (buttons, closing) = (form.clone(), own.clone());
    let mut dialog = Dialog::new(title).small();
    if let Some(hint) = hint {
        dialog = dialog.subtitle(hint);
    }
    let handle = dialog
        .body(form)
        .focus(&focus)
        .buttons(move |_, cx| {
            let (form, handle) = (buttons.clone(), closing.clone());
            let this = form.read(cx);
            vec![
                DialogButton::cancel(),
                DialogButton::new(action.clone())
                    .primary()
                    .keep_open()
                    .busy(this.busy)
                    .disabled(!this.is_ready(cx))
                    .on_click(move |window, cx| {
                        if let Some(handle) = handle.borrow().clone() {
                            form.update(cx, |form, cx| form.save(handle, window, cx));
                        }
                    }),
            ]
        })
        .open(window, cx);
    *own.borrow_mut() = Some(handle);
}

/// Asks for a name and saves the Mods in use as a preset.
pub fn create(window: &mut Window, cx: &mut App) {
    let hint = Some(t!("mods.presets.snapshotHint"));
    open(t!("mods.presets.create"), hint, t!("settings.presets.save"), None, window, cx);
}

/// Changes the name and the note of a preset.
pub fn edit(id: &str, window: &mut Window, cx: &mut App) {
    let presets = shared(cx);
    let Some(preset) = presets.read(cx).get(id).filter(|preset| !preset.is_built_in).cloned() else { return };
    open(t!("common.actions.edit"), None, t!("common.actions.save"), Some(preset), window, cx);
}
