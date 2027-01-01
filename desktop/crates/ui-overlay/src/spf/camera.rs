//! The free camera and the picture of the game.

use qaqr_core::api::spf::{
    CameraAction, CameraFeature, CameraField, CameraMode, CameraSettings, CameraState, SpfField, SpfFile, SpfSettings, SpfValue,
    ViewCommand, ViewState, camera_label, key_label,
};
use qaqr_ui::prelude::*;

use super::{Spf, placeholder, switch, text};
use crate::{
    chrome::{self, BUTTON},
    state::OverlayState,
};

/// Offered when the field of view and the focus are first set by hand.
const FOV: f64 = 60.;
const FOCUS: f64 = 5.;
/// Places a flight can be kept in.
const PLACES: u32 = 5;

pub struct CameraPage {
    state: Entity<OverlayState>,
    spf: Entity<Spf>,
    place: u32,
    /// The rarely used effects show.
    more: bool,
}

fn camera_text(key: &str) -> String {
    let own = format!("desktop.spf.camera.{key}");
    if qaqr_core::i18n::exists(&own) { t!(own) } else { t!(format!("settings.efmr.camera.{key}")) }
}

impl CameraPage {
    pub fn new(state: Entity<OverlayState>, spf: Entity<Spf>, cx: &mut Context<Self>) -> Self {
        cx.observe(&spf, |_, _, cx| cx.notify()).detach();
        Self { state, spf, place: 1, more: false }
    }

