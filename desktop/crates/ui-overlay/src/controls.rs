//! What the loaded Mods offer themselves: the buttons, sliders and keys of their menus, used
//! without leaving this window. The game is asked when the page opens, after each use, and while an
//! animation plays that tells its place. A Mod can have hundreds of them, so only what shows is drawn.

use std::{collections::HashSet, time::Duration};

use gpui_kit::{ListAlignment, ListState, list};
use qaqr_core::{
    api::{
        overlay::{self as api, ControlGroup, ControlItem, ControlKind, ControlUse, KeyTrigger, ModControls, UseKind},
        spf_mods,
    },
    task,
};
use qaqr_ui::{label::tooltip, prelude::*, surface::hairline};

use crate::{
    chrome::{self, BUTTON, DOCK},
    say,
    state::{OverlayState, StateEvent},
    view::Page,
};

/// With more controls than this, only the Mods somebody on screen wears start open.
const OPEN_AT_ONCE: usize = 60;
const FOLLOW: Duration = Duration::from_secs(1);
/// Stands for a whole Mod where the place of a control does.
const WHOLE: usize = usize::MAX;

/// A line of the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Line {
    Hidden,
    Note(usize),
    Mod(usize),
    /// The part of the Mod that begins with this control.
    Part(usize, usize),
    /// The numbers of the Mod, which begin with this control and are folded.
    Values(usize, usize),
    Control(usize, usize),
    Refresh,
}

/// What a Mod keeps in variables, which one seldom sets by hand.
fn is_value(item: &ControlItem) -> bool {
    item.target.is_variable()
}

fn lines(
    controls: &ModControls,
    is_open: impl Fn(&ControlGroup) -> bool,
    shows_values: impl Fn(&ControlGroup) -> bool,
) -> Vec<Line> {
    let mut lines = Vec::new();
    lines.extend(controls.hidden.then_some(Line::Hidden));
    lines.extend((0..controls.notes.len()).map(Line::Note));
    for (index, group) in controls.groups.iter().enumerate() {
        lines.push(Line::Mod(index));
        if !is_open(group) {
            continue;
        }
        let mut part: &[String] = &[];
        for (item, control) in group.items.iter().enumerate() {
            if control.section != part {
                part = &control.section;
                let head = if is_value(control) { Line::Values(index, item) } else { Line::Part(index, item) };
                lines.extend((!part.is_empty()).then_some(head));
            }
            if !is_value(control) || shows_values(group) {
                lines.push(Line::Control(index, item));
            }
        }
    }
    lines.push(Line::Refresh);
    lines
}

/// Something plays whose place moves on.
fn moves(controls: &ModControls) -> bool {
    let playing = |item: &ControlItem| matches!(item.kind, ControlKind::Animation { active: true, paused: false, place: Some(_), .. });
    !controls.hidden && controls.groups.iter().any(|group| !group.paused && group.items.iter().any(playing))
}

pub struct ControlsPage {
    state: Entity<OverlayState>,
    controls: Option<ModControls>,
    error: Option<SharedString>,
    /// The control that was used last, while the game answers.
    using: Option<(usize, usize)>,
    reading: Option<Task<()>>,
    /// Mods that were opened or closed by hand.
    turned: HashSet<String>,
    /// Mods whose numbers show.
    values: HashSet<String>,
    lines: Vec<Line>,
    list: ListState,
    _follow: Task<()>,
}

