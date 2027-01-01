//! What the pages of the in-game window share: its settings, the temporary pauses, which Mods are
//! on screen now, and the few actions that work from everywhere.

use std::time::Duration;

use qaqr_core::{
    api::overlay::{
        self as api, Activity, ActivityStatus, OverlaySettings, OverlaySettingsUpdate, PauseMode, QuickOutcome,
        QuickStatus, Reload, ReloadReport,
    },
    api::{graphics, wuwa},
    games::definitions::{ARKNIGHTS, SILVER_PALACE, WUTHERING_WAVES},
    overlay::{
        activity,
        window::{self as rules, Panel},
    },
    prefs, task,
};
use qaqr_ui::prelude::*;
use qaqr_ui_library::restart;

use crate::{say, view::Page};

const OPACITY_KEY: &str = "qaqr.overlay.libraryOpacity";
pub const MIN_OPACITY: f64 = 50.;
const DEFAULT_OPACITY: f64 = 84.;

const POLL: Duration = Duration::from_secs(1);

/// An action that runs. Only one does at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    ReadDots,
    PauseAll,
    Original,
    Outfit,
    Reload,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StateEvent {
    Shown,
    Hidden,
    /// Other Mods or characters are on screen.
    ActivityChanged,
    /// A pause switched Mods.
    ModsSwitched,
    /// The game has read its scripts again.
    Reloaded,
    /// The game hides Mods, or shows them again.
    Paused,
    /// A control of a Mod was used here.
    ControlUsed,
}

pub struct OverlayState {
    settings: Option<OverlaySettings>,
    quick: QuickStatus,
    activity: Activity,
    has_dlss: bool,
    pinned: bool,
    opacity: f64,
    visible: bool,
    /// What the window shows.
    page: Page,
    /// What the side panel shows while it is open.
    side: Option<Panel>,
    running: Option<Action>,
    read_cancel: Option<task::CancelToken>,
    read_result: Option<anyhow::Result<wuwa::ReadReport>>,
    _poll: Task<()>,
}

impl EventEmitter<StateEvent> for OverlayState {}

