//! Where the stage and each dancer stand, for the page of performances.

use qaqr_core::api::efmr::{self, Heard, Motion, MotionCommand, Spot};
use qaqr_ui::prelude::*;

use super::{motion::MotionPage, said, text};
use crate::say;

/// The whole stage, which dancer 0 stands for.
pub const STAGE: u32 = 0;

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

    /// The name of its text below `desktop.efmr.motion.place`.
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
        let (step, unit) = if self == Self::Turn { (5., "°".to_owned()) } else { (0.05, text("motion.metres")) };
        Slider::new(self.name(), *self.value(&mut spot)).range(-most, most).step(step).unit(unit).marks([0.])
    }
}

/// A line with its name at the left, lower than a row of settings.
fn line(name: String) -> Div {
    div().h(px(40.)).flex().items_center().gap(px(8.)).child(div().w(px(56.)).flex_none().truncate().child(name))
}

/// Places on their way to the game, which takes one in each frame.
#[derive(Default)]
pub struct Moving {
    /// Who the sliders are about.
    pub dancer: u32,
    /// The last one chosen, until the game has it.
    spot: Option<Spot>,
    sending: bool,
}

impl MotionPage {
    fn spot(&self) -> Spot {
        let known = || said(&self.motion).map(|motion| motion.place(self.moving.dancer)).unwrap_or_default();
        self.moving.spot.unwrap_or_else(known)
    }

    /// Takes the newest place to the game. What is overtaken on the way is never sent.
    fn put(&mut self, spot: Spot, window: &mut Window, cx: &mut Context<Self>) {
        self.moving.spot = Some(spot);
        self.revision += 1;
        cx.notify();
        if std::mem::replace(&mut self.moving.sending, true) {
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            let mut sent = None;
            loop {
                let next = this.update(cx, |this, _| {
                    let wanted = this.moving.spot.map(|spot| (this.moving.dancer, spot)).filter(|next| sent != Some(*next));
                    if wanted.is_none() {
                        (this.moving.spot, this.moving.sending) = (None, false);
                    }
                    wanted
                });
                let Ok(Some((dancer, spot))) = next else { break };
                sent = Some((dancer, spot));
                let answer = qaqr_core::task::attempt(move || efmr::place(dancer, spot)).await;
                let _ = this.update_in(cx, |this, window, cx| {
                    this.revision += 1;
                    match answer {
                        Ok(motion) => this.motion = Some(Heard::Said(motion)),
                        Err(error) => {
                            this.moving.spot = None;
                            say::failed(&error, window, cx);
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn choose_dancer(&mut self, dancer: u32, cx: &mut Context<Self>) {
        self.moving.dancer = dancer;
        self.moving.spot = None;
        cx.notify();
    }

    /// Who can be put elsewhere: the stage, those who dance, and those who were moved before.
    fn dancers(motion: &Motion) -> Vec<(u32, String)> {
        let moved = motion.places.iter().flatten().map(|placed| placed.dancer);
        let mut numbers: Vec<u32> = motion.cast.iter().map(|dancer| dancer.number).chain(moved).chain([STAGE]).collect();
        numbers.sort_unstable();
        numbers.dedup();
        let name = |number: u32| {
            if number == STAGE {
                return text("motion.place.stage");
            }
            let who = t!("desktop.efmr.motion.place.dancer", number = number);
            let dancer = motion.cast.iter().find(|dancer| dancer.number == number);
            let Some(known) = dancer.and_then(|dancer| efmr::character_name(&dancer.name)) else { return who };
            let stand_in = dancer.filter(|dancer| dancer.stand_in).map(|_| text("motion.place.standIn"));
            [who, known.to_owned()].into_iter().chain(stand_in).collect::<Vec<_>>().join(" · ")
        };
        numbers.into_iter().map(|number| (number, name(number))).collect()
    }

    /// Nothing for an EFMR that puts nobody anywhere.
    pub(super) fn stage(&self, motion: &Motion, cx: &mut Context<Self>) -> Option<SettingGroup> {
        let places = motion.places.as_ref()?;
        let dancers = Self::dancers(motion);
        // Who is chosen can leave with the performance.
        let dancer = self.moving.dancer;
        let chosen = if dancers.iter().any(|(number, _)| *number == dancer) { dancer } else { STAGE };
        let who = dancers.iter().cloned().fold(Select::new("dancer", chosen).wide(), |who, (number, name)| who.option(number, name));
        let who = who.on_change(cx.listener(|page, dancer: &u32, _, cx| page.choose_dancer(*dancer, cx)));
        let is_moved = places.iter().any(|placed| placed.dancer == chosen);
        let back = IconButton::new("place-back", Lucide::RotateCcw, text("motion.place.reset")).disabled(!is_moved).on_click(cx.listener(
            move |page, _, window, cx| {
                page.moving.spot = None;
                page.send(move || efmr::play(MotionCommand::ResetPlace(chosen)), window, cx);
            },
        ));
        let spot = if chosen == dancer { self.spot() } else { motion.place(chosen) };
        let axes = Axis::ALL.map(|axis| {
            let put = cx.listener(move |page: &mut Self, value: &f64, window, cx| {
                page.moving.dancer = chosen;
                let mut next = page.spot();
                *axis.value(&mut next) = *value;
                page.put(next, window, cx);
            });
            let put = std::rc::Rc::new(put);
            let (moves, ends) = (put.clone(), put);
            let slider = axis
                .slider(spot)
                .on_change(move |value: &f64, window, cx| moves(value, window, cx))
                .on_commit(move |value: &f64, window, cx| ends(value, window, cx));
            line(text(&format!("motion.place.{}", axis.name()))).child(div().flex_1().min_w_0().child(slider))
        });
        let mut group = SettingGroup::new(text("motion.place.title")).description(text("motion.place.hint"));
        if places.iter().any(|placed| placed.dancer != chosen) {
            let all: Vec<u32> = places.iter().map(|placed| placed.dancer).collect();
            let reset = Button::new("all-places", text("motion.place.resetAll")).small().ghost().icon(Lucide::Undo2);
            group = group.action(reset.on_click(cx.listener(move |page, _, window, cx| {
                let all = all.clone();
                page.moving.spot = None;
                page.send(move || efmr::reset_places(&all), window, cx);
            })));
        }
        let who = line(text("motion.place.who")).child(div().flex_1().min_w_0().child(who)).child(back);
        Some(group.child(div().pt(px(6.)).flex().flex_col().gap(px(2.)).child(who).children(axes)))
    }
}
