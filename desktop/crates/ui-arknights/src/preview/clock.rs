//! The time of moving figures. Those of one part share a clock: what the user does with one happens to all of them,
//! and they always show the same moment since the animation began.

use std::{
    cell::{Ref, RefCell},
    collections::HashMap,
    rc::Rc,
    time::{Duration, Instant},
};

use qaqr_ui::prelude::*;

use super::Previewer;

/// A window that was hidden or busy does not make the figures jump ahead by more than this.
pub(crate) const LONGEST_STEP: f64 = 0.1;
/// A figure that was not drawn for this long is out of sight and has no say.
const FORGOTTEN: Duration = Duration::from_millis(500);
/// How fast figures can move.
pub(crate) const SPEEDS: [f64; 6] = [0.1, 0.25, 0.5, 1., 1.5, 2.];
/// One step forwards or back.
pub(crate) const FRAME: f64 = 1. / 30.;

pub(crate) struct Clock {
    pub playing: Playing,
    pub speed: f64,
    /// Begins again at the end, instead of waiting there.
    pub repeats: bool,
    /// Seconds since the animation began.
    time: f64,
    asked: Option<Instant>,
    /// The animation the user chose, and how often one was chosen.
    pub animation: Option<String>,
    pub chosen: usize,
    /// What goes on when an animation is over that was only to be seen once.
    after: Option<String>,
    /// How long the animation of each figure is, and when it was drawn last.
    lengths: HashMap<EntityId, (f64, Instant)>,
    figures: Vec<WeakEntity<Previewer>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Playing {
    #[default]
    Yes,
    No,
}

impl Default for Clock {
    fn default() -> Self {
        Self {
            playing: Playing::Yes,
            speed: 1.,
            repeats: true,
            time: 0.,
            asked: None,
            animation: None,
            chosen: 0,
            after: None,
            lengths: HashMap::new(),
            figures: Vec::new(),
        }
    }
}

impl Clock {
    /// The moment a figure shows. A shorter animation waits at its end, and all begin again together.
    pub fn moment(&mut self, figure: EntityId, length: f64, now: Instant) -> f64 {
        self.lengths.insert(figure, (length, now));
        let passed = self.asked.replace(now).map_or(0., |before| (now - before).as_secs_f64());
        if self.playing == Playing::Yes {
            self.time += passed.min(LONGEST_STEP) * self.speed;
            self.lengths.retain(|_, (_, drawn)| now - *drawn < FORGOTTEN);
            let longest = self.lengths.values().map(|(length, _)| *length).fold(0., f64::max);
            if longest > 0. && self.time >= longest {
                if let Some(after) = self.after.take() {
                    self.change(after);
                } else if self.repeats {
                    self.time %= longest;
                } else {
                    self.time = longest;
                    self.playing = Playing::No;
                }
            }
        }
        self.time.min(length)
    }

    fn begin(&mut self, time: f64) {
        self.time = time.max(0.);
        self.asked = None;
    }

    fn change(&mut self, animation: String) {
        self.animation = Some(animation);
        self.chosen += 1;
        self.lengths.clear();
        self.begin(0.);
    }
}

#[derive(Clone, Default)]
pub(crate) struct SharedClock(Rc<RefCell<Clock>>);

impl SharedClock {
    pub fn join(&self, figure: WeakEntity<Previewer>) {
        let mut clock = self.0.borrow_mut();
        clock.figures.retain(|figure| figure.upgrade().is_some());
        clock.figures.push(figure);
    }

    pub fn read(&self) -> Ref<'_, Clock> {
        self.0.borrow()
    }

    pub fn moment(&self, figure: EntityId, length: f64, now: Instant) -> f64 {
        self.0.borrow_mut().moment(figure, length, now)
    }

