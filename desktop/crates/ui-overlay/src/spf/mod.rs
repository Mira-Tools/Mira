//! SPF of Silver Palace while playing: the camera and the picture, movements, the stage, and how it runs. The pages share
//! one connection, which asks the game only while one of them is open.

mod camera;
mod diagnostics;
mod motion;
mod stage;

use std::{rc::Rc, time::Duration};

use qaqr_core::{
    api::spf::{
        self, Applied, CameraField, CameraSettings, CameraValue, ControlStatus, Features, LoadErrors, MotionCommand,
        MotionSets, MotionState, Perf, Playing, Roster, Saved, SpfField, SpfSettings, SpfValue, StageCommand, StageState,
        ViewCommand, ViewState, WearChange, WorldState,
    },
    error::Result,
    task,
};
use qaqr_ui::{placing::PlaceEvent, prelude::*};

pub use self::{camera::CameraPage, diagnostics::DiagnosticsPage, motion::MotionPage, stage::StagePage};
use crate::{say, state::OverlayState, view::Page};

const LOOK: Duration = Duration::from_secs(1);
/// While something moves on the page.
const LOOK_CLOSELY: Duration = Duration::from_millis(400);

pub fn text(key: &str) -> String {
    t!(format!("desktop.spf.{key}"))
}

/// What the game said last.
#[derive(Clone, Debug, Default)]
pub enum Link {
    #[default]
    Unknown,
    /// The game does not run, or has no SPF in this run.
    Absent,
    /// It runs and does not answer.
    Silent(SharedString),
    Live(Box<(ControlStatus, Features)>),
}

/// One answer for the open page.
#[derive(Default)]
struct Answer {
    link: Link,
    view: Option<ViewState>,
    motion: Option<MotionState>,
    world: Option<WorldState>,
    stage: Option<StageState>,
    player: Option<String>,
    settings: Option<SpfSettings>,
    perf: Option<Perf>,
}

fn ask(page: Page) -> Answer {
    let mut answer = Answer::default();
    if !spf::is_running() {
        answer.link = Link::Absent;
        return answer;
    }
    match spf::live() {
        Ok((status, features)) => {
            let has = |word: &str| features.has(word);
            if matches!(page, Page::Camera | Page::Diagnostics) && has("view") {
                answer.view = spf::view(&ViewCommand::State).ok();
            }
            if page == Page::Motion && has("motion") {
                answer.motion = spf::motion(&MotionCommand::State).ok();
            }
            if page == Page::Stage {
                answer.world = has("world").then(|| spf::world().ok()).flatten();
                answer.stage = has("stage").then(|| spf::stage(&StageCommand::State).ok()).flatten();
                let player = || Some(spf::active().ok()?.player?.code);
                answer.player = has("active").then(player).flatten();
                // Keys in the game change the files, too.
                answer.settings = Some(spf::settings());
            }
            if page == Page::Diagnostics && has("perf") {
                answer.perf = spf::perf().ok();
            }
            answer.link = Link::Live(Box::new((status, features)));
        }
        Err(error) => answer.link = Link::Silent(error.to_string().into()),
    }
    answer
}

pub struct Spf {
    state: Entity<OverlayState>,
    settings: Option<Rc<SpfSettings>>,
    camera: Option<Rc<CameraSettings>>,
    link: Link,
    view: Option<ViewState>,
    motion: Option<MotionState>,
    sets: Option<Rc<MotionSets>>,
    world: Option<WorldState>,
    stage: Option<StageState>,
    /// Whom the player moves, by the name in resource paths.
    player: Option<String>,
    roster: Option<Rc<Roster>>,
    /// The generation the characters were read with, or that there was no game.
    roster_of: Option<Option<u32>>,
    /// The player knows what the looks can mean for the account.
    looks_accepted: bool,
    perf: Option<Rc<Perf>>,
    errors: Option<Rc<LoadErrors>>,
    /// The Mods of this generation were asked about.
    asked: Option<u32>,
    /// Raised by every command, so that an answer from before one does not turn it back.
    revision: u64,
    _poll: Task<()>,
}

