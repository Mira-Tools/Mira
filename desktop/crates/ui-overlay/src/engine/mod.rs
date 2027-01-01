//! The engine of Wuthering Waves while playing: the free camera and movements. The two pages share one connection,
//! which asks the game only while one of them is open.

mod camera;
mod motion;

use std::{collections::HashMap, rc::Rc, time::Duration};

use qaqr_core::{
    api::{
        engine::{
            self, Applied, Backend, CameraCommand, CameraField, CameraSettings, CameraState, CameraValue, EngineField,
            EngineSettings, EngineValue, Placed, Saved, StageCommand, StageSet, StageState, Work,
        },
        spf::ControlStatus,
    },
    error::Result,
    task,
};
use qaqr_ui::prelude::*;

pub use self::{camera::CameraPage, motion::MotionPage};
use crate::{say, state::OverlayState, view::Page};

const LOOK: Duration = Duration::from_secs(1);
/// While something moves on the page.
const LOOK_CLOSELY: Duration = Duration::from_millis(400);

pub fn text(key: &str) -> String {
    t!(format!("desktop.engine.{key}"))
}

/// What the game said last.
#[derive(Clone, Debug, Default)]
enum Link {
    #[default]
    Unknown,
    /// The game does not run.
    Absent,
    /// It runs and does not answer.
    Silent(SharedString),
    Live(ControlStatus),
}

/// One answer for the open page.
#[derive(Default)]
struct Answer {
    link: Link,
    camera: Option<CameraState>,
    stage: Option<StageState>,
}

/// `known` is the list of works the page has the names of.
fn ask(game_id: &str, page: Page, known: u32) -> Answer {
    let mut answer = Answer::default();
    if !engine::is_running(game_id) {
        answer.link = Link::Absent;
        return answer;
    }
    match engine::live(game_id) {
        Ok(status) => {
            let has = |word: &str| status.features.iter().flatten().any(|known| known == word);
            if page == Page::Camera && has("camera") {
                answer.camera = engine::use_camera(game_id, CameraCommand::State).ok();
            }
            if page == Page::Motion && has("motion") {
                let state = engine::stage(game_id, &StageCommand::State).ok();
                // The numbers of the works are those of its own list.
                answer.stage = match state {
                    Some(state) if state.library != known => engine::stage(game_id, &StageCommand::List).ok(),
                    state => state,
                };
            }
            answer.link = Link::Live(status);
        }
        Err(error) => answer.link = Link::Silent(error.to_string().into()),
    }
    answer
}

pub struct Engine {
    state: Entity<OverlayState>,
    game_id: String,
    settings: Option<Rc<EngineSettings>>,
    lens: Option<Rc<CameraSettings>>,
    works: Option<Rc<Vec<Work>>>,
    link: Link,
    camera: Option<CameraState>,
    stage: Option<StageState>,
    /// The newest list of the game and its works by their number.
    listed: (u32, HashMap<u32, StageSet>),
    /// Raised by every command, so that an answer from before one does not turn it back.
    revision: u64,
    _poll: Task<()>,
}

