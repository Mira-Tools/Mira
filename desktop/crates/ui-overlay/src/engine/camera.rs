//! The free camera, and what of the picture one switches while playing.

use qaqr_core::api::engine::{
    CameraAction, CameraCommand, CameraFeature, CameraField, CameraSettings, CameraState, CameraValue, EngineField,
    EngineSettings, camera_label, key_label,
};
use qaqr_ui::prelude::*;

use super::{Engine, changes_at_once, placeholder, switch, text};
use crate::{
    chrome::{self, BUTTON},
    state::OverlayState,
};

/// Offered when the field of view is first set by hand.
const FOV: f64 = 45.;
const SHOTS: [(&str, &str); 4] = [("off", "shotOff"), ("orbit", "orbit"), ("crane", "crane"), ("truck", "truck")];

pub struct CameraPage {
    state: Entity<OverlayState>,
    engine: Entity<Engine>,
}

fn camera_text(key: &str) -> String {
    let own = format!("desktop.engine.camera.{key}");
    if qaqr_core::i18n::exists(&own) { t!(own) } else { t!(format!("settings.efmr.camera.{key}")) }
}

/// How the camera of the running game is, and whether it can be used.
fn words(camera: &CameraState) -> (String, bool) {
    match camera {
        CameraState { enabled: false, .. } => (text("camera.disabled"), false),
        CameraState { ready: false, .. } => (text("camera.waiting"), false),
        CameraState { on: true, held: true, .. } => (text("camera.held"), true),
        CameraState { on: true, pose: true, .. } => (text("camera.posed"), true),
        CameraState { on: true, beyond: true, .. } => (text("camera.beyond"), true),
        CameraState { on: true, away, .. } => (t!("desktop.engine.camera.flying", away = format!("{away:.1}")), true),
        _ => (text("camera.ready"), true),
    }
}

impl CameraPage {
    pub fn new(state: Entity<OverlayState>, engine: Entity<Engine>, cx: &mut Context<Self>) -> Self {
        cx.observe(&engine, |_, _, cx| cx.notify()).detach();
        Self { state, engine }
    }

