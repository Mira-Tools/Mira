//! What one can leave out of this run without touching a file: single Mods, and parts of the game's interface. The game
//! forgets all of it when it ends.

use std::{collections::HashSet, sync::Arc, time::Duration};

use gpui_kit::{ListAlignment, ListState, list};
use qaqr_core::{
    api::efmr::{self, Heard, Layer, LayerChange, Layers, LayersState, ModName, ModNames, Pack, Packs, Switched},
    api::endfield::ControlStatus,
    error::error_code,
    task,
};
use qaqr_ui::{label::tooltip, prelude::*};

use super::{LOOK, follow, keep, notice, placeholder, said, text};
use crate::{
    chrome::{self, BUTTON, DOCK},
    say,
    state::{OverlayState, StateEvent},
    view::Page,
};

/// With more entries than this one can search them.
const MANY: usize = 8;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Part {
    #[default]
    Mods,
    Interface,
}

/// What the game carries out at the moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Work {
    Pack(u32),
    Keys(u32),
    Layer(u32),
    All,
}

/// A line of the page. The numbers are places in what the game listed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Line {
    Hint,
    /// The character of the Mods that follow, by the first of them.
    Item(usize),
    Pack(usize),
    Canvas(usize),
    Group(usize),
    Nothing,
    Incomplete,
}

/// The Mods by name, each with its place in the game's list. What belongs to EFMR itself is left out.
fn named(packs: &Packs, names: &ModNames) -> Vec<(ModName, usize)> {
    let mut rows: Vec<_> = packs.packs.iter().enumerate().filter_map(|(place, pack)| Some((names.of(&pack.path)?, place))).collect();
    rows.sort_by_cached_key(|(name, _)| [&name.item, &name.name, &name.part].map(|text| text.to_lowercase()));
    rows
}

fn mod_lines(rows: &[(ModName, usize)], query: &str) -> Vec<Line> {
    let fits = |name: &ModName| [&name.item, &name.name, &name.part].iter().any(|text| text.to_lowercase().contains(query));
    let mut lines = vec![Line::Hint];
    let mut item = None;
    for (place, (name, _)) in rows.iter().enumerate().filter(|(_, (name, _))| fits(name)) {
        if item != Some(&name.item) && !name.item.is_empty() {
            lines.push(Line::Item(place));
        }
        item = Some(&name.item);
        lines.push(Line::Pack(place));
    }
    lines.extend((lines.len() == 1).then_some(Line::Nothing));
    lines
}

/// Groups show below an open canvas, and wherever a search finds them.
fn layer_lines(layers: &Layers, open: &HashSet<u32>, query: &str) -> Vec<Line> {
    let fits = |layer: &Layer| layer.label().to_lowercase().contains(query);
    let mut lines = vec![Line::Hint];
    for (place, canvas) in layers.layers.iter().enumerate().filter(|(_, layer)| layer.parent.is_none()) {
        let groups = || layers.layers.iter().enumerate().filter(|(_, layer)| layer.parent == Some(canvas.id));
        let found: Vec<_> = match query {
            "" if open.contains(&canvas.id) => groups().collect(),
            "" => Vec::new(),
            _ => groups().filter(|(_, layer)| fits(layer)).collect(),
        };
        if query.is_empty() || fits(canvas) || !found.is_empty() {
            lines.push(Line::Canvas(place));
            lines.extend(found.into_iter().map(|(place, _)| Line::Group(place)));
        }
    }
    lines.extend((lines.len() == 1).then_some(Line::Nothing));
    lines.extend((!layers.complete).then_some(Line::Incomplete));
    lines
}

fn full_name(name: &ModName) -> String {
    if name.part.is_empty() { name.name.clone() } else { format!("{} / {}", name.name, name.part) }
}

pub struct SessionPage {
    state: Entity<OverlayState>,
    part: Part,
    status: Option<Heard<ControlStatus>>,
    names: Arc<ModNames>,
    packs: Option<Heard<Packs>>,
    /// The Mods in the order they are shown.
    rows: Vec<(ModName, usize)>,
    layers: Option<Heard<Layers>>,
    /// The scripts the game had when it listed them. A reload can show all of them again.
    layers_of: Option<u32>,
    /// Canvases whose groups show.
    open: HashSet<u32>,
    query: SharedString,
    working: Option<Work>,
    reading: Option<Task<()>>,
    lines: Vec<Line>,
    list: ListState,
    revision: u64,
    _follow: Task<()>,
}

