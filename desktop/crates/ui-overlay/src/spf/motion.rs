//! Movements: what plays, and the works to choose from.

use qaqr_core::{
    api::spf::{self, MotionCommand, MotionSet, MotionState, Playing, SpfField, SpfSettings},
    task,
};
use qaqr_ui::prelude::*;

use super::{Spf, clock, placeholder, switch, text};
use crate::{
    chrome::{self, BUTTON},
    say,
    state::OverlayState,
};

const SPEEDS: [f64; 5] = [0.5, 0.75, 1., 1.25, 1.5];
const MOST_DANCERS: u32 = 4;
const ROW: Pixels = px(56.);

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

    fn command(&self, command: MotionCommand) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let spf = self.spf.clone();
        move |_, window, cx| spf.update(cx, |spf, cx| spf.play(command.clone(), window, cx))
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
        let button = |id: &'static str, symbol: Lucide, label: &str, command: MotionCommand| {
            IconButton::new(id, symbol, text(&format!("motion.{label}"))).size(BUTTON).on_click(self.command(command))
        };
        let main = match state.state {
            Playing::Playing => button("pause", Lucide::Pause, "pause", MotionCommand::Pause),
            _ => button("resume", Lucide::Play, "resume", MotionCommand::Resume),
        };
        let length = state.length.max(0.1);
        let place = Slider::new("motion-place", state.time.clamp(0., length))
            .range(0., length)
            .step(0.1)
            .format(move |value| format!("{} / {}", clock(value), clock(length)))
            .disabled(state.loading)
            .on_commit(self.send(|value: &f64| MotionCommand::Seek(*value)));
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
        let has_others = count > 1;
        group.child(
            div()
                .py(px(10.))
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(text::LARGE)
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(state.name.clone().unwrap_or_default()),
                        )
                        .when(state.loading, |row| row.child(Spinner::new().color(tokens.accent_text)))
                        .when(state.actors > 1, |row| row.child(Badge::new(t!("desktop.spf.motion.actors", count = state.actors)))),
                )
                .child(place)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(6.))
                        .child(button("previous", Lucide::SkipBack, "previous", MotionCommand::Previous).disabled(!has_others))
                        .child(main.filled().size(px(44.)))
                        .child(button("next", Lucide::SkipForward, "next", MotionCommand::Next).disabled(!has_others))
                        .child(button("stop", Lucide::Square, "stop", MotionCommand::Stop)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(icon(Lucide::Music, px(16.), tokens.fg2))
                        .child(div().flex_1().min_w_0().child(volume))
                        .child(speeds),
                )
                .children(state.problem.clone().map(|problem| Notice::new(Tone::Warning, problem))),
        )
    }

    fn work(&self, set: &MotionSet, playing: Option<&MotionState>, live: bool, dancers: u32, tokens: &Tokens) -> impl IntoElement + use<> {
        let is_on = playing.is_some_and(|state| (state.state != Playing::Idle || state.loading) && state.set == Some(set.index));
        let facts = [
            (set.actors > 0).then(|| t!("desktop.spf.motion.actors", count = set.actors)),
            set.camera.then(|| text("motion.hasCamera")),
            set.music.then(|| text("motion.hasMusic")),
            set.seconds.map(clock),
        ];
        let facts: Vec<String> = facts.into_iter().flatten().collect();
        let (note, color) = match &set.error {
            Some(error) => (error.clone(), tokens.warning),
            None => (facts.join(" · "), tokens.fg2),
        };
        // A motion for one can be danced by several of the team.
        let actors = (set.actors == 1 && dancers > 1).then_some(dancers);
        let play = MotionCommand::Play { set: set.index, actors };
        let can = live && set.error.is_none();
        div()
            .id(("work", set.index as usize))
            .min_h(ROW)
            .pl(px(12.))
            .pr(px(10.))
            .flex()
            .items_center()
            .gap(px(10.))
            .rounded(radius::CARD)
            .bg(if is_on { tokens.accent_soft2 } else { tokens.control })
            .when(can, |row| row.cursor_pointer().hover(|style| style.bg(tokens.control_hover)).on_click(self.command(play)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().when(is_on, |name| name.font_weight(FontWeight::SEMIBOLD)).child(set.name.clone()))
                    .when(!note.is_empty(), |words| {
                        words.child(div().truncate().text_size(text::SMALL).text_color(color).child(note))
                    }),
            )
            .when(can, |row| {
                let color = if is_on { tokens.accent_text } else { tokens.fg2 };
                row.child(icon(if is_on { Lucide::Music } else { Lucide::Play }, px(18.), color))
            })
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
        if sets.sets.is_empty() {
            return EmptyState::new(Lucide::Music, text("motion.none")).detail(text("motion.noneHint")).action(open).into_any_element();
        }
        let query = self.query.trim().to_lowercase();
        let shown = sets.sets.iter().filter(|set| query.is_empty() || set.name.to_lowercase().contains(&query));
        let dancers = settings.number(SpfField::MotionDancers).unwrap_or(1.) as u32;
        let rows: Vec<_> = shown.map(|set| self.work(set, spf.motion.as_ref(), live, dancers, tokens)).collect();
        let is_long = sets.sets.len() > 8;
        let page = cx.weak_entity();
        let search = is_long.then(|| {
            SearchField::new("work-search", self.query.clone()).placeholder(t!("desktop.overlay.spf.searchWorks")).on_change(
                move |query: &SharedString, _, cx| {
                    let _ = page.update(cx, |page, cx| {
                        page.query = query.clone();
                        cx.notify();
                    });
                },
            )
        });
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(
                        div().flex_1().text_size(text::LARGE).font_weight(FontWeight::SEMIBOLD).child(text("motion.works")),
                    )
                    .child(open),
            )
            .children(search)
            .when(rows.is_empty(), |list| list.child(EmptyState::new(Lucide::SearchX, t!("common.status.noResults"))))
            .children(rows)
            .into_any_element()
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
