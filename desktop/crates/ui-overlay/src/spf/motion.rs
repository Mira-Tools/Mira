//! Movements: what plays, and the works to choose from.

use std::rc::Rc;

use qaqr_core::{
    api::spf::{self, MotionCommand, MotionState, Playing, SpfField, SpfSettings},
    task,
};
use qaqr_ui::prelude::*;

use super::{Spf, placeholder, switch, text};
use crate::{
    chrome, say,
    state::OverlayState,
    works::{Playback, Press, Works},
};

const TEXTS: &str = "desktop.spf.motion";
const SPEEDS: [f64; 5] = [0.5, 0.75, 1., 1.25, 1.5];
const MOST_DANCERS: u32 = 4;

pub struct MotionPage {
    state: Entity<OverlayState>,
    spf: Entity<Spf>,
    query: SharedString,
}

impl MotionPage {
    pub fn new(state: Entity<OverlayState>, spf: Entity<Spf>, cx: &mut Context<Self>) -> Self {
        cx.observe(&spf, |_, _, cx| cx.notify()).detach();
        Self { state, spf, query: SharedString::default() }
    }

    fn send<T: 'static>(&self, command: impl Fn(&T) -> MotionCommand + 'static) -> impl Fn(&T, &mut Window, &mut App) + 'static {
        let spf = self.spf.clone();
        move |chosen, window, cx| {
            let command = command(chosen);
            spf.update(cx, |spf, cx| spf.play(command, window, cx));
        }
    }

    fn player(&self, state: &MotionState, count: usize, tokens: &Tokens) -> SettingGroup {
        let group = SettingGroup::new("");
        if state.state == Playing::Idle && !state.loading {
            let (words, color) = match state.ending() {
                Some(reason) => (t!("desktop.spf.motion.stopped", reason = reason), tokens.warning),
                None => (text("motion.choose"), tokens.fg2),
            };
            return group.child(div().py(px(10.)).text_color(color).child(words));
        }
        let own = (!SPEEDS.contains(&state.speed)).then_some(state.speed);
        let speeds = SPEEDS
            .into_iter()
            .chain(own)
            .fold(Select::new("motion-speed", state.speed).small().width(px(84.)), |speeds, speed| {
                speeds.option(speed, format!("{speed}×"))
            })
            .on_change(self.send(|speed: &f64| MotionCommand::Speed(*speed)));
        let volume = Slider::new("motion-volume", (state.volume * 100.).round())
            .range(0., 100.)
            .step(5.)
            .unit("%")
            .on_commit(self.send(|percent: &f64| MotionCommand::Volume(*percent / 100.)));
        let more = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(icon(Lucide::Music, px(16.), tokens.fg2))
            .child(div().flex_1().min_w_0().child(volume))
            .child(speeds);
        let playback = Playback {
            name: state.name.clone().unwrap_or_default(),
            playing: state.state == Playing::Playing,
            loading: state.loading,
            time: state.time,
            length: state.length,
            actors: state.actors,
            problem: state.problem.clone(),
            has_others: count > 1,
        };
        let spf = self.spf.clone();
        let press = move |press: Press, window: &mut Window, cx: &mut App| {
            let command = match press {
                Press::Pause => MotionCommand::Pause,
                Press::Resume => MotionCommand::Resume,
                Press::Stop => MotionCommand::Stop,
                Press::Previous => MotionCommand::Previous,
                Press::Next => MotionCommand::Next,
                Press::Seek(seconds) => MotionCommand::Seek(seconds),
            };
            spf.update(cx, |spf, cx| spf.play(command, window, cx));
        };
        group.child(playback.player(TEXTS, Some(more.into_any_element()), Rc::new(press), tokens))
    }

    fn works(&self, live: bool, settings: &SpfSettings, tokens: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let spf = self.spf.read(cx);
        let Some(sets) = spf.sets.clone() else { return placeholder() };
        let open = Button::new("open-works", t!("desktop.overlay.spf.openWorks")).small().ghost().icon(Lucide::FolderOpen).on_click(
            |_, window, cx| {
                window
                    .spawn(cx, async move |cx| {
                        if let Err(error) = task::attempt(spf::open_motion_folder).await {
                            let _ = cx.update(|window, cx| say::failed(&error, window, cx));
                        }
                    })
                    .detach();
            },
        );
        let dancers = settings.number(SpfField::MotionDancers).unwrap_or(1.) as u32;
        let is_on = |state: &&MotionState| state.state != Playing::Idle || state.loading;
        let page = cx.weak_entity();
        let (connection, works) = (self.spf.clone(), sets.clone());
        Works {
            sets: &sets.sets,
            current: spf.motion.as_ref().filter(is_on).and_then(|state| state.set),
            live,
            query: self.query.clone(),
            texts: TEXTS,
            search: t!("desktop.overlay.spf.searchWorks"),
            actions: vec![open.into_any_element()],
            on_search: Rc::new(move |query, _, cx| {
                let _ = page.update(cx, |page, cx| {
                    page.query = query;
                    cx.notify();
                });
            }),
            on_play: Rc::new(move |place, window, cx| {
                let Some(set) = works.sets.get(place) else { return };
                // A motion for one can be danced by several of the team.
                let actors = (set.actors == 1 && dancers > 1).then_some(dancers);
                let play = MotionCommand::Play { set: set.index, actors };
                connection.update(cx, |spf, cx| spf.play(play, window, cx));
            }),
        }
        .list(tokens)
    }

    /// What one changes between two works.
    fn options(&self, settings: &SpfSettings) -> SettingGroup {
        let dancers = settings.number(SpfField::MotionDancers).unwrap_or(1.);
        let spf = self.spf.clone();
        let dancers = (1..=MOST_DANCERS)
            .fold(Segmented::new("dancers", dancers), |choices, count| choices.option(f64::from(count), count.to_string()))
            .on_change(move |count: &f64, window, cx| {
                spf.update(cx, |spf, cx| spf.set(SpfField::MotionDancers, *count, window, cx));
            });
        let own = |field: SpfField| switch(&self.spf, field, text(&format!("motion.{}", field.key())), settings);
        SettingGroup::new(text("motion.settings"))
            .child(SettingRow::new("dancers", text("motion.dancers")).control(dancers))
            .child(own(SpfField::MotionMusic))
            .child(own(SpfField::MotionCamera))
            .child(own(SpfField::MotionLoop))
            .child(own(SpfField::MotionStopOnMove))
    }
}

