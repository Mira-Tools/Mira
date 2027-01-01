//! Every version of the library in one list, with the details of one and actions for many.

mod bar;
mod row;

use std::{
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
};

use qaqr_core::{
    api::{
        arknights::{ModName, PROBLEMS_CHANGED, arknights_problems},
        arknights_library::{Facts, arknights_facts},
        arknights_storage::arknights_imports,
    },
    games::arknights::view::{
        listed::Tab,
        versions::{self, Filter, Order, Query, Row},
    },
    prefs,
    task::{self, CancelToken},
};
use qaqr_ui::{collection::Selection, panes::Panes, prelude::*};
use qaqr_ui_library::library::LoadState;

use super::{Focus, Links, Target};
use crate::{
    about::About,
    actions::{Operations, Renamed, VersionRef},
    library::{ArknightsEvent, ArknightsLibrary},
};

const ORDER: &str = "qaqr.arknights.versionOrder";
const ROW: Pixels = px(58.);

pub(super) struct Versions {
    library: Entity<ArknightsLibrary>,
    operations: Entity<Operations>,
    links: Links,
    /// Every version, and what is known about each beside what it replaces.
    rows: Vec<Arc<Row>>,
    facts: HashMap<ModName, Arc<Facts>>,
    has_facts: bool,
    tags: Rc<Vec<(String, usize)>>,
    problems: HashSet<ModName>,
    text: SharedString,
    /// The import whose versions are listed, with its name.
    import: Option<(String, SharedString)>,
    filter: Filter,
    order: Order,
    /// Positions of the rows that are shown.
    listed: Vec<usize>,
    chosen: Selection<ModName>,
    list: VirtualState,
    about: Option<Entity<About>>,
    reading: Option<Task<()>>,
    cancel: CancelToken,
}

impl Drop for Versions {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl Versions {
    pub fn new(links: Links, cx: &mut Context<Self>) -> Self {
        let (library, operations) = (ArknightsLibrary::global(cx), Operations::global(cx));
        cx.subscribe(&library, |this, _, event: &ArknightsEvent, cx| match event {
            ArknightsEvent::Changed => this.make_rows(cx),
            ArknightsEvent::Mods(owner) => this.read(owner.clone(), cx),
            _ => {}
        })
        .detach();
        cx.observe(&operations, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&operations, |this, _, Renamed { from, to }: &Renamed, cx| {
            if this.chosen.contains(from) {
                this.chosen.toggle(from.clone());
                this.chosen.toggle(to.clone());
                cx.notify();
            }
        })
        .detach();
        cx.spawn(async |this, cx| {
            let mut changes = PROBLEMS_CHANGED.stream();
            loop {
                let found = task::attempt(|| Ok(arknights_problems())).await.unwrap_or_default();
                let problems = found.into_iter().filter(|problem| problem.kind.needs_attention());
                let problems: HashSet<_> = problems.map(|problem| problem.version).collect();
                let known = this.update(cx, |this, cx| {
                    if this.problems != problems {
                        this.problems = problems;
                        this.arrange(cx);
                    }
                });
                if known.is_err() || changes.latest().await.is_none() {
                    break;
                }
            }
        })
        .detach();
        let mut this = Self {
            library,
            operations,
            links,
            rows: Vec::new(),
            facts: HashMap::new(),
            has_facts: false,
            tags: Rc::default(),
            problems: HashSet::new(),
            text: SharedString::default(),
            import: None,
            filter: Filter::default(),
            order: prefs::json(ORDER).unwrap_or_default(),
            listed: Vec::new(),
            chosen: Selection::default(),
            list: VirtualState::new(cx),
            about: None,
            reading: None,
            cancel: CancelToken::new(),
        };
        this.make_rows(cx);
        this.read(None, cx);
        this
    }

