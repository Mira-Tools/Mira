//! The keys a loader listens to in the game. The importers have more of them in our build of their engine, and keys of
//! the player's own for Mods.

use qaqr_core::{
    api::engine,
    api::games::{self, Chord as LoaderChord, GameInfo, HotkeyGroup, HotkeyLoader, HotkeyRow, LoaderHotkeys},
    i18n, task,
};
use qaqr_ui::prelude::*;
use qaqr_ui_extras::hotkeys;

use super::engine::binds::BindsPart;
use crate::{
    registry::{Head, SettingsPart, groups},
    status::{Acting, Acts, Status, act, handler, say},
};

/// The keys of `d3dx.ini`, or EFF's. A click on a key records another one.
pub struct LoaderHotkeysPage {
    game_id: String,
    loader: HotkeyLoader,
    status: Entity<Status<LoaderHotkeys>>,
    debug: bool,
    acting: Acting,
    /// Only for the importers.
    binds: Option<Entity<BindsPart>>,
}

impl Acts for LoaderHotkeysPage {
    fn acting(&mut self) -> &mut Acting {
        &mut self.acting
    }
}

fn title(row: &HotkeyRow) -> String {
    row.name.clone().unwrap_or_else(|| t!(format!("settings.hotkeys.rows.{}", row.id)))
}

/// The groups of the engine in the order they stand in, with their names.
const ENGINE: [(HotkeyGroup, &str); 4] = [
    (HotkeyGroup::Mods, "mods"),
    (HotkeyGroup::Picture, "picture"),
    (HotkeyGroup::Camera, "camera"),
    (HotkeyGroup::Motion, "motion"),
];

/// Buttons of the mouse the game leaves free, with their names in the engine.
const MOUSE: [(&str, &str); 3] = [("MouseX1", "VK_XBUTTON1"), ("MouseX2", "VK_XBUTTON2"), ("MouseMiddle", "VK_MBUTTON")];

fn hint(loader: HotkeyLoader, row: &HotkeyRow) -> Option<String> {
    // `mira:mods_key` and `camera:toggle` are the engine's.
    if let Some((_, name)) = row.id.split_once(':') {
        let hint = format!("desktop.engine.keys.hints.{name}");
        return row.idle.clone().or_else(|| i18n::exists(&hint).then(|| t!(hint)));
    }
    if !row.active {
        return Some(row.idle.clone().unwrap_or_else(|| t!("settings.hotkeys.huntingOnly")));
    }
    let loader = if loader == HotkeyLoader::Eff { "eff" } else { "xxmi" };
    let key = format!("settings.hotkeys.hints.{loader}.{}", row.id);
    i18n::exists(&key).then(|| t!(key))
}

impl LoaderHotkeysPage {
    pub fn new(game: &GameInfo, loader: HotkeyLoader, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let id = game.id.clone();
        let status = Status::new(&[], move || games::game_hotkeys(Some(&id), loader), window, cx);
        let keys = hotkeys::shared(cx);
        cx.observe(&keys, |_, _, cx| cx.notify()).detach();
        let binds = (loader == HotkeyLoader::Xxmi).then(|| cx.new(|_| BindsPart::new(game.id.clone())));
        Self { game_id: game.id.clone(), loader, status, debug: false, acting: Acting::default(), binds }
    }

    /// Binds a key, or restores the loader's own one.
    fn save(&mut self, id: String, chord: Option<LoaderChord>, cx: &mut Context<Self>) {
        let (game_id, loader) = (self.game_id.clone(), self.loader);
        let said = if chord.is_some() { "settings.hotkeys.saved" } else { "settings.hotkeys.restored" };
        let running = id.clone();
        let work = task::attempt(move || games::game_set_hotkey(Some(&game_id), loader, &id, chord.as_ref()));
        act(self, running, work, Self::saved(t!(said)), cx);
    }

