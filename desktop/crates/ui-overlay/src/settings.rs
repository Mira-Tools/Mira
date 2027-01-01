//! The settings of this window, and those of the game one wants to change while playing.

use qaqr_core::{
    api::{
        arknights::{
            HdMode, LaunchOption, LaunchOptionStatus, QualityChange, arknights_launch_option, arknights_set_launch_option,
        },
        overlay::{self as api, OverlaySettings, OverlaySettingsUpdate},
        spf::{self, SpfField},
    },
    games::definitions::{ARKNIGHTS, SILVER_PALACE},
    overlay::window::{self as rules, MAX_SCALE, MIN_SCALE, ManagerTarget, SCALE_STEP},
    task,
};
use qaqr_ui::prelude::*;
use qaqr_ui_arknights::ArknightsLibrary;
use qaqr_ui_extras::hotkeys;

use crate::{
    chrome::{self, DOCK},
    say,
    state::{MIN_OPACITY, OverlayState},
};

pub struct SettingsPage {
    state: Entity<OverlayState>,
    hotkey: SharedString,
    /// Whether the window of Arknights can be scaled, nothing until it was read.
    scaling: Option<LaunchOptionStatus>,
    /// Whether SPF reloads changed files, and whether Mods are only switched in menus.
    spf: Option<(bool, bool)>,
}

impl SettingsPage {
    pub fn new(state: Entity<OverlayState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        let mut this = Self { state, hotkey: SharedString::default(), scaling: None, spf: None };
        if is_arknights(cx) {
            let (library, keys) = (ArknightsLibrary::global(cx), hotkeys::shared(cx));
            cx.observe(&library, |_, _, cx| cx.notify()).detach();
            cx.observe(&keys, |_, _, cx| cx.notify()).detach();
        }
        this.read(cx);
        this
    }