impl OverlayState {
    pub fn new(cx: &mut Context<Self>) -> Self {
        cx.spawn(async move |this, cx| {
            let mut scales = api::SCALE_CHANGED.stream();
            while let Some(scale) = scales.latest().await {
                if this.update(cx, |this, cx| this.scaled(scale, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        let opacity = prefs::get(OPACITY_KEY).and_then(|text| text.parse().ok());
        cx.subscribe(&cx.session(), |this, _, event: &SessionEvent, cx| {
            if *event == SessionEvent::GameSwitched {
                if let Some(token) = this.read_cancel.take() {
                    token.cancel();
                }
                this.read_result = None;
                this.activity = Activity::default();
                this.quick = QuickStatus::default();
                this.has_dlss = false;
                this.read(None, cx);
            }
        })
        .detach();
        Self {
            settings: None,
            quick: QuickStatus::default(),
            activity: Activity::default(),
            has_dlss: false,
            pinned: false,
            opacity: opacity.filter(|opacity| (MIN_OPACITY..=100.).contains(opacity)).unwrap_or(DEFAULT_OPACITY),
            visible: false,
            page: Page::default(),
            side: None,
            running: None,
            read_cancel: None,
            read_result: None,
            _poll: cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(POLL).await;
                    let Ok((detects, visible)) = this.read_with(cx, |this, _| (this.detects(), this.visible)) else { break };
                    // A hidden window keeps asking: only two different answers tell that the game draws. Where the game
                    // itself is asked, one is enough.
                    if detects && (visible || !activity::asks_the_game()) {
                        look(&this, visible, cx).await;
                    }
                }
            }),
        }
    }

    /// Nothing until they were read for the first time.
    pub fn settings(&self) -> Option<&OverlaySettings> {
        self.settings.as_ref()
    }
    pub fn quick(&self) -> &QuickStatus {
        &self.quick
    }
    /// DLSS 5 can be set for this game.
    pub fn has_dlss(&self) -> bool {
        self.has_dlss
    }
    pub fn is_pinned(&self) -> bool {
        self.pinned
    }
    pub fn is_visible(&self) -> bool {
        self.visible
    }
    /// The page the user sees now.
    pub fn open_page(&self) -> Option<Page> {
        self.visible.then_some(self.page)
    }
    pub fn set_page(&mut self, page: Page) {
        self.page = page;
    }
    /// Silver Palace, with SPF for its runs.
    pub fn has_spf(&self) -> bool {
        self.quick.controls && self.quick.game_id == SILVER_PALACE
    }
    /// Wuthering Waves, whose engine has a camera and movements. What a build lacks its pages say.
    pub fn has_engine(&self) -> bool {
        self.quick.controls && self.quick.game_id == WUTHERING_WAVES
    }
    pub fn side(&self) -> Option<Panel> {
        self.side
    }
    pub fn set_side(&mut self, side: Option<Panel>, cx: &mut Context<Self>) {
        self.side = side;
        cx.notify();
    }
    pub fn is_running(&self, action: Action) -> bool {
        self.running == Some(action)
    }

    fn detects(&self) -> bool {
        self.settings.as_ref().is_some_and(|settings| settings.activity_enabled)
    }
    pub fn locates(&self) -> bool {
        self.settings.as_ref().is_some_and(|settings| settings.activity_enabled && settings.auto_locate_enabled)
    }
    pub fn activity(&self) -> &Activity {
        &self.activity
    }
    pub fn is_on_screen(&self, character: &str) -> bool {
        let activity = &self.activity;
        activity.characters.iter().any(|name| name == character) || activity.mods.iter().any(|item| item.character_name == character)
    }
    /// Whom the player moves, where the game tells.
    pub fn player(&self) -> Option<&str> {
        self.activity.characters.first().map(String::as_str)
    }
    /// The Mods of a character that are on screen.
    pub fn mods_on_screen(&self, character: &str) -> impl Iterator<Item = &str> {
        let own = self.activity.mods.iter().filter(move |item| item.character_name == character);
        own.map(|item| item.mod_name.as_str())
    }
    /// What the detection found, empty when it is off.
    pub fn activity_text(&self) -> String {
        if !self.detects() {
            return String::new();
        }
        let is_spf = self.quick.game_id == SILVER_PALACE;
        match self.activity.status {
            ActivityStatus::Unsupported if is_spf => t!("desktop.overlay.spf.activityOld"),
            ActivityStatus::Waiting if is_spf => t!("desktop.overlay.spf.activityWaits"),
            ActivityStatus::Unsupported => t!("overlay.activity.noMarkers"),
            ActivityStatus::Waiting => t!("overlay.activity.waiting"),
            ActivityStatus::Live => {
                let worn = self.activity.mods.iter().map(|item| &item.character_name);
                let mut names: Vec<_> = self.activity.characters.iter().chain(worn).collect();
                names.sort_unstable();
                names.dedup();
                match names.len() {
                    0 => t!("overlay.activity.noneDetected"),
                    size => t!("overlay.activity.detectedCount", size = size),
                }
            }
        }
    }

    /// How much of the window's own colour lies over the game, from 0 to 1.
    pub fn opacity(&self) -> f32 {
        (self.opacity / 100.) as f32
    }
    pub fn opacity_percent(&self) -> f64 {
        self.opacity
    }
    pub fn set_opacity(&mut self, percent: f64, cx: &mut Context<Self>) {
        self.opacity = percent.clamp(MIN_OPACITY, 100.);
        cx.notify();
    }
    pub fn save_opacity(&self) {
        prefs::set(OPACITY_KEY, format!("{:.0}", self.opacity));
    }

    pub fn shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.visible = true;
        if let Some(token) = &self.read_cancel {
            token.cancel();
        }
        self.report_dots(window, cx);
        self.pinned = rules::is_pinned();
        self.read(Some(window), cx);
        cx.emit(StateEvent::Shown);
        cx.notify();
    }

    pub fn hidden(&mut self, cx: &mut Context<Self>) {
        self.visible = false;
        self.pinned = rules::is_pinned();
        cx.emit(StateEvent::Hidden);
        cx.notify();
    }

    /// Reads the settings and the state of the game. With a window it says what an earlier pause
    /// left behind.
    fn read(&mut self, window: Option<&mut Window>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let settings = task::attempt(|| Ok(api::get_settings())).await;
            let _ = this.update(cx, |this, cx| {
                match settings {
                    Ok(settings) => this.settings = Some(settings),
                    Err(error) => log::error!("in-game window: {error:#}"),
                }
                cx.notify();
            });
        })
        .detach();
        self.read_dlss(cx);
        cx.spawn(async move |this, cx| look(&this, true, cx).await).detach();
        let handle = window.map(|window| window.window_handle());
        cx.spawn(async move |this, cx| {
            let quick = task::attempt(api::get_quick_status).await;
            let interrupted = this.update(cx, |this, cx| this.receive_quick(quick, cx)).unwrap_or_default();
            if let Some(handle) = handle
                && interrupted > 0
            {
                let _ = handle.update(cx, |_, window, cx| {
                    say::note(t!("overlay.quick.interrupted", count = interrupted), window, cx);
                });
            }
        })
        .detach();
    }

    /// Returns how many Mods an earlier pause left switched off.
    fn receive_quick(&mut self, quick: anyhow::Result<QuickStatus>, cx: &mut Context<Self>) -> usize {
        match quick {
            Ok(quick) => self.quick = quick,
            Err(error) => log::warn!("in-game window: {error:#}"),
        }
        cx.notify();
        self.quick.interrupted
    }

    fn read_dlss(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let panel = task::attempt(|| Ok(graphics::get_dlss5())).await;
            let _ = this.update(cx, |this, cx| {
                this.has_dlss = panel.is_ok_and(|panel| panel.available);
                cx.notify();
            });
        })
        .detach();
    }

    fn receive_activity(&mut self, activity: Activity, cx: &mut Context<Self>) {
        let moved = self.activity.mods != activity.mods || self.activity.characters != activity.characters;
        let changed = moved || self.activity.status != activity.status;
        self.activity = activity;
        if moved {
            cx.emit(StateEvent::ActivityChanged);
        }
        if changed {
            cx.notify();
        }
    }

    pub fn toggle_pin(&mut self, cx: &mut Context<Self>) {
        self.pinned = !self.pinned;
        rules::set_pinned(self.pinned);
        cx.notify();
    }

    /// Changes settings and says `saved`.
    pub fn update_settings(
        &mut self,
        update: OverlaySettingsUpdate,
        saved: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let settings = task::attempt(move || api::update_settings(update)).await;
            let _ = this.update_in(cx, |this, window, cx| {
                match settings {
                    Ok(settings) => {
                        if !settings.activity_enabled {
                            this.activity = Activity::default();
                            cx.emit(StateEvent::ActivityChanged);
                        }
                        this.settings = Some(settings);
                        say::done(saved, window, cx);
                    }
                    Err(error) => say::failed(&error, window, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The window has another size now.
    pub fn scaled(&mut self, scale: f64, cx: &mut Context<Self>) {
        if let Some(settings) = &mut self.settings {
            settings.overlay_scale = scale;
            cx.notify();
        }
    }

    /// Runs an action and says what became of it.
    fn act<T: Send + 'static>(
        &mut self,
        action: Action,
        work: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
        finish: impl FnOnce(&mut Self, T, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.running.is_some() {
            return;
        }
        self.running = Some(action);
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = task::attempt(work).await;
            let quick = task::attempt(api::get_quick_status).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.running = None;
                this.receive_quick(quick, cx);
                match result {
                    Ok(result) => finish(this, result, window, cx),
                    Err(error) => say::failed(&error, window, cx),
                }
            });
        })
        .detach();
    }

    /// Hide first so neither overlay window is in the capture or receives game input.
    pub fn read_dots(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.running.is_some() || !self.visible {
            return;
        }
        let token = task::CancelToken::new();
        self.running = Some(Action::ReadDots);
        self.read_cancel = Some(token.clone());
        cx.notify();
        rules::hide();
        let handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            let result = task::attempt(move || wuwa::wuwa_read_dots(token)).await;
            let show = this.update(cx, |state, cx| {
                state.running = None;
                if state.read_cancel.take().is_some() {
                    state.read_result = Some(result);
                }
                cx.notify();
                state.visible
            });
            if matches!(show, Ok(true)) {
                let _ = handle.update(cx, |_, window, cx| {
                    let _ = this.update(cx, |state, cx| state.report_dots(window, cx));
                });
            }
        }).detach();
    }

    fn report_dots(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(result) = self.read_result.take() {
            match result {
                Ok(report) if report.left == 0 => {
                    say::done(t!("desktop.overlay.readDots.done", count = report.opened), window, cx);
                }
                Ok(report) => {
                    say::note(t!("desktop.overlay.readDots.remaining", count = report.opened, left = report.left), window, cx);
                }
                Err(error) => say::failed(&error, window, cx),
            }
        }
    }

    /// Hides every Mod of the game to see the original, or shows them again.
    pub fn toggle_pause(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let done = |this: &mut Self, outcome, window: &mut Window, cx: &mut Context<Self>| {
            let text = match (&outcome, this.quick.game_id == SILVER_PALACE) {
                (QuickOutcome::Channel { paused: true, .. }, true) => t!("desktop.overlay.pause.hidden"),
                (QuickOutcome::Channel { paused: false, .. }, true) => t!("desktop.overlay.pause.shown"),
                _ => paused_text(&outcome),
            };
            this.finish_pause(&outcome, text, window, cx);
        };
        self.act(Action::PauseAll, api::toggle_quick_pause_all, done, window, cx);
    }

    /// Puts a character back in its original look, or gives it its Mods again.
    pub fn toggle_original(&mut self, character: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        let name = character.to_string();
        let done = move |this: &mut Self, outcome, window: &mut Window, cx: &mut Context<Self>| {
            let text = match &outcome {
                QuickOutcome::Restored { count, .. } => {
                    t!("overlay.quick.characterRestored", character = character, count = count)
                }
                QuickOutcome::Character { paused: true, .. } => t!("desktop.overlay.pause.characterHidden", character = character),
                QuickOutcome::Character { paused: false, .. } => t!("desktop.overlay.pause.characterShown", character = character),
                _ => t!("overlay.quick.characterPaused", character = character),
            };
            this.finish_pause(&outcome, text, window, cx);
        };
        self.act(Action::Original, move || api::toggle_quick_character(&name), done, window, cx);
    }

    fn finish_pause(&mut self, outcome: &QuickOutcome, text: String, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(outcome, QuickOutcome::Paused { .. } | QuickOutcome::Restored { .. }) {
            cx.emit(StateEvent::ModsSwitched);
        } else {
            cx.emit(StateEvent::Paused);
        }
        // Hiding cannot take files of the game back.
        let packages = match outcome {
            QuickOutcome::Channel { paused: true, packages } | QuickOutcome::Character { paused: true, packages, .. } => *packages,
            _ => 0,
        };
        if packages == 0 {
            return say::done(text, window, cx);
        }
        Toast::new(text)
            .success()
            .detail(t!("desktop.overlay.pause.packages", count = packages))
            .duration(Duration::from_secs(8))
            .show_in(window, cx);
    }

    pub fn wear(&mut self, character: String, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let text = t!("desktop.overlay.outfit.worn", character = character, name = name);
        let work = move || api::outfits(&character, &api::OutfitAction::Wear(name));
        self.act(Action::Outfit, work, move |_, outfits, window, cx| {
            match outfits.next_start {
                0 => say::done(text, window, cx),
                count => restart::offer(text).detail(t!("desktop.overlay.outfit.nextStart", count = count)).show_in(window, cx),
            }
            cx.emit(StateEvent::ModsSwitched);
            cx.emit(StateEvent::Reloaded);
        }, window, cx);
    }

    /// Reloads the Mods of the running game.
    pub fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let done = |_: &mut Self, reload, window: &mut Window, cx: &mut Context<Self>| {
            match &reload {
                Reload::None if cx.session().read(cx).is_game(ARKNIGHTS) => {
                    return say::note(t!("desktop.ark.overlay.notRunning"), window, cx);
                }
                Reload::None => return say::note(t!("desktop.overlay.reload.atStart"), window, cx),
                Reload::Arknights(done) => match done.note() {
                    Some(text) => say::note(text, window, cx),
                    None if done.bundle_count == 0 => {
                        return say::note(t!("desktop.ark.overlay.unchanged"), window, cx);
                    }
                    None => say::done(t!("desktop.ark.overlay.reloaded", count = done.bundle_count), window, cx),
                },
                Reload::Keys => say::done(t!("desktop.overlay.reload.pressed"), window, cx),
                Reload::Channel(report) if report.failures > 0 && activity::asks_the_game() => {
                    Toast::new(t!("desktop.spf.errors.found", count = report.failures))
                        .warning()
                        .action(t!("desktop.spf.errors.show"), qaqr_ui_library::spf::show_errors)
                        .show_in(window, cx);
                }
                Reload::Channel(report) => say::done(reload_text(report), window, cx),
            }
            cx.emit(StateEvent::Reloaded);
        };
        self.act(Action::Reload, api::trigger_reload, done, window, cx);
    }
}