impl ControlsPage {
    pub fn new(state: Entity<OverlayState>, cx: &mut Context<Self>) -> Self {
        cx.subscribe(&state, |this, state, event: &StateEvent, cx| match event {
            // What is listed belongs to scripts that may be reloaded meanwhile.
            StateEvent::Hidden => (this.controls, this.error) = (None, None),
            StateEvent::Reloaded => this.read(cx),
            StateEvent::Paused if state.read(cx).open_page() == Some(Page::Controls) => this.read(cx),
            _ => {}
        })
        .detach();
        let follow = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(FOLLOW).await;
                let followed = this.update(cx, |this: &mut Self, cx| {
                    let is_idle = this.using.is_none() && this.reading.is_none();
                    let is_open = this.state.read(cx).open_page() == Some(Page::Controls);
                    if is_open && is_idle && this.controls.as_ref().is_some_and(moves) {
                        this.read(cx);
                    }
                });
                if followed.is_err() {
                    break;
                }
            }
        });
        Self {
            state,
            controls: None,
            error: None,
            using: None,
            reading: None,
            turned: HashSet::new(),
            values: HashSet::new(),
            lines: Vec::new(),
            list: ListState::new(0, ListAlignment::Top, px(300.)),
            _follow: follow,
        }
    }

    fn is_open(&self, group: &ControlGroup) -> bool {
        let count: usize = self.controls.iter().flat_map(|controls| &controls.groups).map(|group| group.items.len()).sum();
        let starts_open = count <= OPEN_AT_ONCE || group.present == Some(true);
        starts_open != self.turned.contains(&group.id)
    }

    /// Lays the page out for the controls as they are now. What one looks at stays where it is.
    fn arrange(&mut self, cx: &mut Context<Self>) {
        let shows_values = |group: &ControlGroup| self.values.contains(&group.id);
        let lines = self.controls.as_ref().map(|controls| lines(controls, |group| self.is_open(group), shows_values));
        let lines = lines.unwrap_or_default();
        if lines.len() == self.lines.len() {
            self.list.remeasure();
        } else {
            let top = self.list.logical_scroll_top();
            self.list.reset(lines.len());
            self.list.scroll_to(top);
        }
        self.lines = lines;
        cx.notify();
    }

    fn turn(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.turned.remove(id) {
            self.turned.insert(id.to_owned());
        }
        self.arrange(cx);
    }

    fn turn_values(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.values.remove(id) {
            self.values.insert(id.to_owned());
        }
        self.arrange(cx);
    }

    /// Asks the game again. What was listed stays meanwhile.
    pub fn read(&mut self, cx: &mut Context<Self>) {
        self.reading = Some(cx.spawn(async move |this, cx| {
            let result = task::attempt(api::get_mod_controls).await;
            let _ = this.update(cx, |this, cx| {
                this.reading = None;
                match result {
                    Ok(controls) => (this.controls, this.error) = (Some(controls), None),
                    Err(error) => (this.controls, this.error) = (None, Some(error.to_string().into())),
                }
                this.arrange(cx);
            });
        }));
        cx.notify();
    }

    fn refresh(&self, label: String, cx: &mut Context<Self>) -> Button {
        Button::new("controls-again", label)
            .icon(Lucide::RotateCw)
            .loading(self.reading.is_some())
            .on_click(cx.listener(|this, _, _, cx| this.read(cx)))
    }

    fn apply(&mut self, place: (usize, usize), action: ControlUse, window: &mut Window, cx: &mut Context<Self>) {
        if self.using.is_some() {
            return;
        }
        self.using = Some(place);
        cx.notify();
        let group = self.controls.as_ref().and_then(|controls| controls.groups.get(place.0)).filter(|_| place.1 == WHOLE);
        let (title, folder) = group.map(|group| (group.title.clone(), group.folder.clone())).unwrap_or_default();
        let how = action.how;
        cx.spawn_in(window, async move |this, cx| {
            let result = task::attempt(move || {
                // No pause takes back what the packages of a Mod replace.
                let stays = how == UseKind::Pause && folder.is_some_and(|folder| spf_mods::replaces_files(&folder));
                Ok((api::use_mod_control(&action)?, stays))
            });
            let result = result.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.using = None;
                match result {
                    Ok((used, stays)) => {
                        this.controls = Some(used.controls);
                        this.state.update(cx, |_, cx| cx.emit(StateEvent::ControlUsed));
                        let done = match (place.1 == WHOLE, how) {
                            (true, UseKind::Reset) => t!("desktop.spf.mods.reset", name = title),
                            (true, UseKind::Pause) => t!("desktop.spf.mods.paused", name = title),
                            (true, _) => t!("desktop.spf.mods.resumed", name = title),
                            (false, _) => t!("overlay.controls.applied"),
                        };
                        match used.refused {
                            Some(reason) => say::note(reason, window, cx),
                            None if stays => {
                                let toast = Toast::new(done).success().detail(t!("desktop.spf.mods.packagesStay"));
                                toast.duration(Duration::from_secs(8)).show_in(window, cx);
                            }
                            None => say::done(done, window, cx),
                        }
                    }
                    Err(error) => {
                        this.controls = None;
                        this.error = Some(error.to_string().into());
                    }
                }
                this.arrange(cx);
            });
        })
        .detach();
    }

    /// The name of a Mod, with what can be done to all of it.
    fn head(&self, index: usize, group: &ControlGroup, cx: &mut Context<Self>) -> AnyElement {
        let tokens = cx.tokens().clone();
        let id = |name: &str| ElementId::Name(format!("{name}-{}", group.id).into());
        let is_open = self.is_open(group);
        let waits = self.using == Some((index, WHOLE));
        let run = |how: UseKind| {
            let action = group.whole.clone().map(|target| ControlUse { target, how });
            cx.listener(move |this, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                if let Some(action) = &action {
                    this.apply((index, WHOLE), action.clone(), window, cx);
                }
            })
        };
        let has_whole = group.whole.is_some();
        let (symbol, label, how) = match group.paused {
            true => (Lucide::Eye, t!("desktop.spf.mods.resume"), UseKind::Resume),
            false => (Lucide::EyeOff, t!("desktop.spf.mods.pause"), UseKind::Pause),
        };
        let turned = group.id.clone();
        div()
            .id(id("mod"))
            .mt(px(if index == 0 { 0. } else { 14. }))
            .h(px(40.))
            .flex()
            .items_center()
            .gap(px(4.))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.turn(&turned, cx)))
            .child(icon(if is_open { Lucide::ChevronDown } else { Lucide::ChevronRight }, px(16.), tokens.fg3))
            .child(
                div()
                    .id(id("title"))
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(text::LARGE)
                    .font_weight(FontWeight::SEMIBOLD)
                    .tooltip(tooltip(group.title.clone()))
                    .child(group.title.clone()),
            )
            .when(group.paused, |row| row.child(Badge::new(t!("desktop.overlay.spf.paused"))))
            .when(group.present == Some(true) && !group.paused, |row| {
                row.child(Badge::mark(Lucide::Eye, t!("overlay.activity.detected")).tone(Tone::Success))
            })
            .when(!is_open, |row| {
                row.child(div().flex_none().text_size(text::SMALL).text_color(tokens.fg3).child(group.items.len().to_string()))
            })
            .when(has_whole, |row| {
                row.child(
                    IconButton::new(id("reset"), Lucide::RotateCcw, t!("desktop.spf.mods.resetChoices"))
                        .size(BUTTON)
                        .disabled(group.changed == Some(false) || group.paused || self.using.is_some())
                        .on_click(run(UseKind::Reset)),
                )
                .child(
                    IconButton::new(id("pause"), symbol, label)
                        .size(BUTTON)
                        .active(group.paused)
                        .loading(waits)
                        .disabled(self.using.is_some() && !waits)
                        .on_click(run(how)),
                )
            })
            .into_any_element()
    }

    fn line(&mut self, index: usize, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let tokens = cx.tokens().clone();
        let (Some(line), Some(controls)) = (self.lines.get(index).copied(), &self.controls) else { return div().into_any_element() };
        let of = |group: usize, item: usize| controls.groups.get(group).and_then(|group| group.items.get(item));
        let content = match line {
            Line::Hidden => {
                let state = self.state.clone();
                let show = Button::new("show-again", t!("desktop.overlay.spf.resume"))
                    .small()
                    .on_click(move |_, window, cx| state.update(cx, |state, cx| state.toggle_pause(window, cx)));
                let notice = Notice::new(Tone::Info, t!("overlay.controls.hiddenNote")).action(show);
                div().pb(px(10.)).child(notice).into_any_element()
            }
            Line::Note(index) => {
                let note = controls.notes.get(index).cloned().unwrap_or_default();
                div().pb(px(10.)).child(Notice::new(Tone::Info, note)).into_any_element()
            }
            Line::Mod(index) => controls.groups.get(index).map(|group| self.head(index, group, cx)).unwrap_or_else(|| div().into_any_element()),
            Line::Part(group, item) => {
                let part = of(group, item).map(|item| item.section.join(" › ")).unwrap_or_default();
                div().pt(px(12.)).pb(px(4.)).text_size(text::SMALL).text_color(tokens.fg3).child(part).into_any_element()
            }
            Line::Values(group, item) => match controls.groups.get(group) {
                Some(own) => {
                    let (id, is_open) = (own.id.clone(), self.values.contains(&own.id));
                    let title = own.items.get(item).map(|item| item.section.join(" › ")).unwrap_or_default();
                    let count = own.items.iter().filter(|item| is_value(item)).count();
                    let tokens = &tokens;
                    div()
                        .id(ElementId::Name(format!("values-{id}").into()))
                        .h(px(40.))
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .cursor_pointer()
                        .text_color(tokens.fg2)
                        .on_click(cx.listener(move |this, _, _, cx| this.turn_values(&id, cx)))
                        .child(icon(if is_open { Lucide::ChevronDown } else { Lucide::ChevronRight }, px(16.), tokens.fg3))
                        .child(div().flex_1().child(title))
                        .when(!is_open, |row| row.child(div().text_size(text::SMALL).text_color(tokens.fg3).child(count.to_string())))
                        .into_any_element()
                }
                None => div().into_any_element(),
            },
            Line::Control(group, item) => match of(group, item).cloned() {
                Some(control) => {
                    div().child(hairline(&tokens)).child(self.item((group, item), &control, cx)).into_any_element()
                }
                None => div().into_any_element(),
            },
            Line::Refresh => {
                let refresh = self.refresh(t!("overlay.controls.refresh"), cx);
                div().pt(px(16.)).pb(DOCK + px(14.)).flex().justify_center().child(refresh).into_any_element()
            }
        };
        div().w_full().px(px(14.)).when(index == 0, |line| line.pt(px(4.))).child(content).into_any_element()
    }

    fn item(&self, place: (usize, usize), item: &ControlItem, cx: &mut Context<Self>) -> AnyElement {
        let is_waiting = self.using == Some(place);
        let is_off = !item.enabled || self.using.is_some();
        let id = |name: &'static str| ElementId::Name(format!("{name}-{}-{}", place.0, place.1).into());
        let run = |how: UseKind| {
            let action = item.using(how);
            cx.listener(move |this, _: &ClickEvent, window, cx| this.apply(place, action.clone(), window, cx))
        };
        let row = SettingRow::new(id("row"), item.label.clone()).disabled(!item.enabled);
        match &item.kind {
            ControlKind::Key { chords, trigger, steps, current, on, back } => {
                let state = match (trigger, current.zip(*steps), on) {
                    (KeyTrigger::Cycle, Some((current, steps)), _) => {
                        Some(t!("overlay.controls.step", current = current + 1, steps = steps))
                    }
                    (KeyTrigger::Toggle, _, Some(true)) => Some(t!("overlay.controls.on")),
                    (KeyTrigger::Toggle, _, Some(false)) => Some(t!("overlay.controls.off")),
                    _ => None,
                };
                let hint = std::iter::once(chords.join(" / ").to_uppercase()).chain(state).filter(|text| !text.is_empty());
                let row = row.description(hint.collect::<Vec<_>>().join(" · "));
                let row = if *back {
                    row.control(
                        IconButton::new(id("back"), Lucide::ChevronLeft, t!("overlay.controls.previous"))
                            .size(BUTTON)
                            .filled()
                            .disabled(is_off)
                            .on_click(run(UseKind::Back)),
                    )
                } else {
                    row
                };
                row.control(
                    Button::new(id("press"), t!("overlay.controls.press"))
                        .disabled(is_off && !is_waiting)
                        .loading(is_waiting)
                        .on_click(run(UseKind::Press)),
                )
                .into_any_element()
            }
            ControlKind::Button { detail, primary, secondary, selected } => {
                let hint = [item.menu.clone().unwrap_or_default(), detail.clone()];
                let hint = hint.into_iter().filter(|text| !text.is_empty()).collect::<Vec<_>>().join(" · ");
                let mut row = if hint.is_empty() { row } else { row.description(hint) };
                if *secondary {
                    row = row.control(
                        Button::new(id("secondary"), t!("overlay.controls.secondary"))
                            .ghost()
                            .disabled(is_off)
                            .on_click(run(UseKind::Secondary)),
                    );
                }
                if *primary {
                    let is_selected = *selected == Some(true);
                    let label = if is_selected { t!("overlay.controls.selected") } else { t!("overlay.controls.use") };
                    row = row.control(
                        Button::new(id("use"), label)
                            .when(is_selected, |button| button.icon(Lucide::Check))
                            .disabled(is_off && !is_waiting)
                            .loading(is_waiting)
                            .on_click(run(UseKind::Press)),
                    );
                }
                row.into_any_element()
            }
            ControlKind::Choice { chords, options, current } => {
                let target = item.clone();
                let choose = cx.listener(move |this, state: &usize, window, cx| {
                    this.apply(place, target.using(UseKind::Set(*state as f64)), window, cx);
                });
                let row = if chords.is_empty() { row } else { row.description(chords.join(" / ")) };
                let names = options.iter().cloned().enumerate();
                // Few short names fit beside the label.
                if options.len() <= 3 && options.iter().map(|name| name.chars().count()).sum::<usize>() <= 12 {
                    let choices = names.fold(Segmented::new(id("choice"), *current), |choices, (state, name)| {
                        choices.option(state, name).disabled(is_off)
                    });
                    row.control(choices.on_change(choose)).into_any_element()
                } else {
                    let choices = names.fold(Select::new(id("choice"), *current), |choices, (state, name)| {
                        choices.option(state, name)
                    });
                    row.control(choices.width(px(150.)).locked(is_off).on_change(choose)).into_any_element()
                }
            }
            ControlKind::Slider { value, min, max, step } => {
                let target = item.clone();
                let step = step.unwrap_or(if max > min { (max - min) / 100. } else { 1. });
                let row = match &item.menu {
                    Some(menu) => row.description(menu.clone()),
                    None => row,
                };
                row.stacked()
                    .control(
                        // The game takes one value a frame, so it gets the one the drag ends on.
                        Slider::new(id("slider"), *value)
                            .range(*min, *max)
                            .step(step)
                            .format(value_text)
                            .disabled(is_off && !is_waiting)
                            .on_commit(cx.listener(move |this, value: &f64, window, cx| {
                                this.apply(place, target.using(UseKind::Set(*value)), window, cx);
                            })),
                    )
                    .into_any_element()
            }
            ControlKind::Animation { active, paused, speed, place: at, stops: true, .. } => {
                let (symbol, label, how) = match (active, paused) {
                    (true, false) => (Lucide::Pause, t!("desktop.overlay.animation.pause"), UseKind::Pause),
                    (true, true) => (Lucide::Play, t!("desktop.overlay.animation.resume"), UseKind::Play),
                    (false, _) => (Lucide::Play, t!("desktop.overlay.animation.play"), UseKind::Play),
                };
                let (speeds, seeks) = (item.clone(), item.clone());
                let own = (!SPEEDS.contains(speed)).then_some(*speed);
                let speeds = SPEEDS
                    .into_iter()
                    .chain(own)
                    .fold(Select::new(id("speed"), *speed).small().width(px(84.)), |choices, speed| {
                        choices.option(speed, format!("{}×", value_text(speed)))
                    })
                    .locked(is_off)
                    .on_change(cx.listener(move |this, speed: &f64, window, cx| {
                        this.apply(place, speeds.using(UseKind::Set(*speed)), window, cx);
                    }));
                let row = row
                    .control(speeds)
                    .control(
                        IconButton::new(id("play"), symbol, label)
                            .size(BUTTON)
                            .filled()
                            .loading(is_waiting)
                            .disabled(is_off && !is_waiting)
                            .on_click(run(how)),
                    )
                    .control(
                        IconButton::new(id("stop"), Lucide::Square, t!("desktop.overlay.animation.stop"))
                            .size(BUTTON)
                            .disabled(is_off || !active)
                            .on_click(run(UseKind::Stop)),
                    );
                // Only one that plays can be wound.
                let wind = at.filter(|_| *active).map(|(now, length)| {
                    Slider::new(id("at"), now)
                        .range(0., length)
                        .step(0.05)
                        .format(move |at| format!("{at:.1} / {length:.1} s"))
                        .disabled(!item.enabled)
                        .on_commit(cx.listener(move |this, at: &f64, window, cx| {
                            this.apply(place, seeks.using(UseKind::Seek(*at)), window, cx);
                        }))
                });
                row.children(wind.map(|wind| div().pb(px(8.)).child(wind))).into_any_element()
            }
            ControlKind::Animation { active, paused, speed, group, .. } => {
                let (verb, action) = match (active, paused) {
                    (false, _) => (t!("desktop.overlay.animation.start"), UseKind::Play),
                    (true, true) => (t!("desktop.overlay.animation.resume"), UseKind::Play),
                    (true, false) => (t!("desktop.overlay.animation.pause"), UseKind::Pause),
                };
                let hint = if group.is_empty() {
                    t!("desktop.overlay.animation.speed")
                } else {
                    t!("desktop.overlay.animation.group", group = group)
                };
                let target = item.clone();
                row.description(hint)
                    .control(
                        NumberField::new(id("speed"), *speed)
                            .range(0.1, 4.)
                            .step(0.1)
                            .disabled(is_off)
                            .on_commit(cx.listener(move |this, value: &f64, window, cx| {
                                this.apply(place, target.using(UseKind::Set(*value)), window, cx);
                            })),
                    )
                    .control(Button::new(id("play"), verb).loading(is_waiting).disabled(is_off).on_click(run(action)))
                    .into_any_element()
            }
            ControlKind::Number { value, min, max, step } => {
                let target = item.clone();
                row.control(
                    NumberField::new(id("number"), *value)
                        .range(min.unwrap_or(f64::NEG_INFINITY), max.unwrap_or(f64::INFINITY))
                        .step(step.unwrap_or(1.))
                        .disabled(is_off && !is_waiting)
                        .on_commit(cx.listener(move |this, value: &f64, window, cx| {
                            this.apply(place, target.using(UseKind::Set(*value)), window, cx);
                        })),
                )
                .into_any_element()
            }
        }
    }
}