impl Spf {
    pub fn new(state: Entity<OverlayState>, cx: &mut Context<Self>) -> Self {
        let poll = cx.spawn(async move |this, cx| {
            loop {
                let wanted = this.read_with(cx, |this: &Self, cx| {
                    let page = this.state.read(cx).open_page();
                    (page.filter(|page| page.is_of_spf()), this.revision)
                });
                let Ok((page, revision)) = wanted else { break };
                let mut pause = LOOK;
                if let Some(page) = page {
                    let answer = task::attempt(move || Ok(ask(page))).await.unwrap_or_default();
                    let moves = this.update(cx, |this, cx| this.receive(answer, revision, cx));
                    if moves.unwrap_or(false) {
                        pause = LOOK_CLOSELY;
                    }
                }
                cx.background_executor().timer(pause).await;
            }
        });
        let mut this = Self {
            state,
            settings: None,
            camera: None,
            link: Link::Unknown,
            view: None,
            motion: None,
            sets: None,
            world: None,
            stage: None,
            player: None,
            roster: None,
            roster_of: None,
            looks_accepted: false,
            perf: None,
            errors: None,
            asked: None,
            revision: 0,
            _poll: poll,
        };
        this.read(cx);
        this
    }

    /// Reads the settings and the works again: a page was opened.
    pub fn read(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let read = task::attempt(|| Ok((spf::settings(), spf::camera(), spf::looks_accepted()))).await;
            let _ = this.update(cx, |this, cx| {
                if let Ok((settings, camera, accepted)) = read {
                    this.looks_accepted = accepted;
                    this.settings = Some(Rc::new(settings));
                    this.camera = Some(Rc::new(camera));
                }
                cx.notify();
            });
        })
        .detach();
        self.read_sets(cx);
    }

    fn read_roster(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let roster = task::attempt(|| Ok(spf::roster())).await;
            let scanning = this.update(cx, |this, cx| {
                if let Ok(roster) = roster {
                    this.roster = Some(Rc::new(roster));
                }
                cx.notify();
                this.state.read(cx).open_page() == Some(Page::Stage) && this.roster.as_ref().is_some_and(|roster| roster.scanning)
            });
            // The game still looks for its characters.
            if scanning.unwrap_or(false) {
                cx.background_executor().timer(LOOK).await;
                let _ = this.update(cx, |this, cx| this.read_roster(cx));
            }
        })
        .detach();
    }

    fn read_sets(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let sets = task::attempt(|| Ok(spf::motion_sets())).await;
            let scanning = this.update(cx, |this, cx| {
                if let Ok(sets) = sets {
                    this.sets = Some(Rc::new(sets));
                }
                cx.notify();
                this.state.read(cx).open_page() == Some(Page::Motion) && this.sets.as_ref().is_some_and(|sets| sets.scanning)
            });
            // The game still reads how long they are.
            if scanning.unwrap_or(false) {
                cx.background_executor().timer(LOOK).await;
                let _ = this.update(cx, |this, cx| this.read_sets(cx));
            }
        })
        .detach();
    }

    /// Returns whether something moves on the page.
    fn receive(&mut self, answer: Answer, revision: u64, cx: &mut Context<Self>) -> bool {
        let Answer { link, view, motion, world, stage, player, settings, perf } = answer;
        let generation = match &link {
            Link::Live(live) => live.0.generation,
            _ => None,
        };
        self.link = link;
        if generation.is_none() {
            (self.errors, self.asked) = (None, None);
        } else if self.asked != generation {
            self.asked = generation;
            self.read_errors(cx);
            self.read_sets(cx);
        }
        if self.state.read(cx).open_page() == Some(Page::Stage) && self.roster_of != Some(generation) {
            self.roster_of = Some(generation);
            self.read_roster(cx);
        }
        if revision == self.revision {
            self.view = view;
            self.motion = motion;
            self.stage = stage;
            if let Some(settings) = settings {
                self.settings = Some(Rc::new(settings));
            }
        }
        (self.world, self.player) = (world, player);
        self.perf = perf.map(Rc::new);
        cx.notify();
        let flies = self.view.as_ref().is_some_and(|view| view.camera.on);
        flies || self.motion.as_ref().is_some_and(|motion| motion.state == Playing::Playing || motion.loading)
    }

    fn read_errors(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let errors = task::attempt(spf::errors).await.ok();
            let _ = this.update(cx, |this, cx| {
                this.errors = errors.map(Rc::new);
                cx.notify();
            });
        })
        .detach();
    }

    /// The running game has a command.
    fn can(&self, word: &str) -> bool {
        matches!(&self.link, Link::Live(live) if live.1.has(word))
    }

    fn is_on(&self, field: SpfField) -> bool {
        self.settings.as_ref().is_some_and(|settings| settings.is_on(field))
    }

    /// Why what is on the page does nothing now, for a page that needs `word`.
    fn notice(&self, word: &str) -> Option<Notice> {
        match &self.link {
            Link::Unknown => None,
            Link::Absent => Some(Notice::new(Tone::Neutral, t!("desktop.overlay.spf.absent"))),
            Link::Silent(reason) => Some(Notice::new(Tone::Warning, reason.clone())),
            Link::Live(live) if live.1.has(word) => None,
            Link::Live(_) => Some(Notice::new(Tone::Info, text("notes.oldInGame"))),
        }
    }

    fn view(&mut self, command: ViewCommand, window: &mut Window, cx: &mut Context<Self>) {
        self.revision += 1;
        cx.spawn_in(window, async move |this, cx| {
            let answer = task::attempt(move || spf::view(&command)).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.revision += 1;
                match answer {
                    Ok(view) => this.view = Some(view),
                    Err(error) => say::failed(&error, window, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn play(&mut self, command: MotionCommand, window: &mut Window, cx: &mut Context<Self>) {
        self.revision += 1;
        cx.spawn_in(window, async move |this, cx| {
            let answer = task::attempt(move || spf::motion(&command)).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.revision += 1;
                match answer {
                    Ok(state) => this.motion = Some(state),
                    Err(error) => say::failed(&error, window, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn command_stage(&mut self, command: StageCommand, window: &mut Window, cx: &mut Context<Self>) {
        self.revision += 1;
        cx.spawn_in(window, async move |this, cx| {
            let answer = task::attempt(move || spf::stage(&command)).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.revision += 1;
                match answer {
                    Ok(stage) => this.stage = Some(stage),
                    Err(error) => say::failed(&error, window, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// A guest stands elsewhere. An answer from before it does not turn it back.
    fn placed(&mut self, event: &PlaceEvent) {
        self.revision += 1;
        let (PlaceEvent::Placed(places), Some(stage)) = (event, &mut self.stage) else { return };
        for guest in &mut stage.guests {
            if let Some(placed) = places.iter().find(|placed| placed.dancer == guest.id) {
                guest.put(placed.spot);
            }
        }
    }

    /// What one sees in the game needs no message; what SPF refuses does.
    fn told(applied: &Applied, window: &mut Window, cx: &mut App) {
        if let Some(problem) = applied.errors.first() {
            say::note(t!("desktop.spf.notes.refused", file = problem.file, text = problem.text), window, cx);
        } else if let Some(note) = &applied.note {
            say::note(note.clone(), window, cx);
        } else if !applied.applied {
            say::done(text("saved"), window, cx);
        }
    }

    fn save<T: Send + 'static>(
        &mut self,
        work: impl FnOnce() -> Result<Saved<T>> + Send + 'static,
        keep: fn(&mut Self, T),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.revision += 1;
        cx.spawn_in(window, async move |this, cx| {
            let answer = task::attempt(work).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.revision += 1;
                match answer {
                    Ok(saved) => {
                        keep(this, saved.settings);
                        Self::told(&saved.applied, window, cx);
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

    fn set(&mut self, field: SpfField, value: impl Into<SpfValue>, window: &mut Window, cx: &mut Context<Self>) {
        let change = (field, Some(value.into()));
        self.save(move || spf::set(&[change]), |this, settings| this.settings = Some(Rc::new(settings)), window, cx);
    }

    /// Dresses a character.
    fn wear(&mut self, change: WearChange, window: &mut Window, cx: &mut Context<Self>) {
        self.save(move || spf::set_all(&[], &[change]), |this, settings| this.settings = Some(Rc::new(settings)), window, cx);
    }

    /// Switches a part of the looks on, for a player who was just told what that can mean.
    fn accept(&mut self, field: SpfField, window: &mut Window, cx: &mut Context<Self>) {
        self.looks_accepted = true;
        let work = move || spf::accept_looks().and_then(|()| spf::set(&[(field, Some(true.into()))]));
        self.save(work, |this, settings| this.settings = Some(Rc::new(settings)), window, cx);
    }

    fn set_camera(&mut self, field: CameraField, value: impl Into<CameraValue>, window: &mut Window, cx: &mut Context<Self>) {
        let change = (field, value.into());
        self.save(move || spf::set_camera(&[change]), |this, camera| this.camera = Some(Rc::new(camera)), window, cx);
    }
}

/// A switch for an entry that is on or off in a file.
fn switch(spf: &Entity<Spf>, field: SpfField, label: String, settings: &SpfSettings) -> SettingRow {
    let locked = settings.protected(field.file()).is_some();
    let spf = spf.clone();
    SettingRow::new(field.name(), label).disabled(locked).control(
        Switch::new(field.name(), settings.is_on(field))
            .disabled(locked)
            .on_change(move |on: &bool, window, cx| spf.update(cx, |spf, cx| spf.set(field, *on, window, cx))),
    )
}

/// What stands on a page before anything was read.
fn placeholder() -> AnyElement {
    let rows = (0..6).map(|_| Skeleton::new().height(px(56.)).corner(radius::CARD));
    div().flex().flex_col().gap(px(8.)).children(rows).into_any_element()
}