    /// Reads what may have changed since the page was last open.
    pub fn read(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            if let Ok(keys) = task::attempt(|| Ok(api::get_overlay_hotkey())).await {
                let _ = this.update(cx, |this, cx| {
                    this.hotkey = spaced(if keys.hotkey.is_empty() { &keys.configured } else { &keys.hotkey });
                    cx.notify();
                });
            }
        })
        .detach();
        if is_arknights(cx) {
            cx.spawn(async move |this, cx| {
                let scaling = task::attempt(|| arknights_launch_option(LaunchOption::Window)).await.ok();
                let _ = this.update(cx, |this, cx| {
                    this.scaling = scaling;
                    cx.notify();
                });
            })
            .detach();
        }
        if cx.session().read(cx).is_game(SILVER_PALACE) {
            cx.spawn(async move |this, cx| {
                if let Ok(settings) = task::attempt(|| Ok(spf::settings())).await {
                    let _ = this.update(cx, |this, cx| {
                        this.spf = Some(spf_switches(&settings));
                        cx.notify();
                    });
                }
            })
            .detach();
        }
    }

    fn set_hotkey(&mut self, chord: &Chord, window: &mut Window, cx: &mut Context<Self>) {
        let chord = chord.accelerator().to_string();
        cx.spawn_in(window, async move |this, cx| {
            let result = task::attempt(move || api::set_overlay_hotkey(&chord)).await;
            let _ = this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(hotkey) => {
                        this.hotkey = spaced(&hotkey);
                        say::done(format!("{}{}", t!("overlay.hotkeys.prefix"), this.hotkey), window, cx);
                    }
                    Err(error) => say::failed(&error, window, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn set_scale(&mut self, scale: f64, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let result = task::attempt(move || api::resize_overlay(scale)).await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(scale) => this.state.update(cx, |state, cx| state.scaled(scale, cx)),
                Err(error) => say::failed(&error, window, cx),
            });
        })
        .detach();
    }

    /// A setting that is on or off. `said` are the sentences for on and off.
    fn switch(
        &self,
        id: &'static str,
        title: String,
        hint: String,
        on: bool,
        update: fn(bool) -> OverlaySettingsUpdate,
        said: [&'static str; 2],
        cx: &mut Context<Self>,
    ) -> SettingRow {
        SettingRow::new(id, title).description(hint).control(Switch::new((id, 0usize), on).on_change(cx.listener(
            move |this, on: &bool, window, cx| {
                let text = qaqr_core::i18n::translate(said[usize::from(!*on)], &[]);
                this.state.update(cx, |state, cx| state.update_settings(update(*on), text, window, cx));
            },
        )))
    }

    fn window_group(&self, settings: &OverlaySettings, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let scale = settings.overlay_scale;
        let state = self.state.clone();
        let saved = self.state.clone();
        let step = |id: &'static str, name: Lucide, label: String, to: f64, enabled: bool, cx: &mut Context<Self>| {
            IconButton::new(id, name, label)
                .filled()
                .disabled(!enabled)
                .on_click(cx.listener(move |this, _, window, cx| this.set_scale(to, window, cx)))
        };
        let smaller = step("smaller", Lucide::Minus, t!("overlay.zoom.out"), scale - SCALE_STEP, scale > MIN_SCALE + 0.001, cx);
        let larger = step("larger", Lucide::Plus, t!("overlay.zoom.in"), scale + SCALE_STEP, scale < MAX_SCALE - 0.001, cx);
        SettingGroup::new(t!("desktop.overlay.groups.window"))
            .child(
                SettingRow::new("scale", t!("overlay.zoom.title")).control(smaller).control(
                    Button::new("scale-reset", format!("{:.0}%", scale * 100.))
                        .ghost()
                        .tooltip(t!("overlay.zoom.reset"))
                        .on_click(cx.listener(|this, _, window, cx| this.set_scale(1., window, cx))),
                )
                .control(larger),
            )
            .child(
                SettingRow::new("opacity", t!("overlay.appearance.opacity")).stacked().control(
                    Slider::new("opacity-value", self.state.read(cx).opacity_percent())
                        .range(MIN_OPACITY, 100.)
                        .step(1.)
                        .unit("%")
                        .disabled(!cx.tokens().effects)
                        .on_change(move |percent, _, cx| state.update(cx, |state, cx| state.set_opacity(*percent, cx)))
                        .on_commit(move |_, _, cx| saved.read(cx).save_opacity()),
                ),
            )
            .child(
                SettingRow::new("hotkey", t!("overlay.hotkeys.showOverlay"))
                    .description(t!("overlay.hotkeys.captureHint"))
                    .control(KeyCapture::new("hotkey-value", self.hotkey.clone()).on_change(cx.listener(
                        |this, chord: &Chord, window, cx| this.set_hotkey(chord, window, cx),
                    ))),
            )
    }

    /// What the loader of Arknights can do. It reads no keys and no scripts.
    fn arknights_group(&self, settings: &OverlaySettings, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        SettingGroup::new(t!("desktop.overlay.groups.game"))
            .child(quality(cx))
            .child(self.scaling(cx))
            .child(self.switch(
                "preset-reload",
                t!("desktop.ark.overlay.presetNow"),
                t!("desktop.ark.overlay.presetNowHint"),
                settings.preset_auto_reload_enabled,
                |on| OverlaySettingsUpdate { preset_auto_reload_enabled: Some(on), ..Default::default() },
                ["desktop.ark.overlay.presetNowOn", "desktop.ark.overlay.presetNowOff"],
                cx,
            ))
            .child(keys(cx))
    }

    fn scaling(&self, cx: &mut Context<Self>) -> SettingRow {
        let state = self.scaling.as_ref();
        let can_change = state.is_some_and(|state| !state.game_running && (state.supported || state.enabled));
        let row = SettingRow::new("scaling", t!("arknights.window.label")).description(t!("arknights.window.hint")).control(
            Switch::new("scaling-value", state.is_some_and(|state| state.enabled)).disabled(!can_change).on_change(
                cx.listener(|this, on: &bool, window, cx| this.set_scaling(*on, window, cx)),
            ),
        );
        match state {
            Some(state) if state.game_running => row.note(Tone::Warning, t!("arknights.window.gameRunning")),
            Some(state) if !state.supported => row.note(Tone::Warning, t!("arknights.window.unsupported")),
            _ => row,
        }
    }

    fn set_scaling(&mut self, enabled: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(game) = self.scaling.as_ref().map(|state| state.game_path.clone()) else { return };
        cx.spawn_in(window, async move |this, cx| {
            let set = move || arknights_set_launch_option(LaunchOption::Window, enabled, &game);
            let result = task::attempt(set).await;
            let _ = this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(state) => this.scaling = Some(state),
                    Err(error) => say::failed(&error, window, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn game_groups(&self, settings: &OverlaySettings, cx: &mut Context<Self>) -> Div {
        let is_spf = self.state.read(cx).quick().game_id == SILVER_PALACE;
        let locate = SettingGroup::new(t!("desktop.overlay.groups.detection"))
            .child(self.switch(
                "activity",
                t!("overlay.activity.title"),
                t!(if is_spf { "desktop.overlay.spf.activityHint" } else { "overlay.activity.description" }),
                settings.activity_enabled,
                |on| OverlaySettingsUpdate { activity_enabled: Some(on), ..Default::default() },
                ["overlay.settings.saved", "overlay.settings.saved"],
                cx,
            ))
            .child(self.switch(
                "locate",
                t!("overlay.focus.autoTitle"),
                t!("overlay.focus.autoHint"),
                settings.auto_locate_enabled,
                |on| OverlaySettingsUpdate { auto_locate_enabled: Some(on), ..Default::default() },
                ["overlay.focus.autoEnabled", "overlay.focus.autoDisabled"],
                cx,
            ));
        // SPF reloads by itself, and its Mods are used on their own page.
        if is_spf {
            return div().flex().flex_col().gap(px(16.)).child(locate).child(self.spf_group(cx));
        }
        let game = SettingGroup::new(t!("desktop.overlay.groups.game"))
            .child(self.switch(
                "auto-reload",
                t!("overlay.reload.title"),
                t!("overlay.reload.description"),
                settings.auto_reload_enabled,
                |on| OverlaySettingsUpdate { auto_reload_enabled: Some(on), ..Default::default() },
                ["overlay.reload.enabled", "overlay.reload.disabled"],
                cx,
            ))
            .child(self.switch(
                "preset-reload",
                t!("overlay.presets.reloadTitle"),
                t!("overlay.presets.reloadDescription"),
                settings.preset_auto_reload_enabled,
                |on| OverlaySettingsUpdate { preset_auto_reload_enabled: Some(on), ..Default::default() },
                ["overlay.presets.reloadEnabled", "overlay.presets.reloadDisabled"],
                cx,
            ))
            .child(self.switch(
                "clickable",
                t!("overlay.hotkeys.clickTitle"),
                t!("overlay.hotkeys.clickDescription"),
                settings.clickable_hotkeys_enabled,
                |on| OverlaySettingsUpdate { clickable_hotkeys_enabled: Some(on), ..Default::default() },
                ["overlay.hotkeys.clickEnabled", "overlay.hotkeys.clickDisabled"],
                cx,
            ))
            .child(self.switch(
                "persist",
                t!("overlay.persist.toggleTitle"),
                t!("overlay.persist.restartHint"),
                settings.persist_bridge_enabled,
                |on| OverlaySettingsUpdate { persist_bridge_enabled: Some(on), ..Default::default() },
                ["overlay.persist.enabled", "overlay.persist.disabled"],
                cx,
            ));
        div().flex().flex_col().gap(px(16.)).child(locate).child(game)
    }
}

fn is_arknights(cx: &App) -> bool {
    cx.session().read(cx).is_game(ARKNIGHTS)
}

/// How pictures of everything are enlarged.
fn quality(cx: &mut App) -> SettingRow {
    let library = ArknightsLibrary::global(cx);
    let mode = library.read(cx).quality().map(|quality| quality.mode);
    let mut choice = Segmented::new("quality-value", mode.unwrap_or(HdMode::Off)).small();
    for option in HdMode::ALL {
        choice = choice.option(option, t!(&format!("desktop.arknights.hd.modes.{}", option.as_str()))).disabled(mode.is_none());
    }
    let choice = choice.on_change(move |mode: &HdMode, window, cx| {
        let change = (None, QualityChange::Global { mode: *mode });
        let done = library.update(cx, |library, cx| library.read_quality(Some(change), cx));
        window
            .spawn(cx, async move |cx| {
                if let Err(error) = done.await {
                    let _ = cx.update(|window, cx| say::failed(&error, window, cx));
                }
            })
            .detach();
    });
    SettingRow::new("quality", t!("arknights.quality.global")).description(t!("desktop.ark.overlay.qualityHint")).control(choice)
}

/// The keys that are set, with the way to where they are set.
fn keys(cx: &mut App) -> SettingRow {
    let rows = hotkeys::shared(cx).read(cx).rows().cloned().unwrap_or_default();
    let rows = rows.general.iter().chain(&rows.presets).chain(&rows.sets).filter(|row| !row.keys.is_empty());
    let set: Vec<_> = rows.map(|row| format!("{}：{}", row.title, spaced(&row.keys))).collect();
    let text = if set.is_empty() { t!("desktop.ark.overlay.noKeys") } else { set.join("\n") };
    SettingRow::new("keys", t!("settings.game.hotkeys")).description(text).control(
        Button::new("set-keys", t!("desktop.ark.overlay.setKeys")).on_click(|_, _, cx| {
            session::open(Route::GameSettings(Some("arknights-hotkeys".into())), cx);
            rules::open_manager(ManagerTarget { character_name: String::new(), mod_name: None });
        }),
    )
}

impl SettingsPage {
    /// What stands in for the reloading and remembering of other loaders.
    fn spf_group(&self, cx: &mut Context<Self>) -> SettingGroup {
        let Some((reloads, menu_only)) = self.spf else {
            return SettingGroup::new(t!("desktop.overlay.groups.game")).child(Skeleton::new().height(px(56.)));
        };
        let row = |field: SpfField, title: String, hint: String, on: bool| {
            SettingRow::new(field.key(), title).description(hint).control(Switch::new(field.key(), on).on_change(cx.listener(
                move |_: &mut Self, on: &bool, window, cx| {
                    let on = *on;
                    cx.spawn_in(window, async move |this, cx| {
                        let result = task::attempt(move || spf::set(&[(field, Some(on.into()))])).await;
                        let _ = this.update_in(cx, |this, window, cx| {
                            match result {
                                Ok(saved) => {
                                    this.spf = Some(spf_switches(&saved.settings));
                                    say::done(t!("common.status.changesSaved"), window, cx);
                                }
                                Err(error) => say::failed(&error, window, cx),
                            }
                            cx.notify();
                        });
                    })
                    .detach();
                },
            )))
        };
        let reload = row(
            SpfField::AutoReload,
            t!("desktop.spf.panel.auto_hot_reload"),
            t!("desktop.overlay.spf.autoReloadHint"),
            reloads,
        );
        let menu = row(SpfField::MenuOnly, t!("desktop.spf.keys.menu_only"), t!("desktop.spf.keys.menu_onlyHint"), menu_only);
        SettingGroup::new(t!("desktop.overlay.groups.game"))
            .description(t!("desktop.overlay.spf.savedHint"))
            .child(reload)
            .child(menu)
    }
}

fn spf_switches(settings: &spf::SpfSettings) -> (bool, bool) {
    (settings.is_on(SpfField::AutoReload), settings.is_on(SpfField::MenuOnly))
}

/// `Alt+F` as `Alt + F`.
fn spaced(hotkey: &str) -> SharedString {
    let mut names: Vec<_> = hotkey.split('+').map(str::trim).filter(|name| !name.is_empty()).collect();
    if hotkey.ends_with('+') {
        names.push("+");
    }
    names.join(" + ").into()
}

impl Render for SettingsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = self.state.read(cx).settings().cloned();
        let body = match settings {
            Some(settings) => div()
                .flex()
                .flex_col()
                .gap(px(16.))
                .child(self.window_group(&settings, cx))
                .child(if is_arknights(cx) {
                    self.arknights_group(&settings, cx).into_any_element()
                } else {
                    self.game_groups(&settings, cx).into_any_element()
                })
                .into_any_element(),
            None => div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .children((0..7).map(|_| Skeleton::new().height(px(56.)).corner(radius::CARD)))
                .into_any_element(),
        };
        let mark = icon(Lucide::Settings2, px(22.), cx.tokens().accent_text);
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(chrome::header(mark, t!("overlay.settings.title").into(), "".into(), &self.state, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(ScrollArea::new("settings").child(div().px(px(14.)).pt(px(4.)).pb(DOCK + px(14.)).child(body))),
            )
    }
}
