//! Movements: what plays, where the dancers stand, and the works to choose from.

use std::{rc::Rc, sync::Arc};

use qaqr_core::{
    api::{
        engine::{self, EngineField, EngineSettings, Phase, StageCommand, StageState, Work},
        spf::MotionSet,
    },
    task,
};
use qaqr_ui::{
    placing::{PlaceCommands, PlaceEvent, PlacePanel, Standing},
    prelude::*,
};

use super::{Engine, placeholder, switch, text};
use crate::{
    chrome, say,
    state::OverlayState,
    works::{Playback, Press, Works},
};

const TEXTS: &str = "desktop.engine.motion";

/// A work as the list of every loader shows it.
fn set_of(work: &Work, index: u32) -> MotionSet {
    MotionSet {
        index,
        id: work.id.clone(),
        name: work.name.clone(),
        actors: work.dancers,
        camera: work.camera,
        music: work.music,
        seconds: None,
        contacts: work.contacts,
        error: work.error.clone(),
    }
}

pub struct MotionPage {
    state: Entity<OverlayState>,
    engine: Entity<Engine>,
    stage: Entity<PlacePanel>,
    query: SharedString,
}

/// Who stands where, while something plays and in a build that can put them elsewhere. The numbers of the dancers are
/// all that is known of them.
fn standing(state: &StageState) -> Option<Standing> {
    let places = state.places.clone().filter(|_| matches!(state.phase, Phase::Playing | Phase::Paused))?;
    let name = |number| (number, t!("desktop.efmr.motion.place.dancer", number = number));
    Some(Standing { dancers: (1..=state.dancing).map(name).collect(), places, live: true })
}

