//! EFMR as every page of it shows it: one state, one way to change it, and the reload that hands changes to a
//! running game.

use std::time::Duration;

use qaqr_core::{
    api::{
        desktop,
        efmr::{self, FileFault, MotionField, MotionReload, MotionSettings, MotionValue},
        endfield::{
            self, CameraField, CameraSettings, CameraValue, EfmrStatus, NativeOptions, OptionField, ProfileChange,
        },
        install::ComponentSource,
        overlay::{self, Reload},
    },
    error::Result,
    task,
    view::efmr_keys::value_name,
};
use qaqr_ui::prelude::*;

use crate::{
    camera::CameraHost,
    outbox::{Delivery, Outbox, Sends, send},
    registry::{Head, groups},
    status::Status,
};

/// How often a game that has yet to read changes is asked whether it still runs.
const LOOK: Duration = Duration::from_secs(4);
/// Settings of performances that follow each other quickly are handed over together.
const SETTLES: Duration = Duration::from_millis(300);
/// One message for a row of changes.
const SAVED: &str = "efmr-saved";

pub struct Efmr {
    pub status: Entity<Status<EfmrStatus>>,
    options: Outbox<OptionField, String>,
    camera: Outbox<CameraField, CameraValue>,
    motion: Outbox<MotionField, Option<MotionValue>>,
    handing: Option<Task<()>>,
    /// The running game has not read the last changes.
    waiting: bool,
    looking: bool,
    reloading: bool,
}

struct Shared(WeakEntity<Efmr>);

impl Global for Shared {}