/// Asks which Mods are on screen. With `prepare` the scripts that tell it are written first, which
/// costs nothing while the Mods are the same.
async fn look(this: &WeakEntity<OverlayState>, prepare: bool, cx: &mut AsyncApp) {
    let activity = task::attempt(move || {
        if prepare {
            activity::prepare(None);
        }
        Ok(api::get_activity())
    });
    if let Ok(activity) = activity.await {
        let _ = this.update(cx, |this, cx| this.receive_activity(activity, cx));
    }
}

fn paused_text(outcome: &QuickOutcome) -> String {
    match outcome {
        QuickOutcome::Channel { paused: true, .. } => t!("overlay.quick.channelHidden"),
        QuickOutcome::Channel { paused: false, .. } | QuickOutcome::Character { .. } => t!("overlay.quick.channelShown"),
        QuickOutcome::Key { key } => t!("overlay.quick.keySent", key = key),
        QuickOutcome::Paused { count, failed: 0 } => t!("overlay.quick.allPaused", count = count),
        QuickOutcome::Paused { count, failed } => t!("overlay.quick.pausedPartial", count = count, failed = failed),
        QuickOutcome::Restored { count, .. } => t!("overlay.quick.allRestored", count = count),
    }
}

/// What the pause button does now.
pub fn pause_hint(quick: &QuickStatus) -> String {
    match quick.all_mode {
        PauseMode::Key => t!("overlay.quick.keyToggle", key = quick.key.as_deref().unwrap_or_default()),
        PauseMode::Channel if quick.game_id == SILVER_PALACE => {
            t!(if quick.paused { "desktop.overlay.pause.show" } else { "desktop.overlay.pause.hide" })
        }
        PauseMode::Channel if quick.paused => t!("overlay.quick.channelShow"),
        PauseMode::Channel => t!("overlay.quick.channelHide"),
        PauseMode::Files if quick.paused => t!("overlay.quick.resumeAll", count = quick.paused_count),
        PauseMode::Files => t!("overlay.quick.pauseAll"),
    }
}

/// `已刷新`, with what failed to load.
pub fn reload_text(report: &ReloadReport) -> String {
    let mut text = match report.failures {
        0 => t!("overlay.reload.completedSuffix"),
        count => t!("overlay.reload.completedWithFailures", count = count),
    };
    if let Some(count) = report.eff_failed.filter(|count| *count > 0) {
        text += &t!("overlay.reload.effRefreshFailed", count = count);
    }
    text.trim_start_matches([' ', '·']).to_owned()
}