impl SessionPage {
    pub fn new(state: Entity<OverlayState>, cx: &mut Context<Self>) -> Self {
        cx.subscribe(&state, |this, state, event: &StateEvent, cx| {
            let is_open = state.read(cx).open_page() == Some(Page::Session);
            if is_open && matches!(event, StateEvent::Shown | StateEvent::Reloaded) {
                this.read(cx);
            }
        })
        .detach();
        let open = |this: &Self, cx: &App| (this.state.read(cx).open_page() == Some(Page::Session)).then_some(this.revision);
        Self {
            state,
            part: Part::default(),
            status: None,
            names: Arc::default(),
            packs: None,
            rows: Vec::new(),
            layers: None,
            layers_of: None,
            open: HashSet::new(),
            query: SharedString::default(),
            working: None,
            reading: None,
            lines: Vec::new(),
            list: ListState::new(0, ListAlignment::Top, px(300.)),
            revision: 0,
            _follow: follow(open, efmr::status, Self::receive, cx),
        }
    }

    /// Asks for what the open part shows: the page was opened.
    pub fn read(&mut self, cx: &mut Context<Self>) {
        let part = self.part;
        let generation = said(&self.status).and_then(|status| status.generation);
        self.reading = Some(cx.spawn(async move |this, cx| {
            let answer = task::attempt(move || {
                Ok(match part {
                    Part::Mods => (Some((efmr::packs(), efmr::mod_names())), None),
                    Part::Interface => (None, Some(efmr::layers())),
                })
            });
            let answer = answer.await;
            let _ = this.update(cx, |this, cx| {
                this.reading = None;
                if let Ok((mods, layers)) = answer {
                    if let Some((packs, names)) = mods {
                        this.names = Arc::new(names);
                        this.packs = Some(packs);
                    }
                    if layers.is_some() {
                        (this.layers, this.layers_of) = (layers, generation);
                    }
                }
                this.arrange(cx);
            });
        }));
        cx.notify();
    }

    /// The list belongs to the scripts the game had then.
    fn receive(&mut self, answer: Heard<ControlStatus>, cx: &mut Context<Self>) -> Duration {
        let before = self.status.clone();
        keep(&mut self.status, answer);
        let generation = said(&self.status).and_then(|status| status.generation);
        let is_old = match self.part {
            Part::Mods => said(&self.packs).is_none_or(|packs| Some(packs.generation) != generation),
            Part::Interface => {
                said(&self.layers).is_none_or(|layers| layers.state == LayersState::Connecting) || self.layers_of != generation
            }
        };
        let can_answer = said(&self.status).is_some_and(|status| status.ready);
        let knows_why = match self.part {
            Part::Mods => matches!(self.packs, Some(Heard::Old)),
            Part::Interface => matches!(self.layers, Some(Heard::Old)),
        };
        if can_answer && is_old && !knows_why && self.reading.is_none() && self.working.is_none() {
            self.read(cx);
        }
        if before != self.status {
            if !can_answer {
                (self.packs, self.layers) = (None, None);
                self.arrange(cx);
            }
            cx.notify();
        }
        LOOK
    }

