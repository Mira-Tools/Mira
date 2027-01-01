//! The presets of the current game, one list for all windows.

use qaqr_core::{
    api::{
        arknights_sets::HotkeyAction,
        presets::{
            self as api, PRESETS_CHANGED, Preset, PresetBinding, PresetList, PresetPrimary, PresetRequest, PresetUpdate,
        },
    },
    games::{arknights::service::is_building, definitions::ARKNIGHTS},
    task,
    view::presets as view,
};
use qaqr_ui::prelude::*;
use qaqr_ui_extras::hotkeys;

use super::share;

/// Lines of what went wrong in a message. The rest is counted.
const LISTED: usize = 3;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Load {
    #[default]
    Loading,
    Ready,
    Failed(SharedString),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PresetsEvent {
    /// The list, a preset or the one in use changed.
    Changed,
    /// A preset was made. The page shows it next.
    Created(SharedString),
    /// A preset was used. `complete` is false when Mods are missing or failed.
    Applied { id: SharedString, sentence: SharedString, complete: bool },
}

#[derive(Default)]
pub struct Presets {
    list: PresetList,
    state: Load,
    applying: Option<String>,
    reading: Option<Task<()>>,
}

impl EventEmitter<PresetsEvent> for Presets {}

struct Shared(Entity<Presets>);

impl Global for Shared {}

/// The presets of the current game. They are read at the first call and follow every change.
pub fn shared(cx: &mut App) -> Entity<Presets> {
    if let Some(shared) = cx.try_global::<Shared>() {
        return shared.0.clone();
    }
    let presets = cx.new(Presets::new);
    cx.set_global(Shared(presets.clone()));
    presets
}

impl Presets {
    fn new(cx: &mut Context<Self>) -> Self {
        let session = cx.session();
        cx.subscribe(&session, |this, _, event, cx| match event {
            SessionEvent::GameSwitched => {
                this.list = PresetList::default();
                this.state = Load::Loading;
                this.reload(cx);
            }
            // The primary loader may be another one.
            SessionEvent::GamesChanged => this.reload(cx),
            _ => {}
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let mut changes = PRESETS_CHANGED.stream();
            while changes.latest().await.is_some() {
                if this.update(cx, |this, cx| this.reload(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        let mut this = Self::default();
        this.reload(cx);
        this
    }

    /// Reads the list again. What was read before stays on the screen meanwhile.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        self.reading = Some(cx.spawn(async move |this, cx| {
            let result = task::attempt(api::preset_list).await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(list) => {
                        this.state = Load::Ready;
                        this.list = list;
                    }
                    Err(error) => this.state = Load::Failed(format!("{error:#}").into()),
                }
                cx.emit(PresetsEvent::Changed);
                cx.notify();
            });
        }));
    }

    pub fn state(&self) -> &Load {
        &self.state
    }

    /// The built-in preset first, then the user's in their order.
    pub fn all(&self) -> &[Preset] {
        &self.list.presets
    }

    pub fn get(&self, id: &str) -> Option<&Preset> {
        self.list.presets.iter().find(|preset| preset.id == id)
    }

    pub fn active_id(&self) -> Option<&str> {
        self.list.active_preset_id.as_deref()
    }

    /// The loader new presets belong to, in games with several primary ones.
    pub fn primary(&self) -> Option<&PresetPrimary> {
        self.list.primary.as_ref()
    }

    /// The preset that is being applied.
    pub fn applying(&self) -> Option<&str> {
        self.applying.as_deref()
    }

    /// The primary loader a preset from before loaders were recorded has to be bound to.
    fn unbound(&self, preset: &Preset) -> Option<PresetPrimary> {
        self.primary().filter(|_| !preset.is_built_in && preset.primary_loader.is_none()).cloned()
    }

    pub(super) fn announce_new(&mut self, id: &str, cx: &mut Context<Self>) {
        cx.emit(PresetsEvent::Created(SharedString::from(id.to_owned())));
    }

    /// Shows the new order at once and saves it.
    pub fn reorder(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        let place = |preset: &Preset| match preset.is_built_in {
            true => 0,
            false => 1 + ids.iter().position(|id| *id == preset.id).unwrap_or(ids.len()),
        };
        self.list.presets.sort_by_key(place);
        cx.notify();
        cx.spawn(async move |this, cx| {
            if let Err(error) = task::attempt(move || api::preset_reorder(&ids)).await {
                log::error!("preset order: {error:#}");
                let _ = this.update(cx, |this, cx| this.reload(cx));
            }
        })
        .detach();
    }
}