impl Engine {
    pub fn new(state: Entity<OverlayState>, cx: &mut Context<Self>) -> Self {
        let game_id = state.read(cx).quick().game_id.clone();
        let id = game_id.clone();
        let poll = cx.spawn(async move |this, cx| {
            loop {
                let wanted = this.read_with(cx, |this: &Self, cx| {
                    let page = this.state.read(cx).open_page();
                    (page.filter(|page| matches!(page, Page::Camera | Page::Motion)), this.listed.0, this.revision)
                });
                let Ok((page, known, revision)) = wanted else { break };
                let mut pause = LOOK;
                if let Some(page) = page {
                    let id = id.clone();
                    let answer = task::attempt(move || Ok(ask(&id, page, known))).await.unwrap_or_default();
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
            game_id,
            settings: None,
            lens: None,
            works: None,
            link: Link::Unknown,
            camera: None,
            stage: None,
            listed: Default::default(),
            revision: 0,
            _poll: poll,
        };
        this.read(cx);
        this
    }

    /// Reads the settings and the works again: a page was opened.
    pub fn read(&mut self, cx: &mut Context<Self>) {
        let game_id = self.game_id.clone();
        cx.spawn(async move |this, cx| {
            let read = task::attempt(move || {
                Ok((engine::settings(&game_id), engine::camera(&game_id), engine::works(&game_id)))
            });
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                if let Ok((settings, lens, works)) = read {
                    this.settings = Some(Rc::new(settings));
                    this.lens = Some(Rc::new(lens));
                    this.works = Some(Rc::new(works));
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Returns whether something moves on the page.
    fn receive(&mut self, answer: Answer, revision: u64, cx: &mut Context<Self>) -> bool {
        let Answer { link, camera, stage } = answer;
        self.link = link;
        if revision == self.revision {
            self.camera = camera;
            self.take(stage);
        }
        cx.notify();
        self.camera.as_ref().is_some_and(|camera| camera.on) || self.stage.as_ref().is_some_and(StageState::is_busy)
    }

    fn take(&mut self, mut stage: Option<StageState>) {
        if let Some(stage) = &mut stage
            && let Some(sets) = stage.sets.take()
        {
            self.listed = (stage.library, sets.into_iter().map(|set| (set.index, set)).collect());
        }
        self.stage = stage;
    }

    /// The running game has a feature.
    fn can(&self, word: &str) -> bool {
        matches!(&self.link, Link::Live(status) if status.features.iter().flatten().any(|known| known == word))
    }

    /// The work that plays or played last.
    fn current(&self) -> Option<&StageSet> {
        self.listed.1.get(&self.stage.as_ref()?.work()?)
    }

    /// Why what is on the page does nothing now, for a page that needs `word`.
    fn notice(&self, word: &str) -> Option<Notice> {
        match &self.link {
            Link::Unknown => None,
            Link::Absent => Some(Notice::new(Tone::Neutral, text("overlay.absent"))),
            Link::Silent(reason) => Some(Notice::new(Tone::Warning, reason.clone())),
            Link::Live(_) if self.can(word) => None,
            Link::Live(_) => Some(Notice::new(Tone::Info, text("control.tooOld"))),
        }
    }

    fn fly(&mut self, command: CameraCommand, window: &mut Window, cx: &mut Context<Self>) {
        self.revision += 1;
        let game_id = self.game_id.clone();
        cx.spawn_in(window, async move |this, cx| {
            let answer = task::attempt(move || engine::use_camera(&game_id, command)).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.revision += 1;
                match answer {
                    Ok(camera) => this.camera = Some(camera),
                    Err(error) => say::failed(&error, window, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn play(&mut self, command: StageCommand, window: &mut Window, cx: &mut Context<Self>) {
        self.revision += 1;
        let game_id = self.game_id.clone();
        cx.spawn_in(window, async move |this, cx| {
            let answer = task::attempt(move || engine::stage(&game_id, &command)).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.revision += 1;
                match answer {
                    Ok(stage) => this.take(Some(stage)),
                    Err(error) => say::failed(&error, window, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Where everybody stands after a move.
    fn placed(&mut self, places: Vec<Placed>, cx: &mut Context<Self>) {
        self.revision += 1;
        if let Some(stage) = &mut self.stage {
            stage.places = Some(places);
        }
        cx.notify();
    }

    /// What one sees in the game needs no message; what waits for its next start does.
    fn told(applied: &Applied, window: &mut Window, cx: &mut App) {
        if let Some(note) = &applied.note {
            say::note(note.clone(), window, cx);
        } else if !applied.applied {
            say::done(text("saved"), window, cx);
        }
    }

    fn save<T: Send + 'static>(
        &mut self,
        work: impl FnOnce(&str) -> Result<Saved<T>> + Send + 'static,
        keep: fn(&mut Self, T),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let game_id = self.game_id.clone();
        cx.spawn_in(window, async move |this, cx| {
            let answer = task::attempt(move || work(&game_id)).await;
            let _ = this.update_in(cx, |this, window, cx| {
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

    fn set(&mut self, field: EngineField, value: impl Into<EngineValue>, window: &mut Window, cx: &mut Context<Self>) {
        let change = (field, Some(value.into()));
        let keep = |this: &mut Self, settings| this.settings = Some(Rc::new(settings));
        self.save(move |game_id| engine::set(game_id, &[change]), keep, window, cx);
    }

    fn set_camera(&mut self, field: CameraField, value: impl Into<CameraValue>, window: &mut Window, cx: &mut Context<Self>) {
        let change = (field, value.into());
        let keep = |this: &mut Self, lens| this.lens = Some(Rc::new(lens));
        self.save(move |game_id| engine::set_camera(game_id, &[change]), keep, window, cx);
    }
}

/// A switch for an entry that is on or off in a file. `group` has its text.
fn switch(engine: &Entity<Engine>, field: EngineField, group: &str, settings: &EngineSettings) -> SettingRow {
    let locked = settings.protected(field).is_some();
    let engine = engine.clone();
    SettingRow::new(field.name(), text(&format!("{group}.{}", field.name()))).disabled(locked).control(
        Switch::new(field.name(), settings.is_on(field))
            .disabled(locked)
            .on_change(move |on: &bool, window, cx| engine.update(cx, |engine, cx| engine.set(field, *on, window, cx))),
    )
}

/// What the add-on for Direct3D 12 only reads when the game starts is of no use here.
fn changes_at_once(settings: &EngineSettings) -> bool {
    settings.backend == Backend::Dx11
}

/// What stands on a page before anything was read.
fn placeholder() -> AnyElement {
    let rows = (0..6).map(|_| Skeleton::new().height(px(56.)).corner(radius::CARD));
    div().flex().flex_col().gap(px(8.)).children(rows).into_any_element()
}
