//! Movements of MikuMikuDance: the works, what plays in the game, how it plays, who stands there for it and where.

use std::{collections::HashMap, sync::Arc, time::Duration};

use qaqr_core::{
    api::engine::{self, Applied, CameraField, EngineField, EngineFile, Imported, Phase, Saved, StageCommand, StageSet, StageState, Work},
    error::Result,
    task,
};
use qaqr_ui::{
    placing::{PlaceCommands, PlaceEvent, PlacePanel, Standing},
    prelude::*,
};

use super::{
    faces::FacesPart,
    guests::GuestsPart,
    state::{Engine, Held, keys_button, text, told},
};
use crate::{
    player::player,
    registry::{Head, SettingsPart, groups},
    rows::Rows,
};

/// How often the time is read while something plays.
const LOOK: Duration = Duration::from_millis(500);
const COMMAND: &str = "motion";
/// How many characters dance a motion for one together.
const SQUAD: u32 = 4;

pub struct MotionPage {
    engine: Entity<Engine>,
    works: Option<Vec<Work>>,
    playing: Option<StageState>,
    /// The names of the newest list of the game, which has its own numbers.
    listed: (u32, HashMap<u32, StageSet>),
    guests: Entity<GuestsPart>,
    faces: Entity<FacesPart>,
    stage: Entity<PlacePanel>,
    shown: bool,
    looking: bool,
    /// The settings that are rarely touched show.
    more: bool,
}