impl Render for MotionPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = cx.tokens().clone();
        let spf = self.spf.read(cx);
        let (settings, live, notice) = (spf.settings.clone(), spf.can("motion"), spf.notice("motion"));
        let (is_on, playing) = (spf.is_on(SpfField::Motion), spf.motion.clone().filter(|_| live));
        let count = spf.sets.as_ref().map_or(0, |sets| sets.sets.len());
        let body = match settings {
            None => placeholder(),
            Some(_) if !is_on => {
                let spf = self.spf.clone();
                EmptyState::new(Lucide::Music, t!("desktop.overlay.spf.motionOff"))
                    .detail(text("motion.enabledHint"))
                    .action(Button::new("turn-on", text("motion.enabled")).primary().on_click(move |_, window, cx| {
                        spf.update(cx, |spf, cx| spf.set(SpfField::Motion, true, window, cx));
                    }))
                    .into_any_element()
            }
            Some(settings) => div()
                .flex()
                .flex_col()
                .gap(px(18.))
                .children(notice)
                .children(playing.map(|state| self.player(&state, count, &tokens)))
                .child(self.works(live, &settings, &tokens, cx))
                .child(self.options(&settings))
                .into_any_element(),
        };
        chrome::page("spf-motion", Lucide::Music, text("pages.motion"), body, &self.state, cx)
    }
}
