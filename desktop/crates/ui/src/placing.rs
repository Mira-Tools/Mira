//! Where the stage and the dancers of a performance stand, for every runtime that can put them elsewhere. One of them
//! is moved at a time.

use std::{rc::Rc, sync::Arc};

use gpui_kit::{
    App, Context, Div, EventEmitter, IntoElement, ParentElement, Render, Styled, Window, div, prelude::FluentBuilder, px,
};
use qaqr_core::{
    error::{Error, Result},
    t, task,
    view::works::{Placed, Spot},
};

use crate::{
    button::{Button, IconButton},
    icon::Lucide,
    number::Slider,
    select::Select,
    settings::{SettingGroup, SettingRow},
};

/// The whole stage, which dancer 0 stands for.
pub const STAGE: u32 = 0;
const TEXTS: &str = "desktop.efmr.motion.place";

fn text(key: &str) -> String {
    t!(format!("{TEXTS}.{key}"))
}

/// A direction and how far it goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Axis {
    Side,
    Forward,
    Up,
    Turn,
}

impl Axis {
    const ALL: [Self; 4] = [Self::Side, Self::Forward, Self::Up, Self::Turn];
    /// For somebody whom the game keeps on the ground.
    const FLAT: [Self; 3] = [Self::Side, Self::Forward, Self::Turn];

    /// The name of its text.
    const fn name(self) -> &'static str {
        match self {
            Self::Side => "side",
            Self::Forward => "forward",
            Self::Up => "up",
            Self::Turn => "turn",
        }
    }

    fn value(self, spot: &mut Spot) -> &mut f64 {
        match self {
            Self::Side => &mut spot.x,
            Self::Forward => &mut spot.z,
            Self::Up => &mut spot.y,
            Self::Turn => &mut spot.turn,
        }
    }

    const fn most(self) -> f64 {
        match self {
            Self::Side | Self::Forward => Spot::REACH,
            Self::Up => Spot::HEIGHT,
            Self::Turn => 180.,
        }
    }

    fn slider(self, spot: Spot) -> Slider {
        let (mut spot, most) = (spot, self.most());
        let (step, unit) = if self == Self::Turn { (5., "°".to_owned()) } else { (0.05, t!("desktop.efmr.motion.metres")) };
        Slider::new(self.name(), *self.value(&mut spot)).range(-most, most).step(step).unit(unit).marks([0.])
    }
}

/// A line with its name at the left, lower than a row of settings.
fn line(name: String) -> Div {
    div().h(px(40.)).flex().items_center().gap(px(8.)).child(div().w(px(56.)).flex_none().truncate().child(name))
}

/// How the runtime is asked. Each answers with who stands elsewhere then.
#[derive(Clone)]
pub struct PlaceCommands {
    pub put: Arc<dyn Fn(u32, Spot) -> Result<Vec<Placed>> + Send + Sync>,
    pub reset: Arc<dyn Fn(&[u32]) -> Result<Vec<Placed>> + Send + Sync>,
}

/// What came of a move, for the page that holds the state of the runtime.
pub enum PlaceEvent {
    Placed(Vec<Placed>),
    Failed(Error),
}

/// What the page knows of a performance.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Standing {
    /// Who can be put elsewhere beside the stage, with names.
    pub dancers: Vec<(u32, String)>,
    pub places: Vec<Placed>,
    /// One sees it in the game while a slider moves. Otherwise only the place it ends at counts.
    pub live: bool,
}

pub struct PlacePanel {
    commands: PlaceCommands,
    standing: Standing,
    hint: String,
    /// It stands on a page of settings.
    rows: bool,
    /// The page says who is moved, and there is no stage and no height.
    single: bool,
    /// Who the sliders are about.
    dancer: u32,
    /// The place chosen last, until the runtime has it.
    spot: Option<Spot>,
    sending: bool,
}

impl EventEmitter<PlaceEvent> for PlacePanel {}

impl PlacePanel {
    pub fn new(commands: PlaceCommands) -> Self {
        let hint = text("hint");
        Self { commands, standing: Standing::default(), hint, rows: false, single: false, dancer: STAGE, spot: None, sending: false }
    }

    /// Lays it out as rows of settings, with another explanation.
    pub fn rows(mut self, hint: String) -> Self {
        (self.rows, self.hint) = (true, hint);
        self
    }

    /// Only the sliders, for the one dancer it is told of.
    pub fn single(mut self) -> Self {
        self.single = true;
        self
    }

    pub fn show(&mut self, standing: Standing, cx: &mut Context<Self>) {
        if self.standing != standing {
            if let (true, Some((dancer, _))) = (self.single, standing.dancers.first())
                && *dancer != self.dancer
            {
                (self.dancer, self.spot) = (*dancer, None);
            }
            self.standing = standing;
            cx.notify();
        }
    }

    fn place(&self, dancer: u32) -> Option<Spot> {
        self.standing.places.iter().find(|placed| placed.dancer == dancer).map(|placed| placed.spot)
    }

