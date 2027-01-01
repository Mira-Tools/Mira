//! Movements of MikuMikuDance: the works in their folder, what plays in the game, and how it plays.

use std::time::Duration;

use qaqr_core::{
    api::spf::{self, MotionCommand, MotionSet, MotionSets, MotionState, Playing, SpfField, SpfFile, SpfSettings},
    task,
};
use qaqr_ui::{label::Key, prelude::*};

use super::{
    keys::keys_button,
    rows::Rows,
    state::{Spf, text},
};
use crate::{
    registry::{Head, SettingsPart, groups},
    status::handler,
};

/// How often the time is read while something plays.
const LOOK: Duration = Duration::from_millis(500);
const COMMAND: &str = "motion";
/// Where the face gets its expressions from.
const EXPRESSIONS: [&str; 4] = ["auto", "morphs", "bones", "off"];
const SPEEDS: [f64; 5] = [0.5, 0.75, 1., 1.25, 1.5];

/// `3:21`.
fn clock(seconds: f64) -> String {
    let seconds = seconds.max(0.) as u64;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

pub struct MotionPage {
    spf: Entity<Spf>,
    sets: Option<MotionSets>,
    playing: Option<MotionState>,
    shown: bool,
    looking: bool,
    /// The running game had movements the last time.
    was_live: bool,
    /// The settings that are rarely touched show.
    more: bool,
}

impl MotionPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let spf = Spf::of(window, cx);
        cx.observe(&spf, |page: &mut Self, spf, cx| {
            // The game lists the works itself once it runs.
            let live = spf.read(cx).can(COMMAND);
            if page.shown && live != page.was_live {
                page.was_live = live;
                page.read(cx);
            }
            if live {
                page.look(cx);
            } else {
                page.playing = None;
            }
        })
        .detach();
        Self { spf, sets: None, playing: None, shown: false, looking: false, was_live: false, more: false }
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let sets = task::attempt(|| Ok(spf::motion_sets())).await.ok();
            let scanning = this.update(cx, |this, cx| {
                this.sets = sets.or(this.sets.take());
                cx.notify();
                this.shown && this.sets.as_ref().is_some_and(|sets| sets.scanning)
            });
            // The game still reads how long they are.
            if scanning.unwrap_or(false) {
                cx.background_executor().timer(LOOK * 3).await;
                let _ = this.update(cx, |this, cx| this.read(cx));
            }
        })
        .detach();
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.looking, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                let state = task::attempt(|| spf::motion(&MotionCommand::State)).await.ok();
                let go_on = this.update(cx, |this, cx| {
                    if this.playing != state {
                        this.playing = state;
                        cx.notify();
                    }
                    // A game that plays nothing is looked at with everything else of it.
                    let plays = this.playing.as_ref().is_some_and(|state| state.state != Playing::Idle);
                    this.looking = this.shown && plays;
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

    fn send(&mut self, command: MotionCommand, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let answer = task::attempt(move || spf::motion(&command)).await;
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok(state) => this.playing = Some(state),
                    Err(error) => Toast::error(&error).key("spf-motion").show(cx),
                }
                this.look(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn button(&self, id: &'static str, icon: Lucide, label: &str, command: MotionCommand, cx: &mut Context<Self>) -> IconButton {
        IconButton::new(id, icon, text(&format!("motion.{label}")))
            .on_click(cx.listener(move |page, _, _, cx| page.send(command.clone(), cx)))
    }

    fn player(&self, state: &MotionState, cx: &mut Context<Self>) -> SettingGroup {
        let tokens = cx.tokens().clone();
        let paused = state.state == Playing::Paused;
        let title = text(match state.state {
            Playing::Idle => "motion.idle",
            Playing::Playing => "motion.now",
            Playing::Paused => "motion.nowPaused",
        });
        let group = SettingGroup::new(title);
        if state.state == Playing::Idle {
            let words = match state.ending() {
                None => text("motion.choose"),
                Some(reason) => t!("desktop.spf.motion.stopped", reason = reason),
            };
            return group.child(div().py(px(10.)).text_color(tokens.fg3).child(words));
        }
        let length = state.length.max(0.1);
        let place = Slider::new("motion-place", state.time.clamp(0., length))
            .range(0., length)
            .step(0.1)
            .plain()
            .format(clock)
            .on_commit(cx.listener(|page, value: &f64, _, cx| page.send(MotionCommand::Seek(*value), cx)));
        let main = match paused {
            true => self.button("resume", Lucide::Play, "resume", MotionCommand::Resume, cx),
            false => self.button("pause", Lucide::Pause, "pause", MotionCommand::Pause, cx),
        };
        let own = (!SPEEDS.contains(&state.speed)).then_some(state.speed);
        let speeds = SPEEDS.into_iter().chain(own).fold(
            Select::new("motion-speed", state.speed).small().width(px(84.)),
            |speeds, speed| speeds.option(speed, format!("{speed}×")),
        );
        let speeds = speeds.on_change(cx.listener(|page, speed: &f64, _, cx| page.send(MotionCommand::Speed(*speed), cx)));
        group.child(
            div()
                .py(px(10.))
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(state.name.clone().unwrap_or_default()))
                        .child(self.button("previous", Lucide::SkipBack, "previous", MotionCommand::Previous, cx))
                        .child(main.filled())
                        .child(self.button("next", Lucide::SkipForward, "next", MotionCommand::Next, cx))
                        .child(self.button("stop", Lucide::Square, "stop", MotionCommand::Stop, cx))
                        .child(speeds),
                )
                .child(
                    div().flex().items_center().gap(px(12.)).child(div().flex_1().child(place)).child(
                        div().text_size(text::SMALL).text_color(tokens.fg3).child(format!("{} / {}", clock(state.time), clock(length))),
                    ),
                )
                .children(state.problem.clone().map(|problem| Notice::new(Tone::Warning, problem))),
        )
    }

    fn work(&self, set: &MotionSet, live: bool, cx: &mut Context<Self>) -> SettingRow {
        let index = set.index;
        let current = self.playing.as_ref().is_some_and(|state| state.state != Playing::Idle && state.set == Some(index));
        let facts = [
            (set.actors > 0).then(|| t!("desktop.spf.motion.actors", count = set.actors)),
            set.camera.then(|| text("motion.hasCamera")),
            set.music.then(|| text("motion.hasMusic")),
            set.seconds.map(clock),
        ];
        let facts: Vec<_> = facts.into_iter().flatten().collect();
        let mut row = SettingRow::new(("work", index as usize), set.name.clone())
            .when(!facts.is_empty(), |row| row.description(facts.join(" · ")));
        if let Some(error) = &set.error {
            row = row.note(Tone::Warning, error.clone());
        }
        if !live {
            return row;
        }
        row.control(
            Button::new(("play", index as usize), text("motion.play")).small().icon(Lucide::Play).selected(current).disabled(set.error.is_some()).on_click(
                cx.listener(move |page, _, _, cx| page.send(MotionCommand::Play { set: index, actors: None }, cx)),
            ),
        )
    }

    fn works(&self, settings: &SpfSettings, live: bool, cx: &mut Context<Self>) -> SettingGroup {
        let own = !settings.word(SpfField::MotionFolder).is_empty();
        let spf = self.spf.downgrade();
        let after = |page: &mut Self, cx: &mut Context<Self>| page.read(cx);
        let folder = self.sets.as_ref().map(|sets| sets.folder.clone());
        let mut place = PathRow::new("works-folder", text("motion.folder"), folder.as_deref())
            .on_open(handler(cx, |page: &mut Self, _, cx| {
                page.spf.update(cx, |spf, cx| spf.run(spf::open_motion_folder, |()| None, cx));
            }))
            .on_choose(handler(cx, move |page: &mut Self, _, cx| {
                cx.spawn(async move |this, cx| {
                    let answer = task::attempt(spf::choose_motion_folder).await;
                    let _ = this.update(cx, |page, cx| {
                        match answer {
                            Ok(Some(saved)) => Spf::told(&saved.applied).key("spf-saved").show(cx),
                            Ok(None) => {}
                            Err(error) => Toast::error(&error).key("spf-saved").show(cx),
                        }
                        page.spf.update(cx, |spf, cx| spf.refresh(cx));
                        after(page, cx);
                    });
                })
                .detach();
                let _ = page;
            }));
        if own {
            place = place.action(Button::new("own-folder", text("motion.resetFolder")).small().on_click(cx.listener(
                move |page, _, _, cx| {
                    let work = || spf::set(&[(SpfField::MotionFolder, None)]);
                    let _ = spf.update(cx, |spf, cx| spf.run(work, |saved| Some(Spf::told(&saved.applied)), cx));
                    // The list follows once the folder is saved.
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(Duration::from_millis(300)).await;
                        let _ = this.update(cx, |page, cx| page.read(cx));
                    })
                    .detach();
                    let _ = page;
                },
            )));
        }
        let group = SettingGroup::new(text("motion.works")).description(text("motion.worksHint")).child(place);
        match &self.sets {
            None => group.child(super::super::placeholder_rows(2)),
            Some(sets) if sets.sets.is_empty() => {
                group.child(EmptyState::new(Lucide::Music, text("motion.none")).detail(text("motion.noneHint")))
            }
            Some(sets) => group.children(sets.sets.iter().map(|set| self.work(set, live, cx)).collect::<Vec<_>>()),
        }
    }

    /// What only some works need.
    fn more(&self, rows: &Rows, cx: &mut Context<Self>) -> Disclosure {
        let expressions = EXPRESSIONS.map(|word| (word, text(&format!("motion.faces.{word}"))));
        let toggle = cx.listener(|page, open: &bool, _, cx| {
            page.more = *open;
            cx.notify();
        });
        let entry = Disclosure::new("more", text("motion.more")).open(self.more).on_toggle(toggle);
        if !self.more {
            return entry;
        }
        entry
            .child(rows.slider(SpfField::MotionScale, [0., 5., 0.1], text("picture.times")))
            .child(rows.slider(SpfField::MotionSpacing, [0., 10., 0.1], text("motion.metres")))
            .child(rows.slider(SpfField::MotionCameraDistance, [0.1, 10., 0.1], text("picture.times")))
            .child(rows.slider(SpfField::MotionCameraHeight, [-5., 5., 0.1], text("motion.metres")))
            .child(rows.slider(SpfField::MotionCameraFov, [-60., 60., 1.], "°"))
            .child(rows.choice(SpfField::MotionExpressions, &expressions))
            .child(rows.slider(SpfField::MotionFade, [0., 5., 0.1], text("motion.seconds")))
    }

    fn settings(&self, rows: &Rows, settings: &SpfSettings, cx: &mut Context<Self>) -> SettingGroup {
        let keys = [SpfField::MotionPlayKey, SpfField::MotionStopKey, SpfField::MotionPreviousKey, SpfField::MotionNextKey];
        let shown = keys.into_iter().filter_map(|field| {
            let key = settings.key(field)?;
            Some(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(text::SMALL)
                    .child(spf::setting_label(field))
                    .child(Key::new(key.label())),
            )
        });
        let keys = SettingRow::new("motion-keys", text("motion.keys"))
            .control(div().flex().flex_wrap().items_center().gap_x(px(18.)).gap_y(px(8.)).children(shown))
            .control(keys_button("motion"));
        let music = settings.is_on(SpfField::MotionMusic);
        // A value from the file can be beyond what anybody hears.
        let offset = settings.number(SpfField::MotionOffset).unwrap_or_default().abs().max(1000.);
        let dancers = settings.number(SpfField::MotionDancers).unwrap_or(1.);
        let spf = self.spf.downgrade();
        let dancers = (1..=4)
            .fold(Segmented::new("dancers", dancers), |choices, count| choices.option(f64::from(count), count.to_string()))
            .on_change(move |count: &f64, _, cx| {
                let count = *count;
                let _ = spf.update(cx, |spf, cx| spf.set(SpfField::MotionDancers, count, cx));
            });
        let dancers = SettingRow::new("dancers", text("motion.dancers")).description(text("motion.dancersHint")).control(dancers);
        SettingGroup::new(text("motion.settings"))
            .child(rows.switch(SpfField::MotionMusic))
            .when(music, |group| group.child(rows.percent(SpfField::MotionVolume, [0., 1., 0.05])))
            .child(rows.switch(SpfField::MotionCamera))
            .child(rows.switch(SpfField::MotionLoop))
            .child(dancers)
            .child(rows.switch(SpfField::MotionCloth))
            .child(rows.switch(SpfField::MotionStopOnMove))
            .child(rows.switch(SpfField::MotionStopInFight))
            .child(rows.slider(SpfField::MotionOffset, [-offset, offset, 10.], "ms"))
            .child(keys)
            .child(self.more(rows, cx))
    }
}