fn request(preset: &Preset, primary: Option<PresetPrimary>) -> PresetRequest {
    let bind = primary.map(|primary| PresetBinding { game_id: primary.game_id, primary_loader: primary.id });
    PresetRequest { preset_id: preset.id.clone(), bind }
}

/// Switches the Mods to those of a preset and says what came of it. Asks first when the preset does
/// not say yet which primary loader it is for.
pub fn apply(id: &str, window: &mut Window, cx: &mut App) {
    let presets = shared(cx);
    let this = presets.read(cx);
    let Some(preset) = this.get(id).cloned().filter(|_| this.applying.is_none()) else { return };
    match this.unbound(&preset) {
        None => use_preset(preset, None, cx),
        Some(primary) => {
            let loader = primary.label.clone();
            Question::new(t!("mods.presets.bindTitle", name = preset.name))
                .detail(t!("mods.presets.bindApply", loader = loader))
                .action(t!("mods.presets.confirmApply", loader = loader))
                .then(window, cx, move |_, cx| use_preset(preset, Some(primary), cx));
        }
    }
}

/// The message about a preset in use. The next one takes its place.
const APPLIED: &str = "preset";

fn use_preset(preset: Preset, primary: Option<PresetPrimary>, cx: &mut App) {
    let presets = shared(cx);
    presets.update(cx, |presets, cx| {
        presets.applying = Some(preset.id.clone());
        cx.notify();
    });
    let request = request(&preset, primary);
    if cx.session().read(cx).is_game(ARKNIGHTS) && is_building() {
        Toast::new(t!("desktop.arknights.afterBuild")).info().key(APPLIED).sticky().show(cx);
    }
    cx.spawn(async move |cx| {
        let result = task::attempt(move || api::preset_activate(&request)).await;
        presets.update(cx, |presets, cx| {
            presets.applying = None;
            presets.reload(cx);
        });
        match result {
            Err(error) => cx.update(|cx| {
                Toast::dismiss(APPLIED, cx);
                Toast::error(&error).show(cx);
            }),
            Ok(results) => {
                let sentence = view::result_sentence(&preset, &results);
                let complete = results.missing == 0 && results.errors.is_empty() && results.reload_error.is_none();
                presets.update(cx, |_, cx| {
                    cx.emit(PresetsEvent::Applied {
                        id: preset.id.clone().into(),
                        sentence: sentence.clone().into(),
                        complete,
                    });
                });
                let toast = match results.next_start {
                    0 => Toast::new(sentence),
                    _ => crate::restart::offer(sentence),
                };
                let toast = toast.key(APPLIED);
                let toast = if complete { toast.success() } else { toast.warning() };
                let reload = results.reload_error.map(|error| t!("arknights.reloadToggleFailed", error = error));
                let mut failed: Vec<_> = reload.into_iter().chain(results.errors.iter().take(LISTED).cloned()).collect();
                if results.errors.len() > LISTED {
                    failed.push(t!("desktop.arknights.andMore", count = results.errors.len() - LISTED));
                }
                let toast = if failed.is_empty() { toast } else { toast.detail(failed.join("\n")).sticky() };
                cx.update(|cx| toast.show(cx));
            }
        }
    })
    .detach();
}

/// Replaces the Mods of a preset with those in use now, after asking.
pub fn snapshot(id: &str, window: &mut Window, cx: &mut App) {
    let presets = shared(cx);
    let Some(preset) = presets.read(cx).get(id).cloned() else { return };
    let primary = presets.read(cx).unbound(&preset);
    let question = match &primary {
        Some(primary) => Question::new(t!("mods.presets.bindTitle", name = preset.name))
            .detail(t!("mods.presets.bindSnapshot", loader = primary.label))
            .action(t!("mods.presets.confirmSnapshot", loader = primary.label)),
        None => Question::new(t!("desktop.presets.snapshotTitle", name = preset.name))
            .detail(t!(if preset.only { "desktop.ark.sets.snapshotDetail" } else { "desktop.presets.snapshotDetail" }))
            .action(t!("common.actions.update")),
    };
    let request = request(&preset, primary);
    question.danger().then(window, cx, move |_, cx| {
        cx.spawn(async move |cx| {
            let result = task::attempt(move || api::preset_snapshot(&request)).await;
            presets.update(cx, |presets, cx| presets.reload(cx));
            cx.update(|cx| match result {
                Ok(preset) => {
                    let count = view::counts(&preset).0;
                    Toast::new(t!("mods.presets.updated", name = preset.name, modsCount = count)).success().show(cx);
                }
                Err(error) => Toast::error(&error).show(cx),
            });
        })
        .detach();
    });
}