    /// The stage, those who dance, and those who were moved before.
    fn everybody(&self) -> Vec<(u32, String)> {
        let name = |number: u32| match self.standing.dancers.iter().find(|(known, _)| *known == number) {
            _ if number == STAGE => text("stage"),
            Some((_, name)) => name.clone(),
            None => t!(format!("{TEXTS}.dancer"), number = number),
        };
        let moved = self.standing.places.iter().map(|placed| placed.dancer);
        let mut numbers: Vec<u32> = self.standing.dancers.iter().map(|(number, _)| *number).chain(moved).chain([STAGE]).collect();
        numbers.sort_unstable();
        numbers.dedup();
        numbers.into_iter().map(|number| (number, name(number))).collect()
    }

    fn answered(&mut self, answer: Result<Vec<Placed>>, cx: &mut Context<Self>) {
        match answer {
            Ok(places) => {
                self.standing.places = places.clone();
                cx.emit(PlaceEvent::Placed(places));
            }
            Err(error) => {
                self.spot = None;
                cx.emit(PlaceEvent::Failed(error));
            }
        }
        cx.notify();
    }

    /// Takes the newest place to the runtime, which takes one in each frame. What is overtaken on the way is never sent.
    fn put(&mut self, spot: Spot, cx: &mut Context<Self>) {
        self.spot = Some(spot);
        cx.notify();
        if std::mem::replace(&mut self.sending, true) {
            return;
        }
        let put = self.commands.put.clone();
        cx.spawn(async move |this, cx| {
            let mut sent = None;
            loop {
                let next = this.update(cx, |this, _| {
                    let wanted = this.spot.map(|spot| (this.dancer, spot)).filter(|next| sent != Some(*next));
                    if wanted.is_none() {
                        (this.spot, this.sending) = (None, false);
                    }
                    wanted
                });
                let Ok(Some((dancer, spot))) = next else { break };
                sent = Some((dancer, spot));
                let put = put.clone();
                let answer = task::attempt(move || put(dancer, spot)).await;
                let _ = this.update(cx, |this, cx| this.answered(answer, cx));
            }
        })
        .detach();
    }

    fn reset(&mut self, dancers: Vec<u32>, cx: &mut Context<Self>) {
        self.spot = None;
        let reset = self.commands.reset.clone();
        cx.spawn(async move |this, cx| {
            let answer = task::attempt(move || reset(&dancers)).await;
            let _ = this.update(cx, |this, cx| this.answered(answer, cx));
        })
        .detach();
    }

    fn slider(&self, axis: Axis, chosen: u32, spot: Spot, cx: &mut Context<Self>) -> Slider {
        let put = Rc::new(cx.listener(move |panel: &mut Self, value: &f64, _, cx| {
            panel.dancer = chosen;
            let mut next = panel.spot.or_else(|| panel.place(chosen)).unwrap_or_default();
            *axis.value(&mut next) = *value;
            panel.put(next, cx);
        }));
        let moves = put.clone();
        axis.slider(spot)
            .when(self.standing.live, |slider| slider.on_change(move |value: &f64, window, cx| moves(value, window, cx)))
            .on_commit(move |value: &f64, window: &mut Window, cx: &mut App| put(value, window, cx))
    }
}

impl Render for PlacePanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let everybody = self.everybody();
        // Who is chosen can leave with the performance.
        let chosen = if everybody.iter().any(|(number, _)| *number == self.dancer) { self.dancer } else { STAGE };
        let own = self.place(chosen);
        let spot = self.spot.filter(|_| chosen == self.dancer).or(own).unwrap_or_default();
        let fill = || div().flex_1().min_w_0();
        if self.single {
            let sliders = Axis::FLAT.map(|axis| line(text(axis.name())).child(fill().child(self.slider(axis, chosen, spot, cx))));
            return div().flex().flex_col().gap(px(2.)).children(sliders).into_any_element();
        }
        let who = everybody.into_iter().fold(Select::new("dancer", chosen), |who, (number, name)| who.option(number, name));
        let who = who.on_change(cx.listener(|panel, dancer: &u32, _, cx| {
            (panel.dancer, panel.spot) = (*dancer, None);
            cx.notify();
        }));
        let back = IconButton::new("place-back", Lucide::RotateCcw, text("reset"))
            .disabled(own.is_none())
            .on_click(cx.listener(move |panel, _, _, cx| panel.reset(vec![chosen], cx)));
        let mut group = SettingGroup::new(text("title")).description(self.hint.clone());
        let moved: Vec<u32> = self.standing.places.iter().map(|placed| placed.dancer).collect();
        if moved.iter().any(|dancer| *dancer != chosen) {
            let reset = Button::new("all-places", text("resetAll")).small().ghost().icon(Lucide::Undo2);
            group = group.action(reset.on_click(cx.listener(move |panel, _, _, cx| panel.reset(moved.clone(), cx))));
        }
        let sliders = Axis::ALL.map(|axis| (axis, self.slider(axis, chosen, spot, cx)));
        if self.rows {
            let sliders = sliders.map(|(axis, slider)| {
                SettingRow::new(axis.name(), text(axis.name())).control(div().w(px(280.)).child(slider.field()))
            });
            let who = SettingRow::new("who", text("who")).control(back).control(who.width(px(200.)));
            return group.child(who).children(sliders).into_any_element();
        }
        let who = line(text("who")).child(fill().child(who.wide())).child(back);
        let sliders = sliders.map(|(axis, slider)| line(text(axis.name())).child(fill().child(slider)));
        group.child(div().pt(px(6.)).flex().flex_col().gap(px(2.)).child(who).children(sliders)).into_any_element()
    }
}