    /// Shows the keys as they are then. What is particular about a change goes before `said`.
    fn saved(said: String) -> impl FnOnce(&mut Self, LoaderHotkeys, &mut Context<Self>) + 'static {
        move |page, mut keys, cx| {
            say(keys.note.take().unwrap_or(said), cx);
            page.status.update(cx, |status, cx| status.publish(keys, cx));
        }
    }

    fn clear(&mut self, id: String, cx: &mut Context<Self>) {
        let (game_id, running) = (self.game_id.clone(), id.clone());
        let work = task::attempt(move || games::game_clear_hotkey(&game_id, &id));
        act(self, running, work, Self::saved(t!("common.status.saved")), cx);
    }

    fn set_menu_only(&mut self, on: bool, cx: &mut Context<Self>) {
        let game_id = self.game_id.clone();
        let work = task::attempt(move || games::game_set_menu_only(&game_id, on));
        act(self, "menu-only", work, Self::saved(t!("common.status.saved")), cx);
    }

    fn row(&self, row: &HotkeyRow, cx: &mut Context<Self>) -> SettingRow {
        let (id, restored) = (row.id.clone(), row.id.clone());
        let unset = || t!("common.status.unset");
        let mut capture = KeyCapture::new(SharedString::from(format!("key-{id}")), &row.value)
            .placeholder(unset())
            .busy(self.acting.is_busy())
            .on_change(cx.listener(move |page, chord: &Chord, _, cx| {
                let chord = LoaderChord {
                    ctrl: chord.ctrl,
                    alt: chord.alt,
                    shift: chord.shift,
                    key: chord.code.to_string(),
                };
                page.save(id.clone(), Some(chord), cx);
            }));
        if !row.takes_modifiers {
            capture = capture.accept(|chord: &Chord| match chord.has_modifier() {
                true => Err(t!("desktop.engine.keys.recordPlain").into()),
                false => Ok(()),
            });
        }
        if row.clearable && !row.value.is_empty() {
            let cleared = row.id.clone();
            capture = capture.on_clear(handler(cx, move |page, _, cx| page.clear(cleared.clone(), cx)));
        }
        // Clearing it does the same where nothing is the default.
        let restores = row.customized && !(row.clearable && row.default_value.is_empty());
        if restores {
            capture = capture.on_restore(handler(cx, move |page, _, cx| page.save(restored.clone(), None, cx)));
        }
        let mut setting = SettingRow::new(SharedString::from(row.id.clone()), title(row));
        if row.takes_mouse {
            setting = setting.control(self.mouse_button(row, cx));
        }
        let mut setting = setting.control(capture);
        if let Some(hint) = hint(self.loader, row) {
            setting = setting.description(hint);
        }
        if let Some(winner) = &row.taken_by {
            setting = setting.note(Tone::Warning, t!("desktop.engine.keys.takenBy", name = winner));
        } else if !row.shared_with.is_empty() {
            let names = row.shared_with.iter().map(|name| format!("「{name}」")).collect::<String>();
            setting = setting.note(Tone::Warning, t!("desktop.engine.keys.shared", names = names));
        } else if restores {
            let default = if row.default_value.is_empty() { unset() } else { row.default_value.clone() };
            setting = setting.note(Tone::Neutral, t!("settings.hotkeys.defaultValue", value = default));
        }
        setting
    }
}

impl LoaderHotkeysPage {
    /// The recorder takes keys alone.
    fn mouse_button(&self, row: &HotkeyRow, cx: &mut Context<Self>) -> IconButton {
        let (page, id) = (cx.weak_entity(), row.id.clone());
        let button = IconButton::new("mouse-button", Lucide::Mouse, t!("desktop.engine.keys.mouse")).disabled(self.acting.is_busy());
        button.menu(move |_, _| {
            Menu::new().items(MOUSE.map(|(code, name)| {
                let (page, id) = (page.clone(), id.clone());
                MenuItem::new(engine::key_label(name)).on_click(move |_, _, cx| {
                    let chord = LoaderChord { key: code.into(), ..Default::default() };
                    let _ = page.update(cx, |page, cx| page.save(id.clone(), Some(chord), cx));
                })
            }))
        })
    }

    /// The keys that put dancers elsewhere. Few want them, so they are folded.
    fn stage_keys(rows: Vec<SettingRow>) -> Option<Disclosure> {
        let keys = Disclosure::new("stage-keys", t!("desktop.engine.keys.stage")).detail(t!("desktop.engine.keys.stageHint"));
        (!rows.is_empty()).then(|| keys.children(rows))
    }
}

impl SettingsPart for LoaderHotkeysPage {
    fn head(&mut self, head: Head, _: &mut Window, cx: &mut Context<Self>) -> Head {
        let keys = self.status.read(cx).value();
        // A game that takes changes over by itself needs no word about it.
        let applies = keys.is_none_or(|keys| keys.engine.as_ref().is_some_and(|engine| engine.applies));
        if self.loader == HotkeyLoader::Xxmi && applies { head } else { head.description(t!("settings.hotkeys.description")) }
    }

