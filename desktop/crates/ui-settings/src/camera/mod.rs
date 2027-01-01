//! The free camera of EFMR, SPF and the importers: flying, the lens, and shots between recorded frames or by themselves. A page shows what its runtime
//! has; what else differs is in [`CameraHost`]. Its keys are changed on the page of the keys.

pub mod lens;
mod path;
mod shot;

use qaqr_core::{
    api::endfield::{CameraAction, CameraFeature, CameraField, CameraPad, CameraSettings, CameraValue, PadField},
    i18n,
    view::efmr_keys::pad_value_name,
};
use qaqr_ui::{label::Key, prelude::*};

use self::lens::Lens;
use crate::{
    endfield::efmr::keys::gamepad::Gamepad,
    registry::{Head, SettingsPart, groups},
};

/// The field of view offered when it is first turned on.
const FOV: f64 = 60.;
/// The focus distance offered when it is first fixed, in metres.
const FOCUS: f64 = 5.;
/// What is offered when a limit is first set: metres, and degrees.
const DISTANCE: f64 = 8.;
const TURN: f64 = 90.;

/// A runtime with this camera, by the state its pages share.
pub trait CameraHost: Sized + 'static {
    /// The groups of its texts. The first that has one counts.
    const TEXTS: &'static [&'static str];
    /// The page that changes keys, at its part with the camera.
    const KEYS: &'static str;
    /// The global field of view can also follow the game's own.
    const SCALES_FOV: bool;

    /// The shared state, for a page that is drawn again when it changes.
    fn shared<P: 'static>(window: &mut Window, cx: &mut Context<P>) -> Entity<Self>;
    fn watch(&mut self, shown: bool, cx: &mut Context<Self>);
    /// The title bar, with what the runtime adds to it.
    fn bar(this: &Entity<Self>, head: Head, cx: &App) -> Head;
    /// What the page shows while there is nothing to set.
    fn instead(this: &Entity<Self>, cx: &App) -> Option<AnyElement>;
    /// The input can be kept from the game as a whole or not at all, and never that of a gamepad.
    fn shares_pad(&self, _: &App) -> bool {
        false
    }
    /// What stands above the settings.
    fn above(_: &Entity<Self>, _: &App) -> Vec<AnyElement> {
        Vec::new()
    }
    fn camera(&self, cx: &App) -> Option<CameraSettings>;
    fn set_camera(&mut self, changes: Vec<(CameraField, CameraValue)>, cx: &mut Context<Self>);
    /// Why the settings cannot be changed.
    fn protected(&self, cx: &App) -> String;
    fn key_name(key: &str) -> String;
}

fn known<H: CameraHost>(key: &str) -> Option<String> {
    H::TEXTS.iter().map(|group| format!("{group}.{key}")).find(|key| i18n::exists(key))
}

fn text<H: CameraHost>(key: &str) -> String {
    t!(known::<H>(key).unwrap_or_else(|| format!("{}.{key}", H::TEXTS[0])))
}

fn keys_button<H: CameraHost>() -> Button {
    Button::new("open-keys", t!("settings.efmr.openKeys"))
        .small()
        .icon(Lucide::Keyboard)
        .on_click(|_, _, cx| session::open(Route::GameSettings(Some(H::KEYS.into())), cx))
}

/// How much the background blurs with an aperture, on the scale of the picture.
fn blur_of(aperture: f64) -> f64 {
    (10. - 2.4 * aperture.max(0.5).log2()).clamp(0., 10.)
}

/// Where the global field of view comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum View {
    Game,
    Own,
    /// The game's own by a factor, `120%`.
    Scaled,
}

pub struct CameraPage<H> {
    host: Entity<H>,
    /// Values under a slider while it moves, for the picture of the lens.
    moving: Option<(CameraField, f64)>,
    /// The settings that are rarely touched show.
    more: bool,
}