    /// Shows what a text finds, as if it was typed. An import is named above the list instead.
    pub fn find(&mut self, text: &str, cx: &mut Context<Self>) {
        let query = Query::parse(text);
        self.import = query.import().map(|id| (id.to_owned(), SharedString::default()));
        let words = text.split_whitespace().filter(|word| !word.starts_with("导入:"));
        self.text = words.collect::<Vec<_>>().join(" ").into();
        self.filter = Filter { tab: self.filter.tab, ..Default::default() };
        self.list.scroll_to_top();
        self.arrange(cx);
        if let Some((id, _)) = self.import.clone() {
            cx.spawn(async move |this, cx| {
                let imports = task::attempt(arknights_imports).await.unwrap_or_default();
                let title = imports.into_iter().find(|import| import.id == id).map(|import| import.title);
                let _ = this.update(cx, |this, cx| {
                    if let Some((known, name)) = this.import.as_mut().filter(|(known, _)| *known == id) {
                        *name = title.unwrap_or_else(|| known.clone()).into();
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    pub fn set_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if self.filter.tab != tab {
            self.filter.tab = tab;
            self.list.scroll_to_top();
            self.arrange(cx);
        }
    }

    fn search(&mut self, text: SharedString, cx: &mut Context<Self>) {
        if self.text != text {
            self.text = text;
            self.list.scroll_to_top();
            self.arrange(cx);
        }
    }

    fn change(&mut self, change: impl FnOnce(&mut Filter), cx: &mut Context<Self>) {
        change(&mut self.filter);
        self.list.scroll_to_top();
        self.arrange(cx);
    }

    fn set_order(&mut self, order: Order, cx: &mut Context<Self>) {
        self.order = order;
        prefs::set_json(ORDER, &order);
        self.list.scroll_to_top();
        self.arrange(cx);
    }

    /// Reads the facts of all versions, or of one character's.
    fn read(&mut self, owner: Option<SharedString>, cx: &mut Context<Self>) {
        // One character is read beside whatever else is going on, and the whole library anew.
        let owner = owner.filter(|_| self.has_facts);
        let is_whole = owner.is_none();
        if is_whole {
            self.cancel.cancel();
            self.cancel = CancelToken::new();
        }
        let cancel = self.cancel.clone();
        let reading = cx.spawn(async move |this, cx| {
            let wanted = owner.clone();
            let found = task::attempt(move || arknights_facts(wanted.as_deref(), &cancel)).await;
            let Ok(found) = found else { return };
            let _ = this.update(cx, |this, cx| {
                let found = versions::shared(found);
                match &owner {
                    Some(owner) => {
                        this.facts.retain(|name, _| name.character_name != **owner);
                        this.facts.extend(found);
                    }
                    None => this.facts = found,
                }
                this.has_facts = true;
                this.make_rows(cx);
            });
        });
        if is_whole { self.reading = Some(reading) } else { reading.detach() }
    }

    fn make_rows(&mut self, cx: &mut Context<Self>) {
        self.rows = versions::rows(&self.library.read(cx).directory().mods, &self.facts);
        self.tags = Rc::new(versions::tags(&self.rows));
        let known: HashSet<&ModName> = self.rows.iter().map(|row| &row.owner).collect();
        self.chosen.retain(|name| known.contains(name));
        self.arrange(cx);
    }

    fn arrange(&mut self, cx: &mut Context<Self>) {
        let mut text = self.text.to_string();
        if let Some((id, _)) = &self.import {
            text = format!("导入:{id} {text}");
        }
        let problems = &self.problems;
        let has_problem = |name: &ModName| problems.contains(name);
        self.listed = versions::listing(&self.rows, &Query::parse(&text), &self.filter, self.order, has_problem);
        cx.notify();
    }

    fn row_at(&self, at: usize) -> Option<&Arc<Row>> {
        self.rows.get(*self.listed.get(at)?)
    }

    fn named(&self, name: &ModName) -> Option<&Arc<Row>> {
        self.rows.iter().find(|row| row.owner == *name)
    }

    /// The chosen versions in the order of the list.
    fn targets(&self) -> Vec<VersionRef> {
        let shown = self.listed.iter().filter_map(|at| self.rows.get(*at));
        shown.filter(|row| self.chosen.contains(&row.owner)).map(|row| row_ref(row)).collect()
    }

    fn pick(&mut self, at: usize, modifiers: Modifiers, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.row_at(at).map(|row| row.owner.clone()) else { return };
        let order = self.listed.iter().filter_map(|at| Some(self.rows.get(*at)?.owner.clone())).collect::<Vec<_>>();
        self.chosen.pick(name, modifiers, order);
        self.show_about(window, cx);
        cx.notify();
    }

    fn toggle_choice(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(name) = self.row_at(at).map(|row| row.owner.clone()) {
            self.chosen.toggle(name);
            self.show_about(window, cx);
            cx.notify();
        }
    }

    fn choose_all(&mut self, cx: &mut Context<Self>) {
        let names: Vec<_> = self.listed.iter().filter_map(|at| Some(self.rows.get(*at)?.owner.clone())).collect();
        self.chosen.choose_all(names);
        cx.notify();
    }

    fn choose_none(&mut self, cx: &mut Context<Self>) {
        self.chosen.clear();
        cx.notify();
    }

    /// The details follow the version that was chosen last.
    fn show_about(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.chosen.current().filter(|name| self.chosen.contains(name)).cloned();
        let Some(version) = current.and_then(|name| self.named(&name).map(|row| row_ref(row))) else { return };
        match &self.about {
            Some(about) => about.update(cx, |about, cx| about.show(version, window, cx)),
            None => self.about = Some(cx.new(|cx| About::new(version, window, cx))),
        }
    }

    /// The page of the thing a version is of.
    fn open(&self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.row_at(at).map(|row| row.owner.clone()) else { return };
        let (target, focus): (Target, Option<Focus>) = Target::of_mod(&name, cx);
        (self.links.open.clone())(target, focus, window, cx);
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let (targets, operations) = (self.targets(), self.operations.clone());
        match key {
            "delete" if !targets.is_empty() => operations.update(cx, |this, cx| this.remove(targets, window, cx)),
            "f2" => match targets.as_slice() {
                [only] => crate::actions::rename(only.owner.clone(), only.title.clone(), window, cx),
                _ => return,
            },
            "escape" if self.chosen.len() > 1 => self.choose_none(cx),
            "a" if event.keystroke.modifiers.control => self.choose_all(cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn body(&mut self, insets: Insets, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.listed.is_empty() {
            let library = self.library.read(cx);
            let loading = !library.has_mods() && library.error().is_none();
            if loading || *library.shared().read(cx).state() == LoadState::Loading && self.rows.is_empty() {
                return div()
                    .pt(insets.top + px(8.))
                    .px(px(16.))
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .children((0..9).map(|_| Skeleton::new().height(px(44.)).corner(radius::CONTROL)))
                    .into_any_element();
            }
            let empty = EmptyState::new(Lucide::SearchX, t!("characters.search.noMatches"));
            let clear = Button::new("clear", t!("desktop.arknights.showEverything"));
            let empty = empty.action(clear.on_click(cx.listener(|this, _, _, cx| this.find("", cx))));
            return div().size_full().pt(insets.top).child(empty).into_any_element();
        }
        let current = self.chosen.current().and_then(|name| {
            self.listed.iter().position(|at| self.rows.get(*at).is_some_and(|row| row.owner == *name))
        });
        let (this, own) = (cx.entity(), cx.entity());
        VirtualList::new("versions", &self.list, self.listed.len(), cx.processor(Self::row))
            .item_height(ROW)
            .gap(px(2.))
            .padding(px(10.))
            .top(insets.top)
            .key(move |at, _, cx| this.read(cx).row_at(at).map(|row| row.owner.clone()))
            .current(current)
            .on_select(cx.listener(|this, at: &usize, window, cx| this.pick(*at, window.modifiers(), window, cx)))
            .on_toggle(cx.listener(|this, at: &usize, window, cx| this.toggle_choice(*at, window, cx)))
            .on_open(cx.listener(|this, at: &usize, window, cx| this.open(*at, window, cx)))
            .on_select_all(move |_, cx| own.update(cx, |this, cx| this.choose_all(cx)))
            .into_any_element()
    }

    /// The list beside the details. `bar` is that of the library.
    pub fn page(&mut self, bar: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        let body = cx.processor(|this: &mut Self, insets: Insets, window: &mut Window, cx: &mut Context<Self>| {
            this.body(insets, window, cx)
        });
        let extra = self.chosen_bar(cx).map(IntoElement::into_any_element).or_else(|| self.import_bar(cx));
        let bar = div().w_full().flex().flex_col().gap(px(10.)).child(bar).children(extra);
        let list = ScrollPage::new("versions page").corner(radius::ISLAND - px(1.)).bar(bar).body(body);
        let has_about = self.chosen.len() == 1 && self.about.is_some();
        div()
            .size_full()
            .key_context("Versions")
            .on_key_down(cx.listener(Self::on_key))
            .child(
                Panes::new("versions", "qaqr.panes.versions")
                    .content(div().size_full().child(list))
                    .content_min(px(560.))
                    .details(self.details(cx))
                    .details_width(px(320.), px(280.), px(480.))
                    .details_open(has_about),
            )
            .into_any_element()
    }

    fn details(&mut self, _: &mut Context<Self>) -> AnyElement {
        match &self.about {
            Some(about) => ScrollArea::new("about version").child(div().p(px(16.)).child(about.clone())).into_any_element(),
            None => div().into_any_element(),
        }
    }
}

fn row_ref(row: &Row) -> VersionRef {
    VersionRef {
        owner: row.owner.clone(),
        title: row.title.clone().into(),
        enabled: row.enabled,
        part: row.part.clone(),
        parts: row.parts,
    }
}