    fn command(&self, command: CameraCommand) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let engine = self.engine.clone();
        move |_, window, cx| engine.update(cx, |engine, cx| engine.fly(command, window, cx))
    }

    fn set<T: 'static, V: Into<CameraValue>>(
        &self,
        field: CameraField,
        value: impl Fn(&T) -> V + 'static,
    ) -> impl Fn(&T, &mut Window, &mut App) + 'static {
        let engine = self.engine.clone();
        move |chosen, window, cx| {
            let value = value(chosen);
            engine.update(cx, |engine, cx| engine.set_camera(field, value, window, cx));
        }
    }

    fn camera_switch(&self, field: CameraField, camera: &CameraSettings) -> SettingRow {
        SettingRow::new(field.name(), camera_text(field.name())).control(
            Switch::new(field.name(), camera.is_on(field)).disabled(camera.read_only).on_change(self.set(field, |on: &bool| *on)),
        )
    }

    fn slider(&self, field: CameraField, value: f64, [min, max, step]: [f64; 3], unit: String, camera: &CameraSettings) -> Slider {
        Slider::new(SharedString::from(format!("{}-value", field.name())), value)
            .range(min, max)
            .step(step)
            .unit(unit)
            .disabled(camera.read_only)
            .on_commit(self.set(field, |value: &f64| *value))
    }

    /// Taking off and landing, with why it cannot be done now.
    fn flight(&self, camera: &CameraSettings, live: Option<&CameraState>, tokens: &Tokens, cx: &App) -> SettingGroup {
        let [turns, poses] = ["camera_around", "freeze_pose"].map(|word| self.engine.read(cx).can(word));
        let group = SettingGroup::new("");
        if camera.read_only {
            return group.child(Notice::new(Tone::Warning, text("camera.cameraProtected")));
        }
        if !camera.is_on(CameraField::Enabled) {
            let engine = self.engine.clone();
            return group.child(Notice::new(Tone::Info, text("overlay.cameraOff")).action(
                Button::new("turn-on", t!("common.actions.enable")).small().on_click(move |_, window, cx| {
                    engine.update(cx, |engine, cx| engine.set_camera(CameraField::Enabled, true, window, cx));
                }),
            ));
        }
        let key = |action| {
            let key = camera.word(CameraField::Action(action)).filter(|key| *key != "off").map(key_label)?;
            Some(format!("{key} {}", camera_label(action)))
        };
        let none = CameraState::default();
        let now = live.unwrap_or(&none);
        // Without an answer of the game the note above says why.
        let (words, ready) = live.map(words).unzip();
        let ready = ready.unwrap_or_default();
        let (label, symbol, command) = match now.on {
            true => (text("camera.land"), Lucide::Undo2, CameraCommand::Off),
            false => (text("camera.takeOff"), Lucide::Camera, CameraCommand::On),
        };
        let main = Button::new("take-off", label)
            .when(!now.on, Button::primary)
            .icon(symbol)
            .large()
            .disabled(!ready)
            .on_click(self.command(command));
        let hold = IconButton::new(
            "hold",
            if now.held { Lucide::Play } else { Lucide::Pause },
            if now.held { text("overlay.release") } else { camera_label(CameraAction::Hold) },
        )
        .size(BUTTON)
        .filled()
        .active(now.held)
        .disabled(!now.on)
        .on_click(self.command(if now.held { CameraCommand::Resume } else { CameraCommand::Hold }));
        let reset = IconButton::new("reset", Lucide::RotateCcw, camera_label(CameraAction::Reset))
            .size(BUTTON)
            .filled()
            .disabled(!now.on)
            .on_click(self.command(CameraCommand::Reset));
        let around = IconButton::new("around", Lucide::Orbit, camera_label(CameraAction::Around))
            .size(BUTTON)
            .filled()
            .disabled(!now.on)
            .on_click(self.command(CameraCommand::Around));
        let pose = IconButton::new(
            "pose",
            Lucide::PersonStanding,
            if now.pose { text("overlay.releasePose") } else { camera_label(CameraAction::FreezePose) },
        )
        .size(BUTTON)
        .filled()
        .active(now.pose)
        .disabled(!now.on)
        .on_click(self.command(CameraCommand::Pose(!now.pose)));
        let keys: Vec<String> = [CameraAction::Toggle, CameraAction::Hold].into_iter().filter_map(key).collect();
        group.child(
            div()
                .py(px(10.))
                .flex()
                .flex_col()
                .gap(px(10.))
                .children(words.map(|words| div().text_color(if ready { tokens.fg } else { tokens.fg2 }).child(words)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().flex_1().child(main.wide()))
                        .child(hold)
                        .children(poses.then_some(pose))
                        .children(turns.then_some(around))
                        .child(reset),
                )
                .when(!keys.is_empty(), |place| {
                    place.child(div().text_size(text::SMALL).text_color(tokens.fg3).child(keys.join(" · ")))
                }),
        )
    }

    /// Recording places and flying through them.
    fn path(&self, camera: &CameraSettings, live: Option<&CameraState>) -> SettingGroup {
        let on = camera.is_on(CameraField::Path);
        let blocked = camera.blocked(CameraFeature::Path).filter(|_| !on).map(str::to_owned);
        let switch = self.camera_switch(CameraField::Path, camera);
        let switch = match blocked {
            Some(reason) => switch.note(Tone::Warning, reason),
            None => switch,
        };
        let group = SettingGroup::new(text("overlay.frames")).child(switch);
        if !on {
            return group;
        }
        let none = CameraState::default();
        let now = live.unwrap_or(&none);
        let button = |id: &'static str, symbol: Lucide, label: String, command: CameraCommand, enabled: bool| {
            IconButton::new(id, symbol, label).size(BUTTON).filled().disabled(!enabled).on_click(self.command(command))
        };
        // The same command begins the flight and ends it.
        let (symbol, label) = if now.playing { (Lucide::Square, "motion.stop") } else { (Lucide::Play, "motion.play") };
        let can_play = now.on && (now.playing || now.keyframes > 1);
        let record = SettingRow::new("frames", t!("desktop.engine.camera.keyframes", count = now.keyframes))
            .description(text("overlay.framesHint"))
            .control(
                Button::new("path-add", camera_label(CameraAction::PathAdd))
                    .icon(Lucide::Plus)
                    .disabled(!now.on)
                    .on_click(self.command(CameraCommand::AddKeyframe)),
            )
            .control(button("path-play", symbol, text(label), CameraCommand::PlayKeyframes, can_play))
            .control(button("path-save", Lucide::Save, text("overlay.save"), CameraCommand::SaveKeyframes, now.keyframes > 0))
            .control(button("path-load", Lucide::FolderOpen, text("overlay.load"), CameraCommand::LoadKeyframes, now.on))
            .control(button(
                "path-clear",
                Lucide::Trash,
                camera_label(CameraAction::PathClear),
                CameraCommand::ClearKeyframes,
                now.keyframes > 0,
            ));
        let seconds = camera.number(CameraField::PathSegment).map(|seconds| {
            SettingRow::new("segment", camera_text("path_segment")).stacked().control(self.slider(
                CameraField::PathSegment,
                seconds,
                [0.2, 20., 0.1],
                camera_text("seconds"),
                camera,
            ))
        });
        group.child(record).children(seconds).child(self.camera_switch(CameraField::PathLoop, camera))
    }

    /// A move of the camera by itself.
    fn shot(&self, camera: &CameraSettings, live: Option<&CameraState>) -> SettingGroup {
        let chosen = camera.word(CameraField::Shot).unwrap_or("off").to_owned();
        let choices = SHOTS.into_iter().fold(Segmented::new("shot", chosen.clone()), |choices, (word, name)| {
            choices.option(word.to_owned(), camera_text(name))
        });
        let choices = choices.on_change(self.set(CameraField::Shot, |word: &String| CameraValue::from(word.as_str())));
        let group = SettingGroup::new(camera_text("groups.shot"))
            .child(SettingRow::new("shot-row", camera_text("shot")).description(text("overlay.shotHint")).stacked().control(choices));
        if chosen == "off" {
            return group;
        }
        let orbits = chosen == "orbit";
        let range = if orbits { [-90., 90., 1.] } else { [-3., 3., 0.1] };
        let unit = if orbits { "°/s".to_owned() } else { camera_text("metresPerSecond") };
        let speed = camera.number(CameraField::ShotSpeed).map(|speed| {
            SettingRow::new("shot-speed", camera_text("shot_speed"))
                .stacked()
                .control(self.slider(CameraField::ShotSpeed, speed, range, unit, camera))
        });
        let can = live.is_some_and(|camera| camera.on);
        let start = Button::new("shoot", camera_label(CameraAction::Shot))
            .icon(Lucide::Video)
            .disabled(!can)
            .on_click(self.command(CameraCommand::Shot));
        group.children(speed).child(SettingRow::new("shoot-row", "").control(start))
    }

    fn lens(&self, camera: &CameraSettings) -> SettingGroup {
        let own = camera.number(CameraField::Fov);
        let source = Segmented::new("fov-source", own.is_some())
            .option(false, camera_text("fovGame"))
            .disabled(camera.read_only)
            .option(true, camera_text("fovCustom"))
            .disabled(camera.read_only)
            .on_change(self.set(CameraField::Fov, |own: &bool| if *own { CameraValue::from(FOV) } else { "off".into() }));
        let slider = own.map(|fov| {
            div().pb(px(8.)).child(self.slider(CameraField::Fov, fov, [10., 120., 1.], "°".into(), camera))
        });
        SettingGroup::new(camera_text("groups.lens"))
            .child(SettingRow::new("fov", camera_text("fov")).control(source).children(slider))
    }

    /// Only where the game takes them without a new start.
    fn picture(&self, settings: &EngineSettings) -> SettingGroup {
        let fields = [EngineField::HideUid, EngineField::HideOutlines, EngineField::CharacterLights];
        SettingGroup::new(text("pages.view")).children(fields.map(|field| switch(&self.engine, field, "view", settings)))
    }
}

impl Render for CameraPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = cx.tokens().clone();
        let engine = self.engine.read(cx);
        let (settings, camera) = (engine.settings.clone(), engine.lens.clone());
        let (live, notice) = (engine.camera.clone().filter(|_| engine.can("camera")), engine.notice("camera"));
        let body = match (settings, camera) {
            (Some(settings), Some(camera)) => {
                let is_usable = !camera.read_only && camera.is_on(CameraField::Enabled);
                div()
                    .flex()
                    .flex_col()
                    .gap(px(18.))
                    .children(notice)
                    .child(self.flight(&camera, live.as_ref(), &tokens, cx))
                    .when(is_usable, |page| {
                        page.child(self.path(&camera, live.as_ref())).child(self.shot(&camera, live.as_ref()))
                    })
                    .when(is_usable, |page| page.child(self.lens(&camera)))
                    .when(changes_at_once(&settings), |page| page.child(self.picture(&settings)))
                    .into_any_element()
            }
            _ => placeholder(),
        };
        chrome::page("engine-camera", Lucide::Camera, text("pages.camera"), body, &self.state, cx)
    }
}