impl<H: CameraHost> CameraPage<H> {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self { host: H::shared(window, cx), moving: None, more: false }
    }

    fn set(&mut self, field: CameraField, value: impl Into<CameraValue>, cx: &mut Context<Self>) {
        self.moving = None;
        let value = value.into();
        self.host.update(cx, |host, cx| host.set_camera(vec![(field, value)], cx));
        cx.notify();
    }

    /// A number as the picture shows it, also while its slider moves.
    fn number(&self, camera: &CameraSettings, field: CameraField) -> Option<f64> {
        let moving = self.moving.filter(|moving| moving.0 == field).map(|moving| moving.1);
        moving.or_else(|| camera.number(field))
    }

    fn row(field: CameraField) -> SettingRow {
        let hint = known::<H>(&format!("hints.{}", field.name())).filter(|_| field != CameraField::PathLoop);
        SettingRow::new(field.name(), text::<H>(field.name())).when_some(hint, |row, hint| row.description(t!(hint)))
    }

    /// `locked` while the file does not exist.
    fn switch(&self, field: CameraField, camera: &CameraSettings, locked: bool, cx: &mut Context<Self>) -> SettingRow {
        Self::row(field).disabled(locked).control(
            Switch::new(field.name(), camera.is_on(field))
                .disabled(locked)
                .on_change(cx.listener(move |page, on: &bool, _, cx| page.set(field, *on, cx))),
        )
    }

    fn slider(
        &self,
        field: CameraField,
        value: f64,
        [min, max, step]: [f64; 3],
        unit: impl Into<SharedString>,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        div().w(px(280.)).child(
            Slider::new(SharedString::from(format!("{}-value", field.name())), value)
                .range(min, max)
                .step(step)
                .unit(unit)
                .field()
                .disabled(locked)
                .on_change(cx.listener(move |page, value: &f64, _, cx| {
                    page.moving = Some((field, *value));
                    cx.notify();
                }))
                .on_commit(cx.listener(move |page, value: &f64, _, cx| page.set(field, *value, cx))),
        )
    }

    /// A switch, when the runtime has it.
    fn own_switch(&self, field: CameraField, camera: &CameraSettings, cx: &mut Context<Self>) -> Option<SettingRow> {
        camera.get(field).map(|_| self.switch(field, camera, !camera.exists, cx))
    }

    /// A number that starts at `first`, or none at all. `names` are those of the two choices.
    fn or_off(
        &self,
        field: CameraField,
        camera: &CameraSettings,
        (first, range): (f64, [f64; 3]),
        unit: impl Into<SharedString>,
        names: [&str; 2],
        cx: &mut Context<Self>,
    ) -> Option<SettingRow> {
        camera.get(field)?;
        let (value, locked) = (camera.number(field), !camera.exists);
        let choose = cx.listener(move |page, on: &bool, _, cx| {
            page.set(field, if *on { CameraValue::from(first) } else { CameraValue::from("off") }, cx);
        });
        let source = Segmented::new(SharedString::from(format!("{}-source", field.name())), value.is_some())
            .option(false, text::<H>(names[0]))
            .disabled(locked)
            .option(true, text::<H>(names[1]))
            .disabled(locked)
            .on_change(choose);
        let slider = value.map(|value| self.slider(field, value, range, unit, locked, cx));
        Some(Self::row(field).disabled(locked).control(line().children(slider).child(source)))
    }

    /// A number, when the runtime has it.
    fn number_row(
        &self,
        field: CameraField,
        camera: &CameraSettings,
        range: [f64; 3],
        unit: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> Option<SettingRow> {
        let (value, locked) = (camera.number(field)?, !camera.exists);
        Some(Self::row(field).disabled(locked).control(self.slider(field, value, range, unit, locked, cx)))
    }

    /// The camera has the keys and the mouse for itself while it flies. Nothing where there is no choice.
    fn takes_input(&self, camera: &CameraSettings, cx: &App) -> Option<bool> {
        let shares_pad = self.host.read(cx).shares_pad(cx);
        camera.word(CameraField::TakeInput).map(|word| word == "on" || word == "keys" && shares_pad)
    }

    /// What the game does without while the camera flies.
    fn input(&self, camera: &CameraSettings, cx: &mut Context<Self>) -> Option<SettingRow> {
        let shares_pad = self.host.read(cx).shares_pad(cx);
        if !shares_pad {
            return self.choice(CameraField::TakeInput, camera, &[("on", "takeAll"), ("keys", "takeKeys"), ("off", "takeNothing")], cx);
        }
        let (on, locked) = (self.takes_input(camera, cx)?, !camera.exists);
        let set = cx.listener(|page, on: &bool, _, cx| page.set(CameraField::TakeInput, *on, cx));
        let row = Self::row(CameraField::TakeInput).description(text::<H>("hints.takeNoPad")).disabled(locked);
        Some(row.control(Switch::new("take_input", on).disabled(locked).on_change(set)))
    }

    /// One of a few words, when the runtime has the setting. Each has its name in the texts.
    fn choice(
        &self,
        field: CameraField,
        camera: &CameraSettings,
        options: &[(&'static str, &str)],
        cx: &mut Context<Self>,
    ) -> Option<SettingRow> {
        let (word, locked) = (camera.word(field)?.to_owned(), !camera.exists);
        let choices = options.iter().fold(Segmented::new(field.name(), word), |choices, (word, name)| {
            choices.option((*word).to_owned(), text::<H>(name)).disabled(locked)
        });
        let choices = choices.on_change(cx.listener(move |page, word: &String, _, cx| page.set(field, word.as_str(), cx)));
        Some(Self::row(field).disabled(locked).control(choices))
    }

    fn flight(&self, camera: &CameraSettings, cx: &mut Context<Self>) -> SettingGroup {
        let locked = !camera.exists;
        let key = |action| camera.word(CameraField::Action(action)).unwrap_or("off").to_owned();
        let (toggle, hold) = (key(CameraAction::Toggle), key(CameraAction::Hold));
        // A camera that takes a gamepad only on request has a switch for that.
        let takes_pad = camera.get(CameraField::PadOn).is_none() || camera.is_on(CameraField::PadOn);
        let pad_on = takes_pad && camera.is_on(CameraField::PadToggle);
        let stuck = camera.exists && toggle == "off" && !pad_on;
        let mut enabled = self.switch(CameraField::Enabled, camera, false, cx);
        if stuck {
            enabled = enabled.note(Tone::Warning, text::<H>("noSwitch"));
        }
        // How to take off, with the keys as they are.
        let named = |label: String, value: String| {
            div().flex().items_center().gap(px(6.)).text_size(text::SMALL).child(label).child(Key::new(value))
        };
        let mut keys = div().flex().flex_wrap().items_center().gap_x(px(18.)).gap_y(px(8.));
        if toggle != "off" {
            keys = keys.child(named(t!("settings.efmrKeys.camera.toggle"), H::key_name(&toggle)));
        }
        if hold != "off" {
            keys = keys.child(named(t!("settings.efmrKeys.camera.hold"), H::key_name(&hold)));
        }
        if pad_on && let Some(chord) = camera.word(CameraField::Pad(PadField::PadChord)) {
            keys = keys.child(named(t!("desktop.efmr.pad"), pad_value_name(PadField::PadChord, chord)));
        }
        let more = [
            (CameraField::Smooth, [0., 1., 0.05], text::<H>("seconds")),
            (CameraField::Smoothing, [0., 1., 0.05], String::new()),
            (CameraField::WheelZoom, [1.02, 2., 0.02], String::new()),
            (CameraField::TurnSpeed, [10., 360., 5.], "°/s".to_owned()),
            (CameraField::RollSpeed, [5., 180., 5.], "°/s".to_owned()),
        ];
        // The wheel and the mouse are the game's unless they were taken from it.
        let takes = self.takes_input(camera, cx);
        let mouse = takes.unwrap_or(true);
        let more = more.into_iter().filter(|(field, ..)| mouse || *field != CameraField::WheelZoom);
        let mut more: Vec<_> =
            more.filter_map(|(field, range, unit)| self.number_row(field, camera, range, unit, cx)).collect();
        more.extend(camera.number(CameraField::Shake).map(|shake| {
            let field = CameraField::Shake;
            let set = cx.listener(move |page, value: &f64, _, cx| page.set(field, *value / 100., cx));
            let slider = Slider::new("shake-value", shake * 100.).range(0., 100.).step(5.).unit("%").field();
            Self::row(field).disabled(locked).control(div().w(px(280.)).child(slider.disabled(locked).on_commit(set)))
        }));
        more.extend(self.own_switch(CameraField::InvertY, camera, cx));
        let turn = (TURN, [1., 180., 1.]);
        more.extend(self.or_off(CameraField::MaxTurn, camera, turn, "°", ["unlimited", "limited"], cx));
        let distance = (DISTANCE, [1., 100., 0.5]);
        let limits = ["unlimited", "limited"];
        let alone = takes.is_some() && !self.host.read(cx).shares_pad(cx);
        let pad = self.own_switch(CameraField::PadOn, camera, cx);
        let pad = pad.map(|row| if alone { row.description(text::<H>("hints.padAlone")) } else { row });
        SettingGroup::new(text::<H>("groups.flight"))
            .child(enabled)
            .when(camera.exists, |group| {
                group.child(
                    SettingRow::new("keys", t!("desktop.efmr.takeOff")).control(keys.child(keys_button::<H>())),
                )
            })
            .children(self.input(camera, cx))
            .child(self.switch(CameraField::Follow, camera, locked, cx))
            .children(self.number_row(CameraField::MoveSpeed, camera, [0.5, 50., 0.5], text::<H>("metresPerSecond"), cx))
            .children(mouse.then(|| self.number_row(CameraField::MouseTurn, camera, [0.01, 1., 0.01], "°", cx)).flatten())
            .children(self.or_off(CameraField::MaxDistance, camera, distance, text::<H>("metres"), limits, cx))
            .children((takes != Some(true)).then(|| self.own_switch(CameraField::TurnWithGame, camera, cx)).flatten())
            .children(pad)
            .when(!more.is_empty(), |group| {
                let toggle = cx.listener(|page, open: &bool, _, cx| {
                    page.more = *open;
                    cx.notify();
                });
                let shown = self.more.then_some(more).into_iter().flatten();
                group.child(Disclosure::new("more", text::<H>("more")).open(self.more).on_toggle(toggle).children(shown))
            })
    }

    /// The global field of view.
    fn view(&self, camera: &CameraSettings, cx: &mut Context<Self>) -> SettingRow {
        let locked = !camera.exists;
        let own = camera.number(CameraField::Fov);
        let scale = camera.word(CameraField::Fov).and_then(|word| word.strip_suffix('%')?.trim().parse::<f64>().ok());
        let source = match (own, scale) {
            (Some(_), _) => View::Own,
            (None, Some(_)) => View::Scaled,
            (None, None) => View::Game,
        };
        let choose = cx.listener(|page, source: &View, _, cx| {
            let value = match source {
                View::Game => CameraValue::from("off"),
                View::Own => CameraValue::from(FOV),
                View::Scaled => CameraValue::from("120%"),
            };
            page.set(CameraField::Fov, value, cx);
        });
        let scaled = scale.map(|scale| {
            let set = cx.listener(|page, value: &f64, _, cx| {
                page.set(CameraField::Fov, format!("{value:.0}%").as_str(), cx);
            });
            let slider = Slider::new("fov-scale", scale).range(50., 200.).step(5.).unit("%").field();
            div().w(px(280.)).child(slider.disabled(locked).on_commit(set))
        });
        let mut sources = Segmented::new("fov-source", source)
            .option(View::Game, text::<H>("fovGame"))
            .disabled(locked)
            .option(View::Own, text::<H>("fovCustom"))
            .disabled(locked);
        if H::SCALES_FOV {
            sources = sources.option(View::Scaled, text::<H>("fovScale")).disabled(locked);
        }
        Self::row(CameraField::Fov).disabled(locked).control(
            line()
                .children(own.map(|fov| self.slider(CameraField::Fov, fov, [11., 150., 1.], "°", locked, cx)))
                .children(scaled)
                .child(sources.on_change(choose)),
        )
    }

    fn lens(&self, camera: &CameraSettings, cx: &mut Context<Self>) -> SettingGroup {
        let locked = !camera.exists;
        let blurs = camera.has(CameraFeature::Dof);
        let blur = blurs && camera.is_on(CameraField::Dof);
        let far = match self.number(camera, CameraField::DofAperture) {
            Some(aperture) => blur_of(aperture),
            None => self.number(camera, CameraField::DofFar).unwrap_or_default(),
        };
        let picture = Lens {
            fov: self.number(camera, CameraField::Fov),
            blur,
            focus: self.number(camera, CameraField::DofFocus),
            far,
        };
        let mut group = SettingGroup::new(text::<H>("groups.lens"))
            .child(div().py(px(10.)).child(picture))
            .child(self.view(camera, cx));
        let offset = (10., [-60., 60., 1.]);
        group = group.children(self.or_off(CameraField::FovOffset, camera, offset, "°", ["offsetOff", "offsetOn"], cx));
        if !blurs {
            return group;
        }
        group = group.child(self.feature(CameraField::Dof, CameraFeature::Dof, camera, cx));
        if blur {
            let fixed = camera.number(CameraField::DofFocus);
            let choose = cx.listener(|page, fixed: &bool, _, cx| {
                let value = if *fixed { CameraValue::from(FOCUS) } else { CameraValue::from("auto") };
                page.set(CameraField::DofFocus, value, cx);
            });
            let distance = fixed.map(|metres| {
                self.slider(CameraField::DofFocus, metres, [0.5, 200., 0.5], text::<H>("metres"), locked, cx)
            });
            let foreground = camera.get(CameraField::DofForeground).is_some();
            group = group
                .child(
                    Self::row(CameraField::DofFocus).control(
                        line().children(distance).child(
                            Segmented::new("focus-source", fixed.is_some())
                                .option(false, text::<H>("focusAuto"))
                                .option(true, text::<H>("focusFixed"))
                                .on_change(choose),
                        ),
                    ),
                )
                .children(self.number_row(CameraField::DofFar, camera, [0., 10., 0.5], "", cx))
                .children(self.number_row(CameraField::DofAperture, camera, [1., 16., 0.1], "", cx))
                .children(foreground.then(|| self.switch(CameraField::DofForeground, camera, locked, cx)));
        }
        group
    }

    /// The switch of a group that has keys of its own. A key that is taken keeps it from being turned on.
    fn feature(
        &self,
        field: CameraField,
        feature: CameraFeature,
        camera: &CameraSettings,
        cx: &mut Context<Self>,
    ) -> SettingRow {
        let on = camera.is_on(field);
        let blocked = camera.blocked(feature).filter(|_| !on).map(str::to_owned);
        let row = self.switch(field, camera, !camera.exists || blocked.is_some(), cx);
        match blocked {
            Some(reason) => row.note(Tone::Warning, reason),
            None => row,
        }
    }

    /// The key that holds the game still, where the runtime has one.
    fn freeze(camera: &CameraSettings) -> Option<SettingGroup> {
        let key = camera.word(CameraField::Action(CameraAction::Freeze))?;
        let row = SettingRow::new("freeze", text::<H>("freeze")).description(text::<H>("hints.freeze"));
        let row = if key == "off" { row } else { row.control(Key::new(H::key_name(key))) };
        Some(SettingGroup::new("").child(row.control(keys_button::<H>())))
    }

    /// What becomes of the characters while the camera looks at them, where the runtime can do anything about it.
    fn figures(&self, camera: &CameraSettings, cx: &mut Context<Self>) -> Option<SettingGroup> {
        let whole = [("off", "fadeGame"), ("camera", "fadeCamera"), ("on", "fadeNever")];
        let fade = self.choice(CameraField::NoFade, camera, &whole, cx)?;
        let quiet = cx.tokens().fg3;
        let unset = || div().text_color(quiet).child(t!("common.status.unset")).into_any_element();
        // There the shaders can be looked at while the game runs.
        let at_once = self.host.read(cx).shares_pad(cx);
        let fade = if at_once { fade.description(text::<H>("hints.fadeAtOnce")) } else { fade };
        let keys = [CameraAction::FreezePose, CameraAction::Around].into_iter().filter_map(|action| {
            let key = camera.word(CameraField::Action(action))?;
            let row = SettingRow::new(action.name(), text::<H>(&format!("keys.{}", action.name())))
                .description(text::<H>(&format!("hints.{}", action.name())));
            Some(row.control(if key == "off" { unset() } else { Key::new(H::key_name(key)).into_any_element() }))
        });
        let keys: Vec<_> = keys.collect();
        Some(SettingGroup::new(text::<H>("groups.figures")).action(keys_button::<H>()).child(fade).children(keys))
    }

    fn gamepad(camera: &CameraSettings) -> Option<SettingGroup> {
        if camera.get(CameraField::PadOn).is_some() && !camera.is_on(CameraField::PadOn) {
            return None;
        }
        let pad = CameraPad::new(|field| camera.word(CameraField::Pad(field)).map(str::to_owned))?;
        let picture = Gamepad::new(pad).chord(camera.is_on(CameraField::PadToggle));
        Some(
            SettingGroup::new(t!("settings.efmrKeys.sources.cameraPad"))
                .action(keys_button::<H>())
                .child(div().py(px(14.)).child(picture)),
        )
    }
}

/// A value and where it comes from.
fn line() -> Div {
    div().flex().flex_wrap().items_center().justify_end().gap(px(10.))
}

impl<H: CameraHost> SettingsPart for CameraPage<H> {
    fn head(&mut self, head: Head, _: &mut Window, cx: &mut Context<Self>) -> Head {
        H::bar(&self.host, head, cx)
    }

    fn shown(&mut self, shown: bool, _: Option<SharedString>, _: &mut Window, cx: &mut Context<Self>) {
        self.moving = None;
        self.host.update(cx, |host, cx| host.watch(shown, cx));
    }
}

impl<H: CameraHost> Render for CameraPage<H> {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(instead) = H::instead(&self.host, cx) {
            return groups().child(instead);
        }
        let Some(camera) = self.host.read(cx).camera(cx) else {
            return groups();
        };
        let page = groups().children(H::above(&self.host, cx));
        if camera.read_only {
            let reason = self.host.read(cx).protected(cx);
            return page.child(Notice::new(Tone::Warning, reason));
        }
        page.child(self.flight(&camera, cx))
            .child(self.lens(&camera, cx))
            .children(camera.has(CameraFeature::Path).then(|| self.path(&camera, cx)))
            .children(camera.has(CameraFeature::Shot).then(|| self.shot(&camera, cx)))
            .children(self.figures(&camera, cx))
            .children(Self::freeze(&camera))
            .children(Self::gamepad(&camera).filter(|_| camera.exists))
    }
}