    /// Lays the page out for what the game listed. What one looks at stays where it is.
    fn arrange(&mut self, cx: &mut Context<Self>) {
        let query = self.query.trim().to_lowercase();
        self.rows = said(&self.packs).map(|packs| named(packs, &self.names)).unwrap_or_default();
        let lines = match self.part {
            Part::Mods if said(&self.packs).is_some() => mod_lines(&self.rows, &query),
            Part::Interface => match said(&self.layers) {
                Some(layers) if layers.state == LayersState::Ready => layer_lines(layers, &self.open, &query),
                _ => Vec::new(),
            },
            Part::Mods => Vec::new(),
        };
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

    fn choose(&mut self, part: Part, cx: &mut Context<Self>) {
        self.part = part;
        self.query = SharedString::default();
        self.arrange(cx);
        self.list.scroll_to(Default::default());
        self.read(cx);
    }

    /// Leaves a Mod out of the run or takes it in again. Others that need it go with it, when the player agrees.
    fn switch(&mut self, index: u32, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(packs) = said(&self.packs) else { return };
        let all = if on { vec![index] } else { packs.with_dependents(&[index]) };
        if all.len() == 1 {
            return self.apply(Work::Pack(index), all, on, window, cx);
        }
        self.ask(index, all, window, cx);
    }

    fn ask(&mut self, index: u32, all: Vec<u32>, window: &mut Window, cx: &mut Context<Self>) {
        let name = |index: &u32| {
            let pack = said(&self.packs)?.packs.iter().find(|pack| pack.index == *index)?;
            self.names.of(&pack.path).map(|name| full_name(&name))
        };
        let others: Vec<String> = all.iter().filter(|other| **other != index).filter_map(name).collect();
        let question = Question::new(text("session.needed"))
            .detail(t!("desktop.efmr.session.neededDetail", name = name(&index).unwrap_or_default()))
            .lines(others)
            .action(text("session.together"));
        let agreed = question.confirm(window, cx);
        cx.spawn_in(window, async move |this, cx| {
            if agreed.await {
                let _ = this.update_in(cx, |this, window, cx| this.apply(Work::Pack(index), all, false, window, cx));
            }
        })
        .detach();
    }

    fn apply(&mut self, work: Work, packs: Vec<u32>, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(generation) = said(&self.packs).map(|packs| packs.generation).filter(|_| self.working.is_none()) else { return };
        self.working = Some(work);
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let wanted = packs.clone();
            let answer = task::attempt(move || efmr::switch_packs(generation, &wanted, on)).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.working = None;
                match answer {
                    Ok((switched, listed)) => {
                        this.packs = Some(Heard::Said(listed));
                        match switched {
                            Switched::Done { failures } => {
                                if failures > 0 {
                                    say::note(t!("desktop.efmr.session.failures", count = failures), window, cx);
                                }
                                this.state.update(cx, |_, cx| cx.emit(StateEvent::Reloaded));
                            }
                            Switched::Needed(needs) => {
                                let more = needs.iter().map(|need| need.index).filter(|index| !packs.contains(index));
                                let all: Vec<u32> = packs.iter().copied().chain(more).collect();
                                if let Work::Pack(index) = work
                                    && all.len() > packs.len()
                                {
                                    this.ask(index, all, window, cx);
                                }
                            }
                        }
                    }
                    Err(error) => {
                        say::failed(&error, window, cx);
                        this.read(cx);
                    }
                }
                this.arrange(cx);
            });
        })
        .detach();
    }

    fn answer_keys(&mut self, index: u32, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(generation) = said(&self.packs).map(|packs| packs.generation).filter(|_| self.working.is_none()) else { return };
        self.working = Some(Work::Keys(index));
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let answer = task::attempt(move || efmr::answer_keys(generation, &[index], on)).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.working = None;
                match answer {
                    Ok(listed) => {
                        this.packs = Some(Heard::Said(listed));
                        this.state.update(cx, |_, cx| cx.emit(StateEvent::Reloaded));
                    }
                    Err(error) => {
                        say::failed(&error, window, cx);
                        this.read(cx);
                    }
                }
                this.arrange(cx);
            });
        })
        .detach();
    }

    fn change_layers(&mut self, work: Work, change: LayerChange, window: &mut Window, cx: &mut Context<Self>) {
        if self.working.is_some() {
            return;
        }
        self.working = Some(work);
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let wanted = change.clone();
            let answer = task::attempt(move || efmr::change_layers(&wanted)).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.working = None;
                match answer {
                    Ok(()) => {
                        if let Some(Heard::Said(layers)) = &mut this.layers {
                            for layer in &mut layers.layers {
                                match &change {
                                    LayerChange::Hide(ids) if ids.contains(&layer.id) => layer.hidden = true,
                                    LayerChange::Show(ids) if ids.contains(&layer.id) => layer.hidden = false,
                                    LayerChange::ShowAll => layer.hidden = false,
                                    _ => {}
                                }
                            }
                        }
                    }
                    Err(error) => {
                        if error_code(&error) == Some("gone") {
                            say::note(error.to_string(), window, cx);
                        } else {
                            say::failed(&error, window, cx);
                        }
                        this.read(cx);
                    }
                }
                this.arrange(cx);
            });
        })
        .detach();
    }

    fn pack(&self, name: &ModName, pack: &Pack, cx: &mut Context<Self>) -> AnyElement {
        let tokens = cx.tokens().clone();
        let index = pack.index;
        let id = |name: &str| ElementId::Name(format!("{name}-{index}").into());
        let (waits, busy) = (self.working == Some(Work::Pack(index)), self.working.is_some());
        let note = match (pack.enabled, pack.keys || pack.bindings == 0) {
            (false, _) => Some(text("session.off")),
            (true, false) => Some(text("session.keysOff")),
            (true, true) => None,
        };
        let keys = (pack.enabled && pack.bindings > 0).then(|| {
            let (symbol, label) = match pack.keys {
                true => (Lucide::Keyboard, text("session.stopKeys")),
                false => (Lucide::KeyboardOff, text("session.answerKeys")),
            };
            let on = !pack.keys;
            IconButton::new(id("keys"), symbol, label)
                .size(BUTTON)
                .active(!pack.keys)
                .loading(self.working == Some(Work::Keys(index)))
                .disabled(busy)
                .on_click(cx.listener(move |this, _, window, cx| this.answer_keys(index, on, window, cx)))
        });
        let full = full_name(name);
        div()
            .min_h(px(48.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .id(id("name"))
                            .truncate()
                            .when(!pack.enabled, |name| name.text_color(tokens.fg3))
                            .tooltip(tooltip(full.clone()))
                            .child(full),
                    )
                    .children(note.map(|note| div().text_size(text::SMALL).text_color(tokens.fg3).child(note))),
            )
            .when(waits, |row| row.child(Spinner::new().color(tokens.accent_text)))
            .children(keys)
            .child(
                Switch::new(id("on"), pack.enabled)
                    .disabled(busy)
                    .on_change(cx.listener(move |this, on: &bool, window, cx| this.switch(index, *on, window, cx))),
            )
            .into_any_element()
    }

    fn layer(&self, layer: &Layer, layers: &Layers, cx: &mut Context<Self>) -> AnyElement {
        let tokens = cx.tokens().clone();
        let index = layer.id;
        let id = |name: &str| ElementId::Name(format!("{name}-{index}").into());
        let groups = || layers.layers.iter().filter(|other| other.parent == Some(index));
        let is_group = layer.parent.is_some();
        // What is in a hidden canvas cannot be seen either.
        let covered = layer.parent.is_some_and(|parent| layers.layers.iter().any(|other| other.id == parent && other.hidden));
        let has_groups = self.query.is_empty() && groups().next().is_some();
        let is_open = self.open.contains(&index);
        let hidden = groups().filter(|group| group.hidden).count();
        let arrow = icon(if is_open { Lucide::ChevronDown } else { Lucide::ChevronRight }, px(16.), tokens.fg3);
        div()
            .id(id("layer"))
            .min_h(px(44.))
            .flex()
            .items_center()
            .gap(px(6.))
            .when(is_group, |row| row.pl(px(44.)))
            .when(has_groups, |row| {
                row.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                    if !this.open.remove(&index) {
                        this.open.insert(index);
                    }
                    this.arrange(cx);
                }))
            })
            .when(!is_group, |row| row.child(div().w(px(16.)).flex_none().when(has_groups, |place| place.child(arrow))))
            .child(
                div()
                    .id(id("name"))
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(layer.hidden || covered, |name| name.text_color(tokens.fg3))
                    .tooltip(tooltip(layer.name.clone()))
                    .child(layer.label().to_owned()),
            )
            .when(layer.world, |row| row.child(Badge::new(text("layers.world"))))
            .when(hidden > 0 && !is_open && !layer.hidden, |row| row.child(Badge::new(t!("desktop.efmr.layers.hidden", count = hidden))))
            .child(
                Switch::new(id("shows"), !layer.hidden).disabled(covered || self.working.is_some()).on_change(cx.listener(
                    move |this, shows: &bool, window, cx| {
                        let change = if *shows { LayerChange::Show(vec![index]) } else { LayerChange::Hide(vec![index]) };
                        this.change_layers(Work::Layer(index), change, window, cx);
                    },
                )),
            )
            .into_any_element()
    }

    fn line(&mut self, index: usize, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let tokens = cx.tokens().clone();
        let quiet = |words: String| div().py(px(6.)).text_size(text::SMALL).text_color(tokens.fg3).child(words).into_any_element();
        let Some(line) = self.lines.get(index).copied() else { return div().into_any_element() };
        let content = match line {
            Line::Hint => quiet(text(if self.part == Part::Mods { "session.modsHint" } else { "layers.hint" })),
            Line::Incomplete => quiet(text("layers.incomplete")),
            Line::Nothing if self.query.is_empty() => {
                let (symbol, words) = match self.part {
                    Part::Mods => (Lucide::Shirt, text("session.none")),
                    Part::Interface => (Lucide::Layers, text("layers.none")),
                };
                EmptyState::new(symbol, words).into_any_element()
            }
            Line::Nothing => EmptyState::new(Lucide::SearchX, t!("common.status.noResults")).into_any_element(),
            Line::Item(place) => div()
                .pt(px(12.))
                .pb(px(2.))
                .truncate()
                .text_size(text::LARGE)
                .font_weight(FontWeight::SEMIBOLD)
                .children(self.rows.get(place).map(|(name, _)| name.item.clone()))
                .into_any_element(),
            Line::Pack(place) => {
                let row = self.rows.get(place).cloned();
                let pack = row.and_then(|(name, place)| Some((name, said(&self.packs)?.packs.get(place)?.clone())));
                pack.map_or_else(|| div().into_any_element(), |(name, pack)| self.pack(&name, &pack, cx))
            }
            Line::Canvas(place) | Line::Group(place) => match said(&self.layers) {
                Some(layers) => match layers.layers.get(place) {
                    Some(layer) => self.layer(layer, layers, cx),
                    None => div().into_any_element(),
                },
                None => div().into_any_element(),
            },
        };
        let last = index + 1 == self.lines.len();
        div().px(px(14.)).when(last, |line| line.pb(DOCK + px(14.))).child(content).into_any_element()
    }

    fn parts(&self, cx: &mut Context<Self>) -> Segmented<Part> {
        Segmented::new("session-part", self.part)
            .option(Part::Mods, text("session.mods"))
            .option(Part::Interface, text("session.interface"))
            .on_change(cx.listener(|this, part: &Part, _, cx| this.choose(*part, cx)))
    }

    /// The parts of the page, and what concerns all of one.
    fn bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (count, all, label) = match self.part {
            Part::Mods => {
                let packs = said(&self.packs).map(|packs| packs.packs.as_slice()).unwrap_or_default();
                let off: Vec<u32> = packs.iter().filter(|pack| !pack.enabled).map(|pack| pack.index).collect();
                (self.rows.len(), off, text("session.allOn"))
            }
            Part::Interface => {
                let layers = said(&self.layers).map(|layers| layers.layers.as_slice()).unwrap_or_default();
                let hidden: Vec<u32> = layers.iter().filter(|layer| layer.hidden).map(|layer| layer.id).collect();
                (layers.len(), hidden, text("layers.showAll"))
            }
        };
        let part = self.part;
        let back = (!all.is_empty()).then(|| {
            Button::new("all-back", label)
                .small()
                .icon(Lucide::Undo2)
                .loading(self.working == Some(Work::All))
                .disabled(self.working.is_some())
                .on_click(cx.listener(move |this, _, window, cx| match part {
                    Part::Mods => this.apply(Work::All, all.clone(), true, window, cx),
                    Part::Interface => this.change_layers(Work::All, LayerChange::ShowAll, window, cx),
                }))
        });
        let search = (count > MANY).then(|| {
            SearchField::new("session-search", self.query.clone())
                .placeholder(text(if part == Part::Mods { "session.search" } else { "layers.search" }))
                .on_change(cx.listener(|this, query: &SharedString, _, cx| {
                    this.query = query.clone();
                    this.arrange(cx);
                }))
        });
        let again = IconButton::new("session-again", Lucide::RefreshCw, t!("common.actions.refresh"))
            .loading(self.reading.is_some())
            .on_click(cx.listener(|this, _, _, cx| this.read(cx)));
        div()
            .px(px(14.))
            .pt(px(4.))
            .pb(px(8.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(div().flex().items_center().gap(px(6.)).child(self.parts(cx)).child(div().flex_1()).children(back).child(again))
            .children(search)
    }

    /// Instead of the list, while there is none.
    fn instead(&self) -> AnyElement {
        let symbol = if self.part == Part::Mods { Lucide::Shirt } else { Lucide::Layers };
        let state = said(&self.layers).map(|layers| layers.state).filter(|_| self.part == Part::Interface);
        match state {
            Some(LayersState::Unavailable) => return EmptyState::new(symbol, text("layers.unavailable")).into_any_element(),
            Some(LayersState::Connecting) => {
                return EmptyState::new(symbol, text("layers.connecting")).detail(text("layers.connectingHint")).into_any_element();
            }
            _ => {}
        }
        let is_old = match self.part {
            Part::Mods => matches!(self.packs, Some(Heard::Old)),
            Part::Interface => matches!(self.layers, Some(Heard::Old)),
        };
        if is_old {
            return EmptyState::new(Lucide::CircleArrowUp, text("session.old")).into_any_element();
        }
        let silent = match self.part {
            Part::Mods => notice(&self.packs),
            Part::Interface => notice(&self.layers),
        };
        match (&self.status, silent) {
            (Some(Heard::Absent), _) => EmptyState::new(Lucide::Gamepad2, text("session.absent")).into_any_element(),
            (Some(Heard::Old), _) => EmptyState::new(Lucide::CircleArrowUp, text("session.old")).into_any_element(),
            (Some(Heard::Silent(reason)), _) => EmptyState::new(Lucide::Gamepad2, reason.clone()).tone(Tone::Warning).into_any_element(),
            (Some(Heard::Said(status)), _) if !status.ready => {
                EmptyState::new(Lucide::Gamepad2, t!("backend.efmr.control.remote.not_ready")).into_any_element()
            }
            (_, Some(silent)) => silent.into_any_element(),
            _ => placeholder(),
        }
    }
}