/// What a work has, in words.
fn facts(work: &Work) -> String {
    let facts = [
        (work.dancers > 0).then(|| t!("desktop.engine.motion.actors", count = work.dancers)),
        work.camera.then(|| text("motion.hasCamera")),
        work.music.then(|| match work.offset {
            0. => text("motion.hasMusic"),
            seconds => t!("desktop.engine.motion.offset", seconds = format!("{seconds:+}")),
        }),
        (work.contacts > 0).then(|| t!("desktop.works.contacts", count = work.contacts)),
    ];
    facts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

impl MotionPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let engine = Engine::of(window, cx);
        cx.observe(&engine, |page: &mut Self, engine, cx| {
            if !engine.read(cx).can(COMMAND) {
                page.playing = None;
            } else if page.shown {
                page.look(cx);
            }
            page.tell_stage(cx);
        })
        .detach();
        let guests = cx.new(|cx| GuestsPart::new(engine.clone(), cx));
        // Whether there is such a part shows only once the game was asked.
        cx.observe(&guests, |_, _, cx| cx.notify()).detach();
        let faces = cx.new(|cx| FacesPart::new(engine.clone(), cx));
        let stage = Self::panel(engine.read(cx).game_id.clone(), cx);
        Self {
            engine,
            works: None,
            playing: None,
            listed: Default::default(),
            guests,
            faces,
            stage,
            shown: false,
            looking: false,
            more: false,
        }
    }

    fn panel(game_id: String, cx: &mut Context<Self>) -> Entity<PlacePanel> {
        let back = game_id.clone();
        let commands = PlaceCommands {
            put: Arc::new(move |dancer, spot| engine::place(&game_id, dancer, spot)),
            reset: Arc::new(move |dancers| engine::reset_places(&back, dancers)),
        };
        let panel = cx.new(|_| PlacePanel::new(commands).rows(text("motion.placeHint")));
        cx.subscribe(&panel, |page, _, event: &PlaceEvent, cx| match event {
            PlaceEvent::Placed(places) => {
                if let Some(places_now) = page.playing.as_mut().and_then(|state| state.places.as_mut()) {
                    places_now.clone_from(places);
                }
                page.engine.update(cx, |engine, cx| engine.placed(places.clone(), cx));
            }
            PlaceEvent::Failed(error) => Toast::error(error).key("engine-motion").show(cx),
        })
        .detach();
        panel
    }

    /// Who stands where: as the game says while something plays, otherwise as it is saved for the next time. Nothing in
    /// a build that puts nobody elsewhere.
    fn standing(&self, cx: &App) -> Option<Standing> {
        let held = self.engine.read(cx).held(cx)?;
        let playing = self.playing.as_ref().filter(|state| matches!(state.phase, Phase::Playing | Phase::Paused));
        let live = playing.and_then(|state| Some((state.dancing, state.places.clone()?)));
        if live.is_none() && !held.status.support.places {
            return None;
        }
        let is_live = live.is_some();
        let (count, places) = live.unwrap_or_else(|| {
            let most = self.works.iter().flatten().map(|work| work.dancers).max().unwrap_or_default();
            let most = if held.settings.is_on(EngineField::Squad) { most.max(SQUAD) } else { most.max(1) };
            (most, held.settings.places.clone())
        });
        let name = |number| (number, t!("desktop.efmr.motion.place.dancer", number = number));
        Some(Standing { dancers: (1..=count).map(name).collect(), places, live: is_live })
    }

    fn tell_stage(&self, cx: &mut Context<Self>) {
        if let Some(standing) = self.standing(cx) {
            self.stage.update(cx, |panel, cx| panel.show(standing, cx));
        }
    }

    fn game_id(&self, cx: &App) -> String {
        self.engine.read(cx).game_id.clone()
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        let game_id = self.game_id(cx);
        cx.spawn(async move |this, cx| {
            let works = task::attempt(move || Ok(engine::works(&game_id))).await.ok();
            let _ = this.update(cx, |this, cx| {
                this.works = works.or(this.works.take());
                this.tell_stage(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.looking, true) {
            return;
        }
        let game_id = self.game_id(cx);
        cx.spawn(async move |this, cx| {
            loop {
                let Ok(known) = this.read_with(cx, |this: &Self, _| this.listed.0) else { break };
                let id = game_id.clone();
                let answer = task::attempt(move || {
                    let state = engine::stage(&id, &StageCommand::State)?;
                    // The numbers of the works are those of this list.
                    if state.library == known { Ok(state) } else { engine::stage(&id, &StageCommand::List) }
                });
                let state = answer.await.ok();
                let go_on = this.update(cx, |this, cx| {
                    this.receive(state, cx);
                    // A game that plays nothing is looked at with everything else of it.
                    this.looking = this.shown && this.playing.as_ref().is_some_and(StageState::is_busy);
                    this.looking
                });
                if !go_on.unwrap_or(false) {
                    break;
                }
                cx.background_executor().timer(LOOK).await;
            }
        })
        .detach();
    }

    fn receive(&mut self, mut state: Option<StageState>, cx: &mut Context<Self>) {
        if let Some(state) = &mut state
            && let Some(sets) = state.sets.take()
        {
            self.listed = (state.library, sets.into_iter().map(|set| (set.index, set)).collect());
        }
        if self.playing != state {
            self.playing = state;
            self.tell_stage(cx);
            cx.notify();
        }
    }

    fn send(&mut self, command: StageCommand, cx: &mut Context<Self>) {
        let game_id = self.game_id(cx);
        cx.spawn(async move |this, cx| {
            let answer = task::attempt(move || engine::stage(&game_id, &command)).await;
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok(state) => this.receive(Some(state), cx),
                    Err(error) => Toast::error(&error).key("engine-motion").show(cx),
                }
                this.look(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn button(&self, id: &'static str, icon: Lucide, command: StageCommand, cx: &mut Context<Self>) -> IconButton {
        IconButton::new(id, icon, text(&format!("motion.{id}")))
            .on_click(cx.listener(move |page, _, _, cx| page.send(command.clone(), cx)))
    }

    /// The work that plays, by its folder.
    fn current(&self) -> Option<&StageSet> {
        self.listed.1.get(&self.playing.as_ref()?.work()?)
    }

    /// The playable work this many places on, around the end.
    fn beside(&self, step: isize) -> Option<String> {
        let works: Vec<&Work> = self.works.iter().flatten().filter(|work| work.error.is_none()).collect();
        let place = self.current().and_then(|set| works.iter().position(|work| work.id == set.id)).unwrap_or_default();
        let count = isize::try_from(works.len()).ok().filter(|count| *count > 0)?;
        let next = (place as isize + step).rem_euclid(count) as usize;
        works.get(next).map(|work| work.id.clone())
    }

    fn player(&self, state: &StageState, cx: &mut Context<Self>) -> SettingGroup {
        let tokens = cx.tokens().clone();
        let quiet = |words: String| div().py(px(10.)).text_color(tokens.fg3).child(words);
        let name = self.current().map(|set| set.name.clone()).unwrap_or_default();
        let problem = state.problem.as_ref().map(|reason| t!("desktop.engine.motion.failed", reason = reason));
        let problem = problem.map(|problem| Notice::new(Tone::Warning, problem));
        // Without tables there is nothing it could move.
        let blind = (state.tables == 0).then(|| Notice::new(Tone::Info, text("motion.noTables")));
        let cast = match state.rigs {
            0 => text("motion.noRigs"),
            count => t!("desktop.engine.motion.rigs", count = count),
        };
        let stop = self.button("stop", Lucide::Square, StageCommand::Stop, cx);
        match state.phase {
            Phase::Idle => SettingGroup::new(text("motion.idle"))
                .child(quiet(format!("{} · {cast}", text("motion.choose"))))
                .children(problem)
                .children(blind),
            Phase::Loading | Phase::Waiting => {
                let waits = state.phase == Phase::Waiting;
                let row = SettingRow::new("waiting", name)
                    .when(waits, |row| row.description(text("motion.waitingHint")))
                    .control(Spinner::new().color(tokens.accent_text))
                    .control(stop);
                SettingGroup::new(text(if waits { "motion.waiting" } else { "motion.loading" })).child(row).children(blind)
            }
            Phase::Playing | Phase::Paused => {
                let paused = state.phase == Phase::Paused;
                let main = match paused {
                    true => self.button("resume", Lucide::Play, StageCommand::Resume, cx),
                    false => self.button("pause", Lucide::Pause, StageCommand::Pause, cx),
                };
                let turn = |id: &'static str, icon, step, cx: &mut Context<Self>| {
                    let next = self.beside(step);
                    let button = IconButton::new(id, icon, text(&format!("motion.{id}"))).disabled(next.is_none());
                    button.on_click(cx.listener(move |page, _, _, cx| {
                        if let Some(next) = &next {
                            page.send(StageCommand::Play(next.clone()), cx);
                        }
                    }))
                };
                let repeats = state.repeats;
                let controls = [
                    turn("previous", Lucide::SkipBack, -1, cx).into_any_element(),
                    main.filled().into_any_element(),
                    turn("next", Lucide::SkipForward, 1, cx).into_any_element(),
                    stop.into_any_element(),
                    self.button("loop", Lucide::Repeat, StageCommand::Loop(!repeats), cx).active(repeats).into_any_element(),
                    self.button("lead", Lucide::UserRound, StageCommand::LeadNext, cx).into_any_element(),
                ];
                let seek = cx.listener(|page, value: &f64, _, cx| page.send(StageCommand::Seek(*value), cx));
                let who = (state.dancing > 1).then(|| t!("desktop.engine.motion.actors", count = state.dancing));
                SettingGroup::new(text(if paused { "motion.paused" } else { "motion.now" }))
                    .when_some(who, |group, who| group.description(who))
                    .child(player(name, (state.time, state.length), controls, seek, cx))
                    .children(problem)
            }
        }
    }

    /// Does something with the library and says how it went.
    fn change(
        &mut self,
        work: impl FnOnce(&str) -> Result<Applied> + Send + 'static,
        said: impl FnOnce() -> String + 'static,
        cx: &mut Context<Self>,
    ) {
        let page = cx.weak_entity();
        self.engine.update(cx, |engine, cx| {
            let done = move |applied: Applied, cx: &mut App| {
                let _ = page.update(cx, |page, cx| page.read(cx));
                Some(match applied.note {
                    Some(_) => told(&applied),
                    None => Toast::new(said()).success(),
                })
            };
            engine.run(work, done, cx);
        });
    }

    fn import(&mut self, pick: fn(&str) -> Result<Option<Saved<Imported>>>, cx: &mut Context<Self>) {
        let page = cx.weak_entity();
        self.engine.update(cx, |engine, cx| {
            let done = move |imported: Option<Saved<Imported>>, cx: &mut App| {
                let imported = imported?.settings;
                let _ = page.update(cx, |page, cx| page.read(cx));
                let toast = Toast::new(t!("desktop.engine.works.imported", count = imported.works.len())).success();
                Some(match imported.notes.first() {
                    Some(note) => toast.detail(note.clone()).duration(Duration::from_secs(8)),
                    None => toast,
                })
            };
            engine.run(move |game_id| pick(game_id), done, cx);
        });
    }

    fn rename(&self, work: &Work, window: &mut Window, cx: &mut Context<Self>) {
        let name = cx.new(|cx| {
            let mut name = InputState::new(window, cx);
            name.set_value(work.name.clone(), window, cx);
            name
        });
        name.update(cx, |name, cx| name.select_all(window, cx));
        let (focus, shown) = (name.focus_handle(cx), name.clone());
        let (page, id) = (cx.weak_entity(), work.id.clone());
        Dialog::new(text("works.renameTitle"))
            .small()
            .focus(&focus)
            .body_with(move |_, _| TextField::of(&shown))
            .buttons(move |_, cx| {
                let given = name.read(cx).value().trim().to_owned();
                let (page, id) = (page.clone(), id.clone());
                let save = DialogButton::new(t!("common.actions.save")).primary().disabled(given.is_empty());
                let save = save.on_click(move |_, cx| {
                    let (id, name) = (id.clone(), given.clone());
                    let work = move |game_id: &str| engine::rename_work(game_id, &id, &name);
                    let _ = page.update(cx, |page, cx| page.change(work, || text("works.renamed"), cx));
                });
                vec![DialogButton::cancel(), save]
            })
            .open(window, cx);
    }

    fn shift_music(&self, work: &Work, window: &mut Window, cx: &mut Context<Self>) {
        let (seconds, page, id) = (cx.new(|_| work.offset), cx.weak_entity(), work.id.clone());
        let shown = seconds.clone();
        Dialog::new(text("works.offsetTitle"))
            .small()
            .subtitle(work.name.clone())
            .body_with(move |_, cx| {
                let (value, changed) = (*shown.read(cx), shown.clone());
                let field = NumberField::new("offset", value)
                    .range(-3600., 3600.)
                    .step(0.05)
                    .decimals(2)
                    .unit(text("motion.seconds"))
                    .on_change(move |value: &f64, _, cx| changed.update(cx, |seconds, _| *seconds = *value));
                SettingRow::new("offset-row", text("works.setOffset")).description(text("works.offsetHint")).control(field)
            })
            .buttons(move |_, cx| {
                let (page, id, seconds) = (page.clone(), id.clone(), *seconds.read(cx));
                let save = DialogButton::new(t!("common.actions.save")).primary().on_click(move |_, cx| {
                    let id = id.clone();
                    let work = move |game_id: &str| engine::set_work_offset(game_id, &id, seconds);
                    let _ = page.update(cx, |page, cx| page.change(work, || text("works.saved"), cx));
                });
                vec![DialogButton::cancel(), save]
            })
            .open(window, cx);
    }

    fn remove(&self, work: &Work, window: &mut Window, cx: &mut Context<Self>) {
        let (page, id, name) = (cx.weak_entity(), work.id.clone(), work.name.clone());
        Question::new(t!("desktop.engine.works.removeTitle", name = name))
            .detail(text("works.removeDetail"))
            .danger()
            .action(text("works.remove"))
            .then(window, cx, move |_, cx| {
                let work = move |game_id: &str| engine::remove_work(game_id, &id);
                let said = move || t!("desktop.engine.works.removed", name = name);
                let _ = page.update(cx, |page, cx| page.change(work, said, cx));
            });
    }

    fn work(&self, index: usize, work: &Work, live: bool, cx: &mut Context<Self>) -> SettingRow {
        let busy = self.playing.as_ref().is_some_and(StageState::is_busy);
        let current = busy && self.current().is_some_and(|set| set.id == work.id);
        let words = facts(work);
        let mut row = SettingRow::new(("work", index), work.name.clone()).when(!words.is_empty(), |row| row.description(words));
        if let Some(error) = &work.error {
            row = row.note(Tone::Warning, error.clone());
        }
        if live {
            let (words, icon, command) = match current {
                true => ("motion.stop", Lucide::Square, StageCommand::Stop),
                false => ("motion.play", Lucide::Play, StageCommand::Play(work.id.clone())),
            };
            row = row.control(
                Button::new(("play", index), text(words))
                    .small()
                    .icon(icon)
                    .selected(current)
                    .disabled(work.error.is_some() && !current)
                    .on_click(cx.listener(move |page, _, _, cx| page.send(command.clone(), cx))),
            );
        }
        let (page, work) = (cx.weak_entity(), work.clone());
        row.control(IconButton::new(("more", index), Lucide::Ellipsis, t!("common.actions.more")).align_end().menu(move |_, _| {
            let item = |label: &str, icon, act: fn(&Self, &Work, &mut Window, &mut Context<Self>)| {
                let (page, work) = (page.clone(), work.clone());
                MenuItem::new(text(label)).icon(icon).on_click(move |_, window, cx| {
                    let _ = page.update(cx, |page, cx| act(page, &work, window, cx));
                })
            };
            Menu::new()
                .item(item("works.rename", Lucide::Pencil, Self::rename))
                .item(item("works.setOffset", Lucide::Timer, Self::shift_music).disabled(!work.music))
                .separator()
                .item(item("works.remove", Lucide::Trash, Self::remove).danger())
        }))
    }

    fn works(&self, live: bool, cx: &mut Context<Self>) -> SettingGroup {
        let folder = Button::new("import-folder", text("works.importFolder"))
            .small()
            .icon(Lucide::FolderInput)
            .on_click(cx.listener(|page, _, _, cx| page.import(engine::pick_works_folder, cx)));
        let files = Button::new("import-files", text("works.importFiles"))
            .small()
            .icon(Lucide::FilePlus)
            .on_click(cx.listener(|page, _, _, cx| page.import(engine::pick_work_files, cx)));
        let open = IconButton::new("open-works", Lucide::FolderOpen, text("works.openFolder")).small().on_click(cx.listener(
            |page, _, _, cx| page.engine.update(cx, |engine, cx| engine.run(engine::open_works_folder, |(), _| None, cx)),
        ));
        let actions = div().flex().items_center().gap(px(6.)).child(open).child(files).child(folder);
        let group = SettingGroup::new(text("motion.works")).description(text("motion.worksHint")).action(actions);
        match &self.works {
            None => group.child(super::super::placeholder_rows(2)),
            Some(works) if works.is_empty() => {
                group.child(EmptyState::new(Lucide::Music, text("motion.none")).detail(text("motion.noneHint")))
            }
            Some(works) => {
                let rows: Vec<_> = works.iter().enumerate().map(|(index, work)| self.work(index, work, live, cx)).collect();
                group.children(rows)
            }
        }
    }

    /// What only some works need.
    fn more(&self, rows: &Rows<Engine>, held: &Held, cx: &mut Context<Self>) -> Disclosure {
        let paced = held.status.takes(EngineField::Speed);
        let words = EngineField::Cloth.words(held.settings.backend).into_iter().filter(|word| paced || *word != "swing");
        let cloth: Vec<_> = words.map(|word| (word, text(&format!("motion.{word}")))).collect();
        let cloth = rows.choice(EngineField::Cloth, &cloth);
        let cloth = if paced { cloth.description(text("motion.clothSwings")) } else { cloth };
        let toggle = cx.listener(|page, open: &bool, _, cx| {
            page.more = *open;
            cx.notify();
        });
        let entry = Disclosure::new("more", text("motion.more")).open(self.more).on_toggle(toggle);
        if !self.more {
            return entry;
        }
        entry
            .child(cloth)
            .child(rows.switch(EngineField::Legs))
            .when(paced, |more| {
                more.child(rows.percent(EngineField::Stride, [0., 2., 0.05]))
                    .child(rows.percent(EngineField::Spacing, [0.25, 4., 0.05]))
                    .child(rows.slider(EngineField::AudioOffset, [-2000., 2000., 10.], text("motion.milliseconds")))
                    .child(rows.slider(EngineField::Blend, [0., 2., 0.05], text("motion.seconds")))
            })
            .child(rows.slider(EngineField::Fade, [0., 5., 0.1], text("motion.seconds")))
            .child(rows.slider(EngineField::CameraDistance, [0.25, 4., 0.05], text("motion.times")))
            .child(rows.slider(EngineField::CameraHeight, [-2., 2., 0.05], text("motion.metres")))
            .child(rows.slider(EngineField::CameraFov, [-60., 60., 1.], "°"))
    }

    fn settings(&self, rows: &Rows<Engine>, held: &Held, cx: &mut Context<Self>) -> SettingGroup {
        let settings = &held.settings;
        let keys = [
            EngineField::PlayKey,
            EngineField::PauseKey,
            EngineField::PreviousKey,
            EngineField::NextKey,
            EngineField::LeadKey,
            EngineField::DragKey,
            EngineField::GuestsKey,
        ];
        let shown = keys.into_iter().filter_map(|field| {
            let key = settings.key(field)?;
            let name = div().flex().items_center().gap(px(6.)).text_size(text::SMALL);
            Some(name.child(t!(format!("desktop.engine.keys.names.{}", field.name()))).child(Key::new(engine::key_label(&key))))
        });
        let keys = SettingRow::new("motion-keys", text("motion.keys"))
            .control(div().flex().flex_wrap().items_center().gap_x(px(18.)).gap_y(px(8.)).children(shown))
            .control(keys_button());
        // The camera of a work goes through the free camera and its limits.
        let mut camera = rows.switch(EngineField::Camera);
        if settings.is_on(EngineField::Camera) && !held.camera.is_on(CameraField::Enabled) {
            camera = camera.note(Tone::Info, text("motion.cameraOff")).control(
                Button::new("open-camera", text("motion.openCamera"))
                    .small()
                    .on_click(|_, _, cx| session::open(Route::GameSettings(Some("engine-camera".into())), cx)),
            );
        }
        let paced = held.status.takes(EngineField::Speed);
        let faces = rows.switch(EngineField::Faces);
        let faces = if paced { faces.description(text("motion.facesGuessed")) } else { faces };
        SettingGroup::new(text("motion.settings"))
            .child(rows.switch(EngineField::Music))
            .when(settings.is_on(EngineField::Music), |group| {
                group
                    .child(rows.percent(EngineField::Volume, [0., 1., 0.05]))
                    .when(paced, |group| group.child(rows.percent(EngineField::GameVolume, [0., 1., 0.05])))
            })
            .when(paced, |group| group.child(rows.slider(EngineField::Speed, [0.25, 2., 0.05], text("motion.times"))))
            .child(camera)
            .child(rows.switch(EngineField::Loop))
            .child(rows.switch(EngineField::Squad))
            .child(faces)
            .child(rows.switch(EngineField::StopOnMove))
            .child(keys)
            .child(self.more(rows, held, cx))
    }
}

impl SettingsPart for MotionPage {
    fn head(&mut self, head: Head, _: &mut Window, cx: &mut Context<Self>) -> Head {
        Engine::bar(&self.engine, head, "motion", cx)
    }

    fn shown(&mut self, shown: bool, _: Option<SharedString>, _: &mut Window, cx: &mut Context<Self>) {
        self.shown = shown;
        self.guests.update(cx, |guests, _| guests.show(shown));
        self.engine.update(cx, |engine, cx| engine.show(shown, cx));
        self.faces.update(cx, |faces, cx| faces.show(shown, cx));
        if shown {
            self.read(cx);
        }
    }
}

impl Render for MotionPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(instead) = Engine::instead(&self.engine, |status| status.support.motion, COMMAND, cx) {
            return groups().child(instead);
        }
        let engine = self.engine.read(cx);
        let (live, running) = (engine.can(COMMAND), engine.is_running());
        let Some(held) = engine.held(cx).cloned() else { return groups() };
        let rows = Rows::new(&self.engine, &held.settings, "motion");
        let on = held.settings.is_on(EngineField::Stage);
        let player = match &self.playing {
            _ if !on => None,
            Some(state) if live => Some(self.player(state, cx).into_any_element()),
            _ if !running => Some(Notice::new(Tone::Neutral, text("motion.notRunning")).into_any_element()),
            _ => None,
        };
        // Whoever was asked to come can be sent away with the movements off as well.
        let has_guests = held.settings.doubles() > 0 || held.settings.guests().next().is_some();
        let guests = ((on || has_guests) && self.guests.read(cx).is_offered(cx)).then(|| self.guests.clone());
        let files: &[EngineFile] = if guests.is_some() { &[EngineFile::Stage, EngineFile::Game] } else { &[EngineFile::Stage] };
        groups()
            .children(Engine::notes(&self.engine, files, COMMAND, cx))
            .child(SettingGroup::new("").child(rows.switch(EngineField::Stage)))
            .children(player)
            .child(self.works(live && on, cx))
            .when(on, |page| page.child(self.settings(&rows, &held, cx)))
            .children(guests)
            .when(on, |page| {
                let stage = self.standing(cx).map(|_| self.stage.clone());
                page.children(stage).child(self.faces.clone())
            })
    }
}