    fn shown(&mut self, shown: bool, _: Option<SharedString>, _: &mut Window, cx: &mut Context<Self>) {
        self.acting.clear();
        self.status.update(cx, |status, cx| status.show(shown, cx));
        if let Some(binds) = self.binds.as_ref().filter(|_| shown) {
            binds.update(cx, |binds, cx| binds.read(cx));
        }
    }
}

impl Render for LoaderHotkeysPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let status = self.status.read(cx);
        let page = groups().children(self.acting.notice()).children(status.failure());
        let Some(keys) = status.value().cloned() else {
            return page.when(status.is_loading(), |page| page.child(super::placeholder_rows(3)));
        };
        if !keys.available {
            let text = match self.loader {
                HotkeyLoader::Eff => t!("settings.hotkeys.effMissing"),
                HotkeyLoader::Xxmi => t!("settings.hotkeys.xxmiMissing"),
                HotkeyLoader::Spf => String::new(),
            };
            return page.child(Notice::new(Tone::Warning, text));
        }
        let of = |group| keys.rows.iter().filter(move |row: &&HotkeyRow| row.group == group);
        let common = SettingGroup::new("").children(of(HotkeyGroup::Common).map(|row| self.row(row, cx)));
        let count = of(HotkeyGroup::Debug).count();
        let debug = (count > 0).then(|| {
            let label = match self.debug {
                true => t!("settings.hotkeys.hideDebug"),
                false => t!("settings.hotkeys.showDebug", count = count),
            };
            let toggle = Button::new("debug", label)
                .ghost()
                .small()
                .trailing(if self.debug { Lucide::ChevronUp } else { Lucide::ChevronDown })
                .on_click(cx.listener(|page, _, _, cx| {
                    page.debug = !page.debug;
                    cx.notify();
                }));
            let mut group = SettingGroup::new(t!("settings.hotkeys.debug")).action(toggle);
            if !keys.hunting {
                group = group.description(t!("settings.hotkeys.huntingOff"));
            }
            match self.debug {
                true => group.children(of(HotkeyGroup::Debug).map(|row| self.row(row, cx))),
                false => group,
            }
        });
        let engine = ENGINE.into_iter().filter_map(|(group, name)| {
            let rows: Vec<_> = of(group).map(|row| self.row(row, cx)).collect();
            let alone = group == HotkeyGroup::Camera && keys.engine.as_ref().is_some_and(|engine| engine.flies_alone);
            let hint = format!("desktop.engine.keys.{name}{}Hint", if alone { "Alone" } else { "" });
            let switch = keys.engine.as_ref().filter(|_| group == HotkeyGroup::Mods).map(|engine| {
                let locked = engine.protected.is_some() || self.acting.is_busy();
                let row = SettingRow::new("menu-only", t!("desktop.engine.keys.menuOnly"))
                    .description(t!("desktop.engine.keys.menuOnlyHint"))
                    .control(
                        Switch::new("menu-only", engine.menu_only)
                            .disabled(locked)
                            .on_change(cx.listener(|page, on: &bool, _, cx| page.set_menu_only(*on, cx))),
                    );
                match &engine.protected {
                    Some(reason) => row.note(Tone::Warning, reason.clone()),
                    None => row,
                }
            });
            let stage = (group == HotkeyGroup::Motion)
                .then(|| of(HotkeyGroup::Stage).map(|row| self.row(row, cx)).collect::<Vec<_>>())
                .and_then(Self::stage_keys);
            (!rows.is_empty()).then(|| {
                SettingGroup::new(t!(format!("desktop.engine.keys.groups.{name}")))
                    .when(i18n::exists(&hint), |group| group.description(t!(hint)))
                    .children(rows)
                    .children(stage)
                    .children(switch)
            })
        });
        let engine: Vec<_> = engine.collect();
        // Mira's own keys are the same whatever loader runs, so they are on the page of the main one.
        let own = if self.loader == HotkeyLoader::Xxmi { hotkeys::groups(cx) } else { Vec::new() };
        let binds = self.binds.clone().filter(|_| keys.engine.is_some());
        page.child(common).children(engine).children(binds).children(debug).children(own)
    }
}