const SPEEDS: [f64; 6] = [0.25, 0.5, 0.75, 1., 1.5, 2.];

fn value_text(value: f64) -> String {
    if value.fract() == 0. { format!("{value:.0}") } else { format!("{value:.2}") }
}

impl Render for ControlsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.controls.is_none() && self.error.is_none() && self.reading.is_none() && self.state.read(cx).is_visible() {
            self.read(cx);
        }
        let tokens = cx.tokens().clone();
        let has_list = self.controls.as_ref().is_some_and(|controls| !controls.groups.is_empty());
        let body = match (&self.controls, &self.error) {
            (Some(_), _) if has_list => div().into_any_element(),
            (Some(_), _) => EmptyState::new(Lucide::SlidersHorizontal, t!("overlay.controls.empty")).into_any_element(),
            // Usually the game does not run, which is no fault.
            (None, Some(error)) => EmptyState::new(Lucide::Gamepad2, error.clone())
                .action(self.refresh(t!("common.actions.retry"), cx))
                .into_any_element(),
            (None, None) => div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .children((0..6).map(|_| Skeleton::new().height(px(52.)).corner(radius::CARD)))
                .into_any_element(),
        };
        let mark = icon(Lucide::SlidersHorizontal, px(22.), tokens.accent_text);
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(chrome::header(mark, t!("overlay.controls.title").into(), "".into(), &self.state, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .text_color(tokens.fg)
                    .map(|place| match has_list {
                        true => place
                            .child(list(self.list.clone(), cx.processor(Self::line)).size_full())
                            .child(scrollbar("controls-bar", &self.list, Axis::Vertical, cx)),
                        false => place.child(
                            ScrollArea::new("controls").child(div().px(px(14.)).pt(px(4.)).pb(DOCK + px(14.)).child(body)),
                        ),
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{ControlGroup, ControlItem, ControlKind, Line, ModControls, lines};
    use qaqr_core::api::overlay::ControlTarget;

    #[test]
    fn a_closed_mod_shows_its_name_alone_and_parts_stand_before_their_controls() {
        let target: ControlTarget =
            serde_json::from_value(serde_json::json!({ "source": "spf", "generation": 1, "kind": "value", "indices": [0, 0] })).unwrap();
        let item = |section: &[&str]| ControlItem {
            label: String::new(),
            kind: ControlKind::Slider { value: 0., min: 0., max: 1., step: None },
            enabled: true,
            menu: None,
            section: section.iter().map(|name| (*name).to_owned()).collect(),
            target: target.clone(),
        };
        let group = |id: &str, items| ControlGroup { id: id.into(), items, ..Default::default() };
        let groups = vec![group("a", vec![item(&[]), item(&["x"]), item(&["x"]), item(&["x", "y"])]), group("b", vec![item(&[])])];
        let controls = ModControls { groups, notes: vec!["n".into()], ..Default::default() };
        let shown = lines(&controls, |group| group.id == "a", |_| false);
        use Line::*;
        let first = [Note(0), Mod(0), Control(0, 0), Part(0, 1), Control(0, 1), Control(0, 2), Part(0, 3), Control(0, 3)];
        assert_eq!(shown, [&first[..], &[Mod(1), Refresh]].concat());
        // The numbers of a Mod stay behind their name.
        let number: ControlTarget =
            serde_json::from_value(serde_json::json!({ "source": "xxmi", "generation": 1, "kind": "variable", "indices": [0] })).unwrap();
        let number = ControlItem { target: number, ..item(&["numbers"]) };
        let controls = ModControls { groups: vec![group("a", vec![item(&[]), number.clone(), number])], ..Default::default() };
        let of = |shown: bool| lines(&controls, |_| true, move |_| shown);
        assert_eq!(of(false), [Mod(0), Control(0, 0), Values(0, 1), Refresh]);
        assert_eq!(of(true), [Mod(0), Control(0, 0), Values(0, 1), Control(0, 1), Control(0, 2), Refresh]);
    }
}
