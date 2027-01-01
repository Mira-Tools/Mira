//! Performances: what plays, the works to choose from, and who dances them.

use std::{rc::Rc, time::Duration};

use qaqr_core::{
    api::efmr::{self, Heard, Motion, MotionCommand, MotionField, MotionReload, MotionSet, MotionSettings, MotionValue, Phase},
    error::Result,
    task,
};
use qaqr_ui::prelude::*;

use super::{LOOK, LOOK_CLOSELY, follow, keep, notice, placeholder, said, stage::Moving, text};
use crate::{
    chrome, say,
    state::{OverlayState, StateEvent},
    view::Page,
    works::{Playback, Press, Works},
};

const TEXTS: &str = "desktop.efmr.motion";
/// Changes that follow each other quickly are handed over together.
const SETTLES: Duration = Duration::from_millis(300);

pub struct MotionPage {
    state: Entity<OverlayState>,
    pub(super) motion: Option<Heard<Motion>>,
    /// Nothing until they were read, and nothing in them for an EFMR without performances.
    settings: Option<Option<MotionSettings>>,
    /// The works on the disk, for when the game tells none.
    works: Option<Rc<Vec<MotionSet>>>,
    query: SharedString,
    /// Raised by every command.
    pub(super) revision: u64,
    /// The stage or a dancer on the way to another place.
    pub(super) moving: Moving,
    applying: bool,
    handing: Option<Task<()>>,
    _follow: Task<()>,
}

impl MotionPage {
    pub fn new(state: Entity<OverlayState>, cx: &mut Context<Self>) -> Self {
        cx.subscribe(&state, |this, _, event: &StateEvent, cx| {
            if matches!(event, StateEvent::Shown | StateEvent::Reloaded) {
                this.read(cx);
            }
        })
        .detach();
        let open = |this: &Self, cx: &App| (this.state.read(cx).open_page() == Some(Page::Motion)).then_some(this.revision);
        let mut this = Self {
            state,
            motion: None,
            settings: None,
            works: None,
            query: SharedString::default(),
            revision: 0,
            moving: Moving::default(),
            applying: false,
            handing: None,
            _follow: follow(open, efmr::motion, Self::receive, cx),
        };
        this.read(cx);
        this
    }