    pub fn toggle(&self, cx: &mut Context<Previewer>) {
        self.change(cx, |clock| {
            clock.playing = if clock.playing == Playing::Yes { Playing::No } else { Playing::Yes };
            clock.asked = None;
            // At the end of an animation that does not repeat there is nothing left to play.
            let longest = clock.lengths.values().map(|(length, _)| *length).fold(0., f64::max);
            if clock.playing == Playing::Yes && !clock.repeats && clock.time >= longest {
                clock.time = 0.;
            }
        });
    }

    pub fn seek(&self, time: f64, cx: &mut Context<Previewer>) {
        self.change(cx, |clock| clock.begin(time));
    }

    /// Holds the figures and goes some frames forwards or back.
    pub fn step(&self, frames: f64, cx: &mut Context<Previewer>) {
        self.change(cx, |clock| {
            clock.playing = Playing::No;
            let longest = clock.lengths.values().map(|(length, _)| *length).fold(0., f64::max);
            clock.begin((clock.time + frames * FRAME).min(longest));
        });
    }

    pub fn set_speed(&self, speed: f64, cx: &mut Context<Previewer>) {
        self.change(cx, |clock| clock.speed = speed);
    }

    pub fn set_repeats(&self, repeats: bool, cx: &mut Context<Previewer>) {
        self.change(cx, |clock| clock.repeats = repeats);
    }

    /// Figures without this animation go on with their own.
    pub fn choose(&self, animation: String, cx: &mut Context<Previewer>) {
        self.change(cx, |clock| {
            clock.after = None;
            clock.change(animation);
        });
    }

    /// Shows an animation once and then goes on with another one.
    pub fn choose_once(&self, animation: String, after: String, cx: &mut Context<Previewer>) {
        self.change(cx, |clock| {
            clock.playing = Playing::Yes;
            clock.change(animation);
            clock.after = Some(after);
        });
    }

    fn change(&self, cx: &mut Context<Previewer>, change: impl FnOnce(&mut Clock)) {
        change(&mut self.0.borrow_mut());
        let figures = self.0.borrow().figures.clone();
        let own = cx.entity_id();
        cx.notify();
        for figure in figures.iter().filter(|figure| figure.entity_id() != own) {
            let _ = figure.update(cx, |_, cx| cx.notify());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use qaqr_ui::prelude::EntityId;

    use super::{Clock, Playing};

    #[test]
    fn figures_begin_again_together_and_the_shorter_one_waits() {
        let (short, long) = (EntityId::from(1), EntityId::from(2));
        let start = Instant::now();
        let mut clock = Clock::default();
        let mut at = |seconds: f64| {
            let now = start + Duration::from_secs_f64(seconds);
            let shown = (clock.moment(short, 0.3, now), clock.moment(long, 0.5, now));
            ((shown.0 * 100.).round() as i32, (shown.1 * 100.).round() as i32)
        };
        assert_eq!(at(0.), (0, 0));
        assert_eq!(at(0.1), (10, 10));
        assert_eq!((at(0.2), at(0.3), at(0.4)), ((20, 20), (30, 30), (30, 40)));
        assert_eq!(at(0.52), (0, 0), "a late frame counts as a tenth of a second at most");
    }

    #[test]
    fn an_answer_to_a_tap_is_seen_once_and_an_animation_can_stay_at_its_end() {
        let figure = EntityId::from(1);
        let start = Instant::now();
        let mut clock = Clock { speed: 2., after: Some("Idle".into()), ..Default::default() };
        let mut at = |clock: &mut Clock, tenths: u64| clock.moment(figure, 0.5, start + Duration::from_millis(tenths * 100));
        at(&mut clock, 0);
        assert_eq!(((at(&mut clock, 1) * 10.).round(), clock.chosen), (2., 0), "twice as fast");
        for tenth in 2..4 {
            at(&mut clock, tenth);
        }
        assert_eq!((clock.animation.as_deref(), clock.chosen), (Some("Idle"), 1));
        clock.repeats = false;
        for tenth in 4..9 {
            at(&mut clock, tenth);
        }
        assert_eq!((clock.time, clock.playing), (0.5, Playing::No));
    }
}