impl MotionPage {
    pub fn new(state: Entity<OverlayState>, engine: Entity<Engine>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&engine, |page: &mut Self, engine, cx| {
            if let Some(standing) = engine.read(cx).stage.as_ref().and_then(standing) {
                page.stage.update(cx, |panel, cx| panel.show(standing, cx));
            }
            cx.notify();
        })
        .detach();
        let [moved, back] = [engine.read(cx).game_id.clone(), engine.read(cx).game_id.clone()];
        let stage = cx.new(|_| {
            PlacePanel::new(PlaceCommands {
                put: Arc::new(move |dancer, spot| engine::place(&moved, dancer, spot)),
                reset: Arc::new(move |dancers| engine::reset_places(&back, dancers)),
            })
        });
        cx.subscribe_in(&stage, window, |page, _, event: &PlaceEvent, window, cx| match event {
            PlaceEvent::Placed(places) => page.engine.update(cx, |engine, cx| engine.placed(places.clone(), cx)),
            PlaceEvent::Failed(error) => say::failed(error, window, cx),
        })
        .detach();
        Self { state, engine, stage, query: SharedString::default() }
    }

    fn command(&self, command: StageCommand) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let engine = self.engine.clone();
        move |_, window, cx| engine.update(cx, |engine, cx| engine.play(command.clone(), window, cx))
    }

    /// The playable work this many places on, around the end.
    fn beside(&self, step: isize, cx: &App) -> Option<StageCommand> {
        let engine = self.engine.read(cx);
        let works: Vec<&Work> = engine.works.iter().flat_map(|works| works.iter()).filter(|work| work.error.is_none()).collect();
        let place = engine.current().and_then(|set| works.iter().position(|work| work.id == set.id)).unwrap_or_default();
        let count = isize::try_from(works.len()).ok().filter(|count| *count > 1)?;
        works.get((place as isize + step).rem_euclid(count) as usize).map(|work| StageCommand::Play(work.id.clone()))
    }

    fn player(&self, state: &StageState, tokens: &Tokens, cx: &App) -> SettingGroup {
        let group = SettingGroup::new("");
        let problem = state.problem.as_ref().map(|reason| t!("desktop.engine.motion.failed", reason = reason));
        if !state.is_busy() {
            let (words, color) = match problem {
                Some(problem) => (problem, tokens.warning),
                None if state.rigs == 0 => (text("motion.noRigs"), tokens.fg2),
                None => (text("motion.choose"), tokens.fg2),
            };
            return group.child(div().py(px(10.)).text_color(color).child(words));
        }
        let waits = matches!(state.phase, Phase::Loading | Phase::Waiting);
        let hint = (state.phase == Phase::Waiting)
            .then(|| div().text_size(text::SMALL).text_color(tokens.fg2).child(text("motion.waitingHint")));
        let repeat = Button::new("loop", text("motion.loop"))
            .small()
            .icon(Lucide::Repeat)
            .selected(state.repeats)
            .on_click(self.command(StageCommand::Loop(!state.repeats)));
        let lead = Button::new("lead", text("motion.lead"))
            .small()
            .icon(Lucide::UserRound)
            .disabled(waits)
            .on_click(self.command(StageCommand::LeadNext));
        let more = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .children(hint)
            .child(div().flex().items_center().justify_center().gap(px(8.)).child(repeat).child(lead));
        let (previous, next) = (self.beside(-1, cx), self.beside(1, cx));
        let playback = Playback {
            name: self.engine.read(cx).current().map(|set| set.name.clone()).unwrap_or_default(),
            playing: state.phase != Phase::Paused,
            loading: waits,
            time: state.time,
            length: state.length,
            actors: state.dancing,
            problem,
            has_others: next.is_some(),
        };
        let engine = self.engine.clone();
        let press = move |press: Press, window: &mut Window, cx: &mut App| {
            let command = match press {
                Press::Pause => Some(StageCommand::Pause),
                Press::Resume => Some(StageCommand::Resume),
                Press::Stop => Some(StageCommand::Stop),
                Press::Previous => previous.clone(),
                Press::Next => next.clone(),
                Press::Seek(seconds) => Some(StageCommand::Seek(seconds)),
            };
            if let Some(command) = command {
                engine.update(cx, |engine, cx| engine.play(command, window, cx));
            }
        };
        group.child(playback.player(TEXTS, Some(more.into_any_element()), Rc::new(press), tokens))
    }

    fn works(&self, live: bool, tokens: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let engine = self.engine.read(cx);
        let Some(works) = engine.works.clone() else { return placeholder() };
        let game_id = engine.game_id.clone();
        let open = Button::new("open-works", text("works.openFolder")).small().ghost().icon(Lucide::FolderOpen).on_click(
            move |_, window, cx| {
                let game_id = game_id.clone();
                window
                    .spawn(cx, async move |cx| {
                        if let Err(error) = task::attempt(move || engine::open_works_folder(&game_id)).await {
                            let _ = cx.update(|window, cx| say::failed(&error, window, cx));
                        }
                    })
                    .detach();
            },
        );
        let sets: Vec<MotionSet> = works.iter().zip(0..).map(|(work, index)| set_of(work, index)).collect();
        let busy = live && engine.stage.as_ref().is_some_and(StageState::is_busy);
        let current = engine.current().filter(|_| busy);
        let current = current.and_then(|current| sets.iter().find(|set| set.id == current.id)).map(|set| set.index);
        let (page, connection) = (cx.weak_entity(), self.engine.clone());
        Works {
            sets: &sets,
            current,
            live,
            query: self.query.clone(),
            texts: TEXTS,
            search: text("overlay.searchWorks"),
            actions: vec![open.into_any_element()],
            on_search: Rc::new(move |query, _, cx| {
                let _ = page.update(cx, |page, cx| {
                    page.query = query;
                    cx.notify();
                });
            }),
            on_play: Rc::new(move |place, window, cx| {
                let Some(work) = works.get(place) else { return };
                let play = StageCommand::Play(work.id.clone());
                connection.update(cx, |engine, cx| engine.play(play, window, cx));
            }),
        }
        .list(tokens)
    }

    /// What one changes between two works.
    fn options(&self, settings: &EngineSettings) -> SettingGroup {
        let fields = [
            EngineField::Squad,
            EngineField::Music,
            EngineField::Camera,
            EngineField::Faces,
            EngineField::StopOnMove,
        ];
        SettingGroup::new(text("motion.settings")).children(fields.map(|field| switch(&self.engine, field, "motion", settings)))
    }
}

impl Render for MotionPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = cx.tokens().clone();
        let engine = self.engine.read(cx);
        let (settings, live, notice) = (engine.settings.clone(), engine.can("motion"), engine.notice("motion"));
        let playing = engine.stage.clone().filter(|_| live);
        let body = match settings {
            None => placeholder(),
            Some(settings) if !settings.is_on(EngineField::Stage) => {
                let engine = self.engine.clone();
                EmptyState::new(Lucide::Music, text("overlay.motionOff"))
                    .detail(text("motion.enabledHint"))
                    .action(Button::new("turn-on", text("motion.enabled")).primary().on_click(move |_, window, cx| {
                        engine.update(cx, |engine, cx| engine.set(EngineField::Stage, true, window, cx));
                    }))
                    .into_any_element()
            }
            Some(settings) => div()
                .flex()
                .flex_col()
                .gap(px(18.))
                .children(notice)
                .children(playing.as_ref().map(|state| self.player(state, &tokens, cx)))
                .children(playing.as_ref().and_then(standing).map(|_| self.stage.clone()))
                .child(self.works(live, &tokens, cx))
                .child(self.options(&settings))
                .into_any_element(),
        };
        chrome::page("engine-motion", Lucide::Music, text("pages.motion"), body, &self.state, cx)
    }
}