impl Render for SessionPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let has_list = !self.lines.is_empty();
        let mark = icon(Lucide::ToggleRight, px(22.), cx.tokens().accent_text);
        let bar = match has_list {
            true => self.bar(cx).into_any_element(),
            false => div().px(px(14.)).pt(px(4.)).pb(px(8.)).flex().child(self.parts(cx)).into_any_element(),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(chrome::header(mark, text("session.page").into(), text("session.note").into(), &self.state, cx))
            .child(bar)
            .child(div().flex_1().min_h_0().relative().map(|place| match has_list {
                true => place
                    .child(list(self.list.clone(), cx.processor(Self::line)).size_full())
                    .child(scrollbar("session-bar", &self.list, Axis::Vertical, cx)),
                false => place.child(
                    ScrollArea::new("session").child(div().px(px(14.)).pt(px(4.)).pb(DOCK + px(14.)).child(self.instead())),
                ),
            }))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::{Layer, Layers, Line, ModNames, Pack, Packs, layer_lines, mod_lines, named};

    #[test]
    fn mods_stand_below_whom_they_are_for() {
        let pack = |index, path: &str| Pack { index, path: path.into(), ..Default::default() };
        let packs = Packs { generation: 1, packs: vec![pack(0, "Mods\\b\\Coat"), pack(1, "Core\\EFMI"), pack(2, "Mods\\a\\Hat"), pack(3, "Mods\\b\\Boots")] };
        let rows = named(&packs, &ModNames::default());
        assert_eq!(rows.iter().map(|row| row.1).collect::<Vec<_>>(), [2, 3, 0]);
        let (item, row) = (Line::Item, Line::Pack);
        assert_eq!(mod_lines(&rows, ""), [Line::Hint, item(0), row(0), item(1), row(1), row(2)]);
        assert_eq!(mod_lines(&rows, "coat"), [Line::Hint, item(2), row(2)]);
        assert_eq!(mod_lines(&rows, "x"), [Line::Hint, Line::Nothing]);
    }

    #[test]
    fn groups_show_below_an_open_canvas_or_when_they_are_found() {
        let layer = |id, parent, name: &str| Layer { id, parent, name: name.into(), ..Default::default() };
        let layers = Layers {
            complete: false,
            layers: vec![layer(3, None, "Hud(Clone)"), layer(4, Some(3), "MiniMap"), layer(5, Some(3), "Quest"), layer(9, None, "Toast")],
            ..Default::default()
        };
        use Line::*;
        assert_eq!(layer_lines(&layers, &HashSet::new(), ""), [Hint, Canvas(0), Canvas(3), Incomplete]);
        assert_eq!(layer_lines(&layers, &HashSet::from([3]), ""), [Hint, Canvas(0), Group(1), Group(2), Canvas(3), Incomplete]);
        assert_eq!(layer_lines(&layers, &HashSet::new(), "map"), [Hint, Canvas(0), Group(1), Incomplete]);
        assert_eq!(layer_lines(&layers, &HashSet::new(), "x"), [Hint, Nothing, Incomplete]);
    }
}