    /// Sends a command of the view with a click.
    fn command(&self, command: ViewCommand) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let spf = self.spf.clone();
        move |_, window, cx| spf.update(cx, |spf, cx| spf.view(command.clone(), window, cx))
    }

    fn set<T: 'static, V: Into<qaqr_core::api::spf::CameraValue>>(
        &self,
        field: CameraField,
        value: impl Fn(&T) -> V + 'static,
    ) -> impl Fn(&T, &mut Window, &mut App) + 'static {
        let spf = self.spf.clone();
        move |chosen, window, cx| {
            let value = value(chosen);
            spf.update(cx, |spf, cx| spf.set_camera(field, value, window, cx));
        }
    }

    fn camera_switch(&self, field: CameraField, camera: &CameraSettings) -> SettingRow {
        SettingRow::new(field.name(), camera_text(field.name())).control(
            Switch::new(field.name(), camera.is_on(field)).disabled(camera.read_only).on_change(self.set(field, |on: &bool| *on)),
        )
    }

    /// Taking off and landing, with why it cannot be done now.
    fn flight(&self, camera: &CameraSettings, live: Option<&ViewState>, tokens: &Tokens) -> SettingGroup {
        let group = SettingGroup::new(text("pages.camera"));
        if camera.read_only {
            return group.child(Notice::new(Tone::Warning, text("camera.cameraProtected")));
        }
        if !camera.is_on(CameraField::Enabled) {
            let spf = self.spf.clone();
            return group.child(Notice::new(Tone::Info, text("camera.blocked.disabled")).action(
                Button::new("turn-on", t!("common.actions.enable")).small().on_click(move |_, window, cx| {
                    spf.update(cx, |spf, cx| spf.set_camera(CameraField::Enabled, true, window, cx));
                }),
            ));
        }
        let key = |action| camera.word(CameraField::Action(action)).filter(|key| *key != "off").map(key_label);
        let none = CameraState::default();
        let now = live.map_or(&none, |view| &view.camera);
        // Without an answer of the game the note above says why.
        let words = live.map(|_| match now.mode {
            CameraMode::Held => text("camera.held"),
            _ if now.on => text("camera.flying"),
            _ if now.available => text("camera.ready"),
            _ => text(&format!("camera.blocked.{}", now.blocked.name())),
        });
        let ready = live.is_some() && (now.on || now.available);
        let (label, symbol, command) = match now.on {
            true => (text("camera.land"), Lucide::Undo2, ViewCommand::CameraOff),
            false => (text("camera.takeOff"), Lucide::Camera, ViewCommand::CameraOn),
        };
        let main = Button::new("take-off", label)
            .when(!now.on, Button::primary)
            .icon(symbol)
            .large()
            .disabled(!ready)
            .on_click(self.command(command));
        let held = now.mode == CameraMode::Held;
        let hold = IconButton::new(
            "hold",
            if held { Lucide::Play } else { Lucide::Pause },
            if held { t!("desktop.overlay.spf.release") } else { camera_label(CameraAction::Hold) },
        )
        .size(BUTTON)
        .filled()
        .active(held)
        .disabled(!now.on)
        .on_click(self.command(if held { ViewCommand::Release } else { ViewCommand::Hold }));
        let reset = IconButton::new("reset", Lucide::RotateCcw, camera_label(CameraAction::Reset))
            .size(BUTTON)
            .filled()
            .disabled(!now.on)
            .on_click(self.command(ViewCommand::ResetCamera));
        let keys: Vec<String> = [
            key(CameraAction::Toggle).map(|key| format!("{key} {}", camera_label(CameraAction::Toggle))),
            key(CameraAction::Hold).map(|key| format!("{key} {}", camera_label(CameraAction::Hold))),
        ]
        .into_iter()
        .flatten()
        .collect();
        group.child(
            div()
                .py(px(10.))
                .flex()
                .flex_col()
                .gap(px(10.))
                .children(words.map(|words| div().text_color(if ready { tokens.fg } else { tokens.fg2 }).child(words)))
                .child(div().flex().items_center().gap(px(8.)).child(div().flex_1().child(main.wide())).child(hold).child(reset))
                .when(!keys.is_empty(), |place| {
                    place.child(div().text_size(text::SMALL).text_color(tokens.fg3).child(keys.join(" · ")))
                }),
        )
    }

    /// Recording places and flying through them.
    fn path(&self, camera: &CameraSettings, live: Option<&ViewState>, cx: &mut Context<Self>) -> SettingGroup {
        let on = camera.is_on(CameraField::Path);
        let blocked = camera.blocked(CameraFeature::Path).filter(|_| !on).map(str::to_owned);
        let switch = self.camera_switch(CameraField::Path, camera);
        let switch = match blocked {
            Some(reason) => switch.note(Tone::Warning, reason),
            None => switch,
        };
        let group = SettingGroup::new(camera_text("groups.path")).child(switch);
        if !on {
            return group;
        }
        let none = CameraState::default();
        let now = live.map_or(&none, |view| &view.camera);
        let flies = now.on;
        let button = |id: &'static str, symbol: Lucide, label: String, command: ViewCommand, enabled: bool| {
            IconButton::new(id, symbol, label).size(BUTTON).filled().disabled(!enabled).on_click(self.command(command))
        };
        let play = match now.playing {
            true => button("path-stop", Lucide::Square, text("motion.stop"), ViewCommand::StopKeyframes, true),
            false => button("path-play", Lucide::Play, text("motion.play"), ViewCommand::PlayKeyframes, flies && now.keyframes > 1),
        };
        let count = t!("desktop.spf.camera.keyframes", count = now.keyframes);
        let record = SettingRow::new("frames", count)
            .description(t!("desktop.overlay.spf.framesHint"))
            .control(
                Button::new("path-add", camera_label(CameraAction::PathAdd))
                    .icon(Lucide::Plus)
                    .disabled(!flies)
                    .on_click(self.command(ViewCommand::AddKeyframe)),
            )
            .control(play)
            .control(button(
                "path-clear",
                Lucide::Trash,
                camera_label(CameraAction::PathClear),
                ViewCommand::ClearKeyframes,
                now.keyframes > 0,
            ));
        let place = self.place;
        let places = (1..=PLACES)
            .fold(Select::new("path-place", place).width(px(96.)), |places, place| {
                places.option(place, t!("desktop.overlay.spf.place", number = place))
            })
            .on_change(cx.listener(|this, place: &u32, _, cx| {
                this.place = *place;
                cx.notify();
            }));
        let keep = SettingRow::new("keep", t!("desktop.overlay.spf.flights"))
            .control(places)
            .control(button("path-save", Lucide::Save, t!("common.actions.save"), ViewCommand::SaveKeyframes(place), now.keyframes > 0))
            .control(button("path-load", Lucide::FolderOpen, t!("desktop.overlay.spf.load"), ViewCommand::LoadKeyframes(place), flies));
        let seconds = camera.number(CameraField::PathSegment).map(|seconds| {
            SettingRow::new("segment", camera_text("path_segment")).stacked().control(
                Slider::new("segment-value", seconds)
                    .range(0.2, 20.)
                    .step(0.1)
                    .unit(camera_text("seconds"))
                    .on_commit(self.set(CameraField::PathSegment, |value: &f64| *value)),
            )
        });
        group.child(record).child(keep).children(seconds).child(self.camera_switch(CameraField::PathLoop, camera))
    }

    fn lens(&self, camera: &CameraSettings) -> SettingGroup {
        let locked = camera.read_only;
        let own = camera.number(CameraField::Fov);
        let source = Segmented::new("fov-source", own.is_some())
            .option(false, camera_text("fovGame"))
            .disabled(locked)
            .option(true, camera_text("fovCustom"))
            .disabled(locked)
            .on_change(self.set(CameraField::Fov, |own: &bool| {
                if *own { qaqr_core::api::spf::CameraValue::from(FOV) } else { "off".into() }
            }));
        let slider = |field: CameraField, value: f64, [min, max, step]: [f64; 3], unit: String| {
            Slider::new(SharedString::from(format!("{}-value", field.name())), value)
                .range(min, max)
                .step(step)
                .unit(unit)
                .disabled(locked)
                .on_commit(self.set(field, |value: &f64| *value))
        };
        let mut group = SettingGroup::new(camera_text("groups.lens"))
            .child(
                SettingRow::new("fov", camera_text("fov"))
                    .disabled(locked)
                    .control(source)
                    .children(own.map(|fov| div().pb(px(8.)).child(slider(CameraField::Fov, fov, [11., 150., 1.], "°".into())))),
            )
            .child(self.camera_switch(CameraField::Dof, camera));
        if !camera.is_on(CameraField::Dof) {
            return group;
        }
        let fixed = camera.number(CameraField::DofFocus);
        let focus = Segmented::new("focus-source", fixed.is_some())
            .option(false, camera_text("focusAuto"))
            .option(true, camera_text("focusFixed"))
            .on_change(self.set(CameraField::DofFocus, |fixed: &bool| {
                if *fixed { qaqr_core::api::spf::CameraValue::from(FOCUS) } else { "auto".into() }
            }));
        group = group
            .child(SettingRow::new("focus", camera_text("dof_focus")).control(focus).children(fixed.map(|metres| {
                div().pb(px(8.)).child(slider(CameraField::DofFocus, metres, [0.5, 50., 0.1], camera_text("metres")))
            })));
        let aperture = camera.number(CameraField::DofAperture).map(|aperture| {
            SettingRow::new("aperture", camera_text("dof_aperture"))
                .description(text("camera.hints.dof_aperture"))
                .stacked()
                .control(slider(CameraField::DofAperture, aperture, [1., 16., 0.1], String::new()))
        });
        group.children(aperture).child(self.camera_switch(CameraField::DofForeground, camera))
    }

    /// What the screen shows beside the world.
    fn screen(&self, settings: &SpfSettings, live: Option<&ViewState>) -> SettingGroup {
        let hud = live.map(|view| view.hud);
        let spf = self.spf.clone();
        let interface = SettingRow::new("hud", text("picture.hide_key"))
            .description(t!("desktop.overlay.spf.hudHint"))
            .disabled(hud.is_none_or(|hud| !hud.available))
            .control(
                Switch::new("hud", hud.is_some_and(|hud| hud.hidden)).disabled(hud.is_none_or(|hud| !hud.available)).on_change(
                    move |on: &bool, window, cx| spf.update(cx, |spf, cx| spf.view(ViewCommand::HideHud(*on), window, cx)),
                ),
            );
        // SPF holds the world still only for a flight outside of a fight.
        let frozen = live.is_some_and(|view| view.freeze);
        let can_freeze = live.is_some_and(|view| view.freeze || view.camera.on && !view.scene.fight);
        let spf = self.spf.clone();
        let freeze = SettingRow::new("freeze", text("camera.freeze"))
            .description(t!("desktop.overlay.spf.freezeHint"))
            .disabled(!can_freeze)
            .control(Switch::new("freeze", frozen).disabled(!can_freeze).on_change(move |on: &bool, window, cx| {
                spf.update(cx, |spf, cx| spf.view(ViewCommand::Freeze(*on), window, cx));
            }));
        let own = |field: SpfField| switch(&self.spf, field, text(&format!("picture.{}", field.key())), settings);
        SettingGroup::new(text("picture.interface"))
            .child(interface)
            .child(freeze)
            .child(own(SpfField::KeepDialogue))
            .child(own(SpfField::HideDamage))
            .child(own(SpfField::HideUid))
    }

    /// The effects that are switched most, as what the player sees of them.
    fn picture(&self, settings: &SpfSettings, cx: &mut Context<Self>) -> SettingGroup {
        let locked = settings.protected(SpfFile::View).is_some();
        let own = |field: SpfField| switch(&self.spf, field, text(&format!("picture.{}", field.key())), settings);
        let worded = |field: SpfField, [on, off]: [&'static str; 2]| {
            let spf = self.spf.clone();
            SettingRow::new(field.key(), text(&format!("picture.{}", field.key()))).disabled(locked).control(
                Switch::new(field.key(), settings.word(field) == on).disabled(locked).on_change(
                    move |is_on: &bool, window, cx| {
                        let word = if *is_on { on } else { off };
                        spf.update(cx, |spf, cx| spf.set(field, SpfValue::from(word), window, cx));
                    },
                ),
            )
        };
        let toggle = cx.listener(|this, open: &bool, _, cx| {
            this.more = *open;
            cx.notify();
        });
        let more = [SpfField::Aberration, SpfField::Vignette, SpfField::Grain, SpfField::Bloom];
        SettingGroup::new(text("picture.effects"))
            .child(own(SpfField::KeepClose))
            .child(own(SpfField::NearClip))
            .child(worded(SpfField::Lod0, ["characters", "off"]))
            .child(worded(SpfField::MotionBlur, ["game", "off"]))
            .child(
                Disclosure::new("more", t!("desktop.overlay.spf.moreEffects"))
                    .open(self.more)
                    .on_toggle(toggle)
                    .children(self.more.then(|| more.map(|field| worded(field, ["game", "off"]))).into_iter().flatten()),
            )
    }
}

impl Render for CameraPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = cx.tokens().clone();
        let spf = self.spf.read(cx);
        let (settings, camera) = (spf.settings.clone(), spf.camera.clone());
        let (live, notice) = (spf.view.clone().filter(|_| spf.can("view")), spf.notice("view"));
        let body = match (settings, camera) {
            (Some(settings), Some(camera)) => {
                let is_usable = !camera.read_only && camera.is_on(CameraField::Enabled);
                div()
                    .flex()
                    .flex_col()
                    .gap(px(18.))
                    .children(notice)
                    .child(self.flight(&camera, live.as_ref(), &tokens))
                    .when(is_usable, |page| page.child(self.path(&camera, live.as_ref(), cx)))
                    .when(!camera.read_only, |page| page.child(self.lens(&camera)))
                    .child(self.screen(&settings, live.as_ref()))
                    .child(self.picture(&settings, cx))
                    .into_any_element()
            }
            _ => placeholder(),
        };
        chrome::page("spf-camera", Lucide::Camera, t!("desktop.overlay.spf.cameraTitle"), body, &self.state, cx)
    }
}