pub fn delete(id: &str, window: &mut Window, cx: &mut App) {
    let presets = shared(cx);
    let Some(preset) = presets.read(cx).get(id).filter(|preset| !preset.is_built_in).cloned() else { return };
    let name = preset.name.clone();
    Question::new(t!("mods.presets.delete"))
        .detail(t!("mods.presets.confirmDelete", name = name))
        .action(t!("common.actions.delete"))
        .danger()
        .run(move |_, _, cx| {
            let (id, name, presets) = (preset.id.clone(), name.clone(), presets.clone());
            Some(cx.spawn(async move |cx| {
                task::attempt(move || api::preset_delete(&id)).await?;
                presets.update(cx, |presets, cx| presets.reload(cx));
                cx.update(|cx| Toast::new(t!("mods.presets.deleted", name = name)).success().show(cx));
                Ok(())
            }))
        })
        .then(window, cx, |_, _| {});
}

/// Takes one Mod of the primary loader out of a preset.
pub(super) fn remove_mod(id: &str, character: &str, mod_name: &str, cx: &mut App) {
    let presets = shared(cx);
    let Some(preset) = presets.read(cx).get(id).cloned() else { return };
    let kept = preset.mods.into_iter().filter(|item| item.character_name != character || item.mod_name != mod_name);
    let update = PresetUpdate { mods: Some(kept.collect()), ..Default::default() };
    let id = preset.id;
    cx.spawn(async move |cx| {
        let result = task::attempt(move || api::preset_update(&id, update)).await;
        presets.update(cx, |presets, cx| presets.reload(cx));
        if let Err(error) = result {
            cx.update(|cx| Toast::error(&error).show(cx));
        }
    })
    .detach();
}

/// Reads the presets again, for a page that offers to try once more.
pub fn reload(cx: &mut App) {
    shared(cx).update(cx, |presets, cx| presets.reload(cx));
}

/// What can be done with a preset besides using it. The built-in one has no such entries.
pub fn menu(id: &str, cx: &App) -> Menu {
    entries(Menu::new(), id, cx)
}

/// Adds the entries of a preset to a menu that already has some.
pub(super) fn entries(menu: Menu, id: &str, cx: &App) -> Menu {
    let Some(preset) = own(id, cx) else { return menu };
    let update = if preset.only { "desktop.ark.sets.update" } else { "settings.presets.updateSnapshot" };
    let id = preset.id.clone();
    let update = MenuItem::new(t!(update)).icon(Lucide::RefreshCw).on_click(move |_, window, cx| snapshot(&id, window, cx));
    manage(menu.separator().item(update), &preset.id, cx)
}

/// A preset of the user's.
fn own<'a>(id: &str, cx: &'a App) -> Option<&'a Preset> {
    cx.try_global::<Shared>()?.0.read(cx).get(id).filter(|preset| !preset.is_built_in)
}

/// Adds what can be done with a preset whatever it holds: its name, its key, sharing, deleting.
pub fn manage(menu: Menu, id: &str, cx: &App) -> Menu {
    let Some(preset) = own(id, cx) else { return menu };
    let on = |act: fn(&str, &mut Window, &mut App)| {
        let id = preset.id.clone();
        move |_: &ClickEvent, window: &mut Window, cx: &mut App| act(&id, window, cx)
    };
    let (action, name) = (HotkeyAction::Preset(preset.id.clone()), view::name(preset));
    let menu = menu
        .item(MenuItem::new(t!("common.actions.edit")).icon(Lucide::Pencil).on_click(on(super::edit)))
        .item(
            MenuItem::new(t!("desktop.ark.hotkeys.set"))
                .icon(Lucide::Keyboard)
                .on_click(move |_, window, cx| hotkeys::ask(action.clone(), &name, window, cx)),
        );
    let menu = match cx.session().read(cx).is_game(ARKNIGHTS) {
        true => menu.item(share::item(vec![preset.id.clone()], view::name(preset))),
        false => menu,
    };
    menu.separator()
        .item(MenuItem::new(t!("common.actions.delete")).icon(Lucide::Trash).danger().on_click(on(delete)))
}