impl SettingsPart for MotionPage {
    fn head(&mut self, head: Head, _: &mut Window, cx: &mut Context<Self>) -> Head {
        Spf::bar(&self.spf, head, "motion", cx)
    }

    fn shown(&mut self, shown: bool, _: Option<SharedString>, _: &mut Window, cx: &mut Context<Self>) {
        self.shown = shown;
        self.spf.update(cx, |spf, cx| spf.show(shown, cx));
        if shown {
            self.read(cx);
        }
    }
}

impl Render for MotionPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(instead) = Spf::instead(&self.spf, cx) {
            return groups().child(instead);
        }
        let spf = self.spf.read(cx);
        let (live, connected) = (spf.can(COMMAND), spf.live().is_some_and(|live| !live.features.is_old()));
        let Some(held) = spf.held(cx).cloned() else { return groups() };
        let rows = Rows::new(&self.spf, &held.settings, "motion");
        let on = held.settings.is_on(SpfField::Motion);
        let player = match &self.playing {
            Some(state) if live && on => Some(self.player(state, cx).into_any_element()),
            _ if !on => None,
            _ if connected && !live => Some(Notice::new(Tone::Info, text("motion.unsupported")).into_any_element()),
            _ if !live => Some(Notice::new(Tone::Neutral, text("motion.notRunning")).into_any_element()),
            _ => None,
        };
        groups()
            .children(Spf::notes(&self.spf, &[SpfFile::Motion], cx))
            .child(SettingGroup::new("").child(rows.switch(SpfField::Motion)))
            .children(player)
            .child(self.works(&held.settings, live && on, cx))
            .children(on.then(|| self.settings(&rows, &held.settings, cx)))
    }
}