impl Efmr {
    /// The state all pages share, for a page that is drawn again when it changes.
    pub fn of<P: 'static>(window: &mut Window, cx: &mut Context<P>) -> Entity<Self> {
        let kept = cx.try_global::<Shared>().and_then(|shared| shared.0.upgrade());
        let efmr = kept.unwrap_or_else(|| {
            let efmr = cx.new(|cx| Self {
                status: Status::new(&[ComponentSource::Efmr], endfield::efmr_status, window, cx),
                options: Outbox::default(),
                camera: Outbox::default(),
                motion: Outbox::default(),
                handing: None,
                waiting: false,
                looking: false,
                reloading: false,
            });
            cx.set_global(Shared(efmr.downgrade()));
            efmr
        });
        cx.observe(&efmr, |_, _, cx| cx.notify()).detach();
        efmr
    }

    pub fn show(&mut self, shown: bool, cx: &mut Context<Self>) {
        self.status.update(cx, |status, cx| status.show(shown, cx));
    }

    pub fn read<'a>(&self, cx: &'a App) -> Option<&'a EfmrStatus> {
        self.status.read(cx).value()
    }

    fn change(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut EfmrStatus)) {
        self.status.update(cx, |status, cx| {
            if let Some(mut value) = status.value().cloned() {
                change(&mut value);
                status.publish(value, cx);
            }
        });
    }

    pub fn set_option(&mut self, field: OptionField, value: impl Into<String>, cx: &mut Context<Self>) {
        self.set_options([(field, value.into())], cx);
    }

    /// Several options that only make sense together. A shortcut has to come alone.
    pub fn set_options(&mut self, changes: impl IntoIterator<Item = (OptionField, String)>, cx: &mut Context<Self>) {
        send(self, changes, cx);
    }

    pub fn change_camera<V: Into<CameraValue>>(
        &mut self,
        changes: impl IntoIterator<Item = (CameraField, V)>,
        cx: &mut Context<Self>,
    ) {
        send(self, changes.into_iter().map(|(field, value)| (field, value.into())), cx);
    }

    /// `None` goes back to EFMR's own value.
    pub fn set_motion(&mut self, field: MotionField, value: Option<MotionValue>, cx: &mut Context<Self>) {
        self.set_motions([(field, value)], cx);
    }

    pub fn set_motions(&mut self, changes: impl IntoIterator<Item = (MotionField, Option<MotionValue>)>, cx: &mut Context<Self>) {
        send(self, changes, cx);
    }

    /// Has the running game read the settings of performances and their folder, without the Mods where it can.
    pub fn hand_over_motion(&mut self, after: Duration, cx: &mut Context<Self>) {
        self.handing = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(after).await;
            let answer = task::attempt(efmr::reload_motion).await;
            let _ = this.update(cx, |this, cx| {
                let toast = match answer {
                    Ok(MotionReload::Done) => Toast::new(t!("desktop.efmr.applied")).success(),
                    Ok(MotionReload::Later) => Toast::new(t!("desktop.efmr.motion.savedForLater")).success(),
                    // It takes them over with its Mods, as it does everything else.
                    Ok(MotionReload::WithScripts) => return this.saved(Ok(()), cx),
                    Err(error) => Toast::error(&error),
                };
                toast.key(SAVED).show(cx);
            });
        }));
    }

    /// Writes settings that have a file of their own, and keeps what they are then.
    pub fn write<T: Send + 'static>(
        &mut self,
        work: impl FnOnce() -> Result<T> + Send + 'static,
        keep: impl FnOnce(&mut EfmrStatus, T) + 'static,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let answer = task::attempt(work).await;
            let _ = this.update(cx, |this, cx| {
                let answer = answer.map(|settings| this.change(cx, |status| keep(status, settings)));
                this.saved(answer, cx);
            });
        })
        .detach();
    }

    /// Says why a settings file counts for nothing, with a way to put it right.
    pub fn broken(fault: FileFault, _: &App) -> Notice {
        Notice::new(Tone::Warning, fault.to_string()).action(
            Button::new("open-file", t!("desktop.efmr.file.open")).small().on_click(move |_, _, cx| {
                cx.spawn(async move |cx| {
                    let open = move || desktop::open_path_in_explorer(&efmr::settings_file(fault.file));
                    if let Err(error) = task::attempt(open).await {
                        cx.update(|cx| Toast::error(&error).show(cx));
                    }
                })
                .detach();
            }),
        )
    }

    pub fn set_profile(&mut self, changes: Vec<ProfileChange>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let answer = task::attempt(move || {
                let mut last = None;
                for change in changes {
                    last = Some(endfield::efmr_set_uid(change)?);
                }
                Ok(last)
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                let answer = answer.map(|profile| {
                    if let Some(profile) = profile {
                        this.change(cx, |status| {
                            status.uid = Some(profile.uid);
                            status.names = status.names.is_some().then_some(profile.names);
                        });
                    }
                });
                this.saved(answer, cx);
            });
        })
        .detach();
    }

    /// Something was written elsewhere that a running game has yet to read.
    pub fn written(&mut self, cx: &mut Context<Self>) {
        self.waiting = true;
        self.look(cx);
        cx.notify();
    }

    /// Says how a change went. A running game reads it only on a reload.
    pub fn saved(&mut self, answer: Result<()>, cx: &mut Context<Self>) {
        match answer {
            Ok(()) => {
                Toast::new(t!("settings.efmr.options.saved")).success().key(SAVED).show(cx);
                self.written(cx);
            }
            Err(error) => {
                Toast::error(&error).key(SAVED).show(cx);
                // The controls go back to what is saved.
                self.status.update(cx, |status, cx| status.refresh(cx));
            }
        }
        cx.notify();
    }

    /// Drops the offer to reload once no game is there to do it.
    fn look(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.looking, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                let running = task::attempt(|| Ok(endfield::efmr_is_running())).await.unwrap_or(false);
                let go_on = this.update(cx, |this, cx| {
                    if !running && std::mem::take(&mut this.waiting) {
                        cx.notify();
                    }
                    this.looking = this.waiting;
                    this.looking
                });
                if !go_on.unwrap_or(false) {
                    break;
                }
                cx.background_executor().timer(LOOK).await;
            }
        })
        .detach();
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.reloading, true) {
            return;
        }
        cx.notify();
        cx.spawn(async move |this, cx| {
            let answer = task::attempt(overlay::trigger_reload).await;
            let _ = this.update(cx, |this, cx| {
                this.reloading = false;
                match answer {
                    Ok(reload) => {
                        this.waiting = false;
                        let toast = match &reload {
                            Reload::Channel(report) if report.failures > 0 => {
                                Toast::new(t!("desktop.efmr.appliedWithFailures", count = report.failures)).warning()
                            }
                            Reload::Channel(_) => Toast::new(t!("desktop.efmr.applied")).success(),
                            Reload::Keys | Reload::Arknights(_) | Reload::None => Toast::new(t!("desktop.efmr.keySent")).info(),
                        };
                        toast.key(SAVED).show(cx);
                    }
                    Err(error) => Toast::error(&error).key(SAVED).show(cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The button in the title bar while the running game has not read the last changes.
    pub fn head(this: &Entity<Self>, head: Head, cx: &App) -> Head {
        let state = this.read(cx);
        if !state.waiting && !state.reloading {
            return head;
        }
        let efmr = this.downgrade();
        head.action(
            Button::new("efmr-apply", t!("desktop.efmr.apply"))
                .primary()
                .icon(Lucide::RotateCw)
                .loading(state.reloading)
                .tooltip(t!("desktop.efmr.applyHint"))
                .on_click(move |_, _, cx| {
                    let _ = efmr.update(cx, |efmr, cx| efmr.reload(cx));
                }),
        )
    }
}

impl Sends<OptionField, String> for Efmr {
    type Answer = (NativeOptions, bool);

    fn outbox(&mut self) -> &mut Outbox<OptionField, String> {
        &mut self.options
    }
    fn deliver(&self) -> Delivery<OptionField, String, Self::Answer> {
        Box::new(|changes| {
            // Controller drivers are selected at startup. A reload cannot change them.
            let controllers_only = changes.iter().all(|(field, _)| {
                matches!(field, OptionField::DualSenseEdge | OptionField::SteamController | OptionField::SteamInput)
            });
            Ok((endfield::efmr_set_option(&changes)?, controllers_only))
        })
    }
    fn delivered(&mut self, answer: Result<Self::Answer>, cx: &mut Context<Self>) {
        let (options, controllers_only) = match answer {
            Ok(value) => value,
            Err(error) => return self.saved(Err(error), cx),
        };
        self.change(cx, |status| status.options = Some(options));
        if controllers_only {
            Toast::new(t!("settings.efmr.options.controllersSaved")).success().key(SAVED).show(cx);
            cx.notify();
        } else {
            self.saved(Ok(()), cx);
        }
    }
}

impl Sends<CameraField, CameraValue> for Efmr {
    type Answer = CameraSettings;

    fn outbox(&mut self) -> &mut Outbox<CameraField, CameraValue> {
        &mut self.camera
    }
    fn deliver(&self) -> Delivery<CameraField, CameraValue, CameraSettings> {
        Box::new(|changes| endfield::efmr_set_camera(&changes))
    }
    fn delivered(&mut self, answer: Result<CameraSettings>, cx: &mut Context<Self>) {
        let answer = answer.map(|camera| self.change(cx, |status| status.camera = Some(camera)));
        self.saved(answer, cx);
    }
}

impl Sends<MotionField, Option<MotionValue>> for Efmr {
    type Answer = MotionSettings;

    fn outbox(&mut self) -> &mut Outbox<MotionField, Option<MotionValue>> {
        &mut self.motion
    }
    fn deliver(&self) -> Delivery<MotionField, Option<MotionValue>, MotionSettings> {
        Box::new(|changes| efmr::set_motion(&changes))
    }
    fn delivered(&mut self, answer: Result<MotionSettings>, cx: &mut Context<Self>) {
        match answer {
            Ok(motion) => {
                self.change(cx, |status| status.motion = Some(motion));
                self.hand_over_motion(SETTLES, cx);
            }
            Err(error) => self.saved(Err(error), cx),
        }
    }
}

impl CameraHost for Efmr {
    const TEXTS: &'static [&'static str] = &["settings.efmr.camera"];
    const KEYS: &'static str = "efmr-hotkeys:camera";
    const SCALES_FOV: bool = false;

    fn shared<P: 'static>(window: &mut Window, cx: &mut Context<P>) -> Entity<Self> {
        Self::of(window, cx)
    }
    fn watch(&mut self, shown: bool, cx: &mut Context<Self>) {
        self.show(shown, cx);
    }
    fn bar(this: &Entity<Self>, head: Head, cx: &App) -> Head {
        Self::head(this, head.description(t!("settings.efmr.pages.cameraSummary")), cx)
    }
    fn instead(this: &Entity<Self>, cx: &App) -> Option<AnyElement> {
        unavailable(this, |status| status.camera.is_some(), cx)
    }
    fn camera(&self, cx: &App) -> Option<CameraSettings> {
        self.read(cx)?.camera.clone()
    }
    fn set_camera(&mut self, changes: Vec<(CameraField, CameraValue)>, cx: &mut Context<Self>) {
        send(self, changes, cx);
    }
    fn protected(&self, _: &App) -> String {
        t!("backend.efmr.cameraProtected")
    }
    fn key_name(key: &str) -> String {
        value_name(key)
    }
}

/// What a page of settings shows before there is something to set, or `None` when `draw` can go on.
pub fn unavailable(efmr: &Entity<Efmr>, supported: impl FnOnce(&EfmrStatus) -> bool, cx: &App) -> Option<AnyElement> {
    let status = efmr.read(cx).status.read(cx);
    if let Some(failure) = status.failure().filter(|_| status.value().is_none()) {
        return Some(failure.into_any_element());
    }
    let Some(value) = status.value() else {
        return Some(placeholder().into_any_element());
    };
    if let Some(reason) = &value.unsupported {
        return Some(EmptyState::new(Lucide::MonitorX, reason.clone()).into_any_element());
    }
    if !value.installed {
        let install = Button::new("install", t!("settings.efmr.installAction"))
            .primary()
            .on_click(|_, _, cx| session::open(Route::GameSettings(Some("efmr".into())), cx));
        return Some(
            EmptyState::new(Lucide::Box, t!("settings.efmr.native.notInstalled")).action(install).into_any_element(),
        );
    }
    let update = || {
        Button::new("update", t!("settings.mi.update"))
            .on_click(|_, _, cx| session::open(Route::GameSettings(Some("efmr".into())), cx))
    };
    (!supported(value)).then(|| {
        EmptyState::new(Lucide::CircleArrowUp, t!("settings.efmr.native.unsupported"))
            .action(update())
            .into_any_element()
    })
}

/// Keeps the room of two groups while their values are read.
pub fn placeholder() -> impl IntoElement {
    groups().children((0..2).map(|_| {
        SettingGroup::new("").children((0..3).map(|_| {
            div()
                .h(px(52.))
                .flex()
                .items_center()
                .justify_between()
                .child(Skeleton::new().width(px(220.)))
                .child(Skeleton::new().width(px(38.)).height(px(22.)))
        }))
    }))
}