    /// Reads the settings and the folder again: the page was opened.
    pub fn read(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let read = task::attempt(|| Ok((efmr::motion_settings(), efmr::works()))).await;
            let _ = this.update(cx, |this, cx| {
                if let Ok((settings, works)) = read {
                    this.settings = Some(settings);
                    this.works = Some(Rc::new(works.sets));
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn receive(&mut self, answer: Heard<Motion>, cx: &mut Context<Self>) -> Duration {
        let before = self.motion.clone();
        keep(&mut self.motion, answer);
        if before != self.motion {
            cx.notify();
        }
        match said(&self.motion) {
            Some(motion) if matches!(motion.phase, Phase::Loading | Phase::Playing) => LOOK_CLOSELY,
            _ => LOOK,
        }
    }

    /// Asks the game for something and shows what it says then.
    pub(super) fn send(&mut self, work: impl FnOnce() -> Result<Motion> + Send + 'static, window: &mut Window, cx: &mut Context<Self>) {
        self.revision += 1;
        cx.spawn_in(window, async move |this, cx| {
            let answer = task::attempt(work).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.revision += 1;
                match answer {
                    Ok(motion) => this.motion = Some(Heard::Said(motion)),
                    Err(error) => say::failed(&error, window, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn start(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.send(move || efmr::play_work(&id), window, cx);
    }

    fn press(&mut self, press: Press, window: &mut Window, cx: &mut Context<Self>) {
        let command = match press {
            Press::Pause => MotionCommand::Pause,
            Press::Resume => MotionCommand::Resume,
            Press::Stop => MotionCommand::Stop,
            Press::Seek(seconds) => MotionCommand::Seek(seconds),
            Press::Previous | Press::Next => {
                let step = if press == Press::Next { 1 } else { -1 };
                let next = said(&self.motion).and_then(|motion| motion.sets.get(motion.neighbour(step)? as usize));
                if let Some(id) = next.map(|set| set.id.clone()) {
                    self.start(id, window, cx);
                }
                return;
            }
        };
        self.send(move || efmr::play(command), window, cx);
    }

    fn set(&mut self, field: MotionField, value: impl Into<MotionValue>, window: &mut Window, cx: &mut Context<Self>) {
        let value = value.into();
        // A work that plays keeps what it began with.
        if let (MotionField::Repeat, MotionValue::Switch(on), Some(Phase::Playing | Phase::Paused)) =
            (field, &value, said(&self.motion).map(|motion| motion.phase))
        {
            let on = *on;
            self.send(move || efmr::play(MotionCommand::Repeat(on)), window, cx);
        }
        cx.spawn_in(window, async move |this, cx| {
            let answer = task::attempt(move || efmr::set_motion(&[(field, Some(value))])).await;
            let _ = this.update_in(cx, |this, window, cx| {
                match answer {
                    Ok(settings) => {
                        this.settings = Some(Some(settings));
                        this.hand_over(SETTLES, window, cx);
                    }
                    Err(error) => {
                        say::failed(&error, window, cx);
                        // The controls go back to what is saved.
                        this.read(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Has the game read its settings and the folder again. An older EFMR reads its scripts with them.
    fn hand_over(&mut self, after: Duration, window: &mut Window, cx: &mut Context<Self>) {
        self.handing = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(after).await;
            let _ = this.update(cx, |this, cx| {
                this.applying = true;
                cx.notify();
            });
            let answer = task::attempt(|| match efmr::reload_motion()? {
                MotionReload::WithScripts => efmr::reload(),
                MotionReload::Later | MotionReload::Done => Ok(()),
            });
            let answer = answer.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.applying = false;
                if let Err(error) = answer {
                    say::failed(&error, window, cx);
                }
                this.read(cx);
                cx.notify();
            });
        }));
    }

    fn player(&self, motion: &Motion, tokens: &Tokens, cx: &mut Context<Self>) -> SettingGroup {
        let group = SettingGroup::new("");
        if motion.phase == Phase::Idle {
            let (words, color) = match &motion.problem {
                Some(problem) => (t!("desktop.efmr.motion.stopped", reason = problem), tokens.warning),
                None => (text("motion.choose"), tokens.fg2),
            };
            return group.child(div().py(px(10.)).text_color(color).child(words));
        }
        let set = motion.current.and_then(|current| motion.sets.get(current as usize));
        let playback = Playback {
            name: set.map(|set| set.name.clone()).unwrap_or_default(),
            playing: motion.phase == Phase::Playing,
            loading: motion.phase == Phase::Loading,
            time: motion.time,
            length: motion.length,
            actors: set.map_or(0, |set| set.actors),
            problem: motion.problem.clone(),
            has_others: motion.sets.len() > 1,
        };
        let page = cx.weak_entity();
        let press = move |press: Press, window: &mut Window, cx: &mut App| {
            let _ = page.update(cx, |page, cx| page.press(press, window, cx));
        };
        group.child(playback.player(TEXTS, None, Rc::new(press), tokens))
    }

    fn works(&self, tokens: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let live = said(&self.motion);
        let Some(sets) = live.map(|motion| Rc::new(motion.sets.clone())).or_else(|| self.works.clone()) else { return placeholder() };
        let open = Button::new("open-works", text("motion.openFolder")).small().ghost().icon(Lucide::FolderOpen).on_click(
            |_, window, cx| {
                window
                    .spawn(cx, async move |cx| {
                        if let Err(error) = task::attempt(efmr::open_motion_folder).await {
                            let _ = cx.update(|window, cx| say::failed(&error, window, cx));
                        }
                    })
                    .detach();
            },
        );
        let again = live.is_some().then(|| {
            IconButton::new("works-again", Lucide::RefreshCw, text("motion.again"))
                .loading(self.applying)
                .on_click(cx.listener(|page, _, window, cx| page.hand_over(Duration::ZERO, window, cx)))
                .into_any_element()
        });
        let is_on = |motion: &&Motion| motion.phase != Phase::Idle;
        let (page, search, chosen) = (cx.weak_entity(), cx.weak_entity(), sets.clone());
        Works {
            sets: &sets,
            current: live.filter(is_on).and_then(|motion| motion.current),
            live: live.is_some(),
            query: self.query.clone(),
            texts: TEXTS,
            search: text("motion.search"),
            actions: again.into_iter().chain([open.into_any_element()]).collect(),
            on_search: Rc::new(move |query, _, cx| {
                let _ = search.update(cx, |page, cx| {
                    page.query = query;
                    cx.notify();
                });
            }),
            on_play: Rc::new(move |place, window, cx| {
                let Some(id) = chosen.get(place).map(|set| set.id.clone()) else { return };
                let _ = page.update(cx, |page, cx| page.start(id, window, cx));
            }),
        }
        .list(tokens)
    }

    fn switch(&self, field: MotionField, settings: &MotionSettings, cx: &mut Context<Self>) -> Option<SettingRow> {
        settings.has(field).then(|| {
            SettingRow::new(field.key(), text(&format!("motion.{}", field.key()))).control(
                Switch::new(field.key(), settings.is_on(field))
                    .on_change(cx.listener(move |page, on: &bool, window, cx| page.set(field, *on, window, cx))),
            )
        })
    }

    fn options(&self, settings: &MotionSettings, cx: &mut Context<Self>) -> SettingGroup {
        let who = Segmented::new("who", settings.is_on(MotionField::Squad))
            .option(false, text("motion.solo"))
            .option(true, text("motion.all"))
            .on_change(cx.listener(|page, all: &bool, window, cx| page.set(MotionField::Squad, *all, window, cx)));
        let volume = settings.is_on(MotionField::Music).then(|| {
            let slider = Slider::new("volume", (settings.number(MotionField::Volume) * 100.).round())
                .range(0., 100.)
                .step(5.)
                .unit("%")
                .on_commit(cx.listener(|page, percent: &f64, window, cx| {
                    page.set(MotionField::Volume, *percent / 100., window, cx);
                }));
            SettingRow::new("volume", text("motion.volume")).control(div().w(px(180.)).child(slider))
        });
        let mut group = SettingGroup::new(text("motion.settings"));
        if self.applying {
            group = group.action(Spinner::new());
        }
        group
            .child(SettingRow::new("who", text("motion.who")).control(who))
            .children(self.switch(MotionField::Camera, settings, cx))
            .children(self.switch(MotionField::Face, settings, cx))
            .children(self.switch(MotionField::Music, settings, cx))
            .children(volume)
            .children(self.switch(MotionField::Repeat, settings, cx))
            .children(self.switch(MotionField::StopOnMove, settings, cx))
            .children(self.switch(MotionField::StopInFight, settings, cx))
    }
}

impl Render for MotionPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = cx.tokens().clone();
        let body = match &self.settings {
            None => placeholder(),
            Some(None) => EmptyState::new(Lucide::CircleArrowUp, t!("settings.efmr.native.unsupported")).into_any_element(),
            Some(Some(settings)) if settings.fault.is_none() && !settings.is_on(MotionField::Enabled) => {
                EmptyState::new(Lucide::Music, text("motion.off"))
                    .detail(text("motion.enabledHint"))
                    .action(Button::new("turn-on", text("motion.turnOn")).primary().on_click(
                        cx.listener(|page, _, window, cx| page.set(MotionField::Enabled, true, window, cx)),
                    ))
                    .into_any_element()
            }
            Some(Some(settings)) => {
                let settings = settings.clone();
                let motion = said(&self.motion).cloned();
                let player = motion.as_ref().map(|motion| self.player(motion, &tokens, cx));
                // Before anything plays one can only guess where somebody is going to stand.
                let plays = motion.filter(|motion| matches!(motion.phase, Phase::Playing | Phase::Paused));
                let stage = plays.and_then(|motion| self.stage(&motion, cx));
                div()
                    .flex()
                    .flex_col()
                    .gap(px(18.))
                    .children(notice(&self.motion))
                    .children(player)
                    .children(stage)
                    .child(self.works(&tokens, cx))
                    .child(match settings.fault {
                        Some(fault) => Notice::new(Tone::Warning, fault.to_string()).into_any_element(),
                        None => self.options(&settings, cx).into_any_element(),
                    })
                    .into_any_element()
            }
        };
        chrome::page("efmr-motion", Lucide::Music, text("motion.page"), body, &self.state, cx)
    }
}
