//! What was imported, and when: everything of one import can be shown, used or removed again.

use std::{
    collections::HashMap,
    rc::Rc,
    time::{SystemTime, UNIX_EPOCH},
};

use qaqr_core::{
    api::arknights_storage::{self as api, Import, Switched},
    games::arknights::layout::{part_label, version_label},
    task::{self, CancelToken},
    view::{dates, search::normalize},
};
use qaqr_ui::{label::tooltip, prelude::*};

use super::{
    Place, say_switched,
    storage::{Known, bytes, say_removed},
};
use crate::{
    library::{ArknightsEvent, ArknightsLibrary},
    page::{Links, Target},
};

const ROW: Pixels = px(58.);
const HEADING: Pixels = px(34.);
/// Names listed in a question before the rest is only counted.
const LISTED: usize = 8;

fn say(name: &str) -> String {
    t!(format!("desktop.ark.imports.{name}"))
}

/// The day and the time of day of a moment.
fn moment(at: i64) -> (String, String) {
    let text = dates::from_millis(at);
    let (day, time) = text.split_once(' ').unwrap_or((&text, ""));
    (day.to_owned(), time.to_owned())
}

fn title(import: &Import) -> String {
    match import.packages {
        0 | 1 => import.title.clone(),
        count => t!("desktop.ark.imports.packages", title = import.title, count = count),
    }
}

pub struct ImportsPage {
    links: Links,
    imports: Known<Rc<Vec<Import>>>,
    /// What each takes on disk, by its id. They come later.
    sizes: HashMap<String, u64>,
    query: SharedString,
    /// Positions of the imports that are shown, and the days with how many they have.
    rows: Vec<usize>,
    days: Vec<(SharedString, usize)>,
    list: VirtualState,
    /// The import that is being switched or removed.
    working: Option<String>,
    cancel: CancelToken,
    reading: Option<Task<()>>,
}

impl Drop for ImportsPage {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl ImportsPage {
    pub fn new(links: Links, _: &mut Window, cx: &mut Context<Self>) -> Self {
        let library = ArknightsLibrary::global(cx);
        cx.subscribe(&library, |this, _, event: &ArknightsEvent, cx| {
            if *event == ArknightsEvent::Changed {
                this.read(cx);
            }
        })
        .detach();
        cx.spawn(async |this, cx| {
            let mut changes = api::IMPORTS_CHANGED.stream();
            while changes.latest().await.is_some() {
                if this.update(cx, |this, cx| this.read(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        let mut this = Self {
            links,
            imports: Known::default(),
            sizes: HashMap::new(),
            query: SharedString::default(),
            rows: Vec::new(),
            days: Vec::new(),
            list: VirtualState::new(cx),
            working: None,
            cancel: CancelToken::new(),
            reading: None,
        };
        this.read(cx);
        this
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        self.cancel.cancel();
        self.cancel = CancelToken::new();
        let cancel = self.cancel.clone();
        self.reading = Some(cx.spawn(async move |this, cx| {
            let found = task::attempt(api::arknights_imports).await;
            let _ = this.update(cx, |this, cx| {
                this.imports.receive(found.map(Rc::new));
                this.arrange(cx);
            });
            let sizes = task::attempt(move || api::arknights_import_sizes(&cancel)).await;
            let _ = this.update(cx, |this, cx| {
                if let Ok(sizes) = sizes {
                    this.sizes = sizes;
                    cx.notify();
                }
            });
        }));
    }

    /// Which imports are shown, by the day they came.
    fn arrange(&mut self, cx: &mut Context<Self>) {
        self.rows.clear();
        self.days.clear();
        let imports = self.imports.get().cloned().unwrap_or_default();
        let query = normalize(&self.query);
        let is_shown = |import: &Import| {
            let mut names = import.sources.iter().chain([&import.title]);
            query.is_empty() || names.any(|name| normalize(name).contains(&query))
        };
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as i64;
        let (today, yesterday) = (moment(now).0, moment(now - 24 * 60 * 60 * 1000).0);
        let mut last = String::new();
        for (at, import) in imports.iter().enumerate().filter(|(_, import)| is_shown(import)) {
            let (day, _) = moment(import.at);
            if day != last {
                let name = match &day {
                    day if *day == today => say("today"),
                    day if *day == yesterday => say("yesterday"),
                    day => day.clone(),
                };
                self.days.push((name.into(), 0));
                last = day;
            }
            if let Some((_, count)) = self.days.last_mut() {
                *count += 1;
            }
            self.rows.push(at);
        }
        cx.notify();
    }

    fn import(&self, row: usize) -> Option<&Import> {
        self.imports.get()?.get(*self.rows.get(row)?)
    }

    fn show(&self, row: usize, window: &mut Window, cx: &mut App) {
        if let Some(import) = self.import(row) {
            (self.links.open.clone())(Target::Versions(format!("导入:{}", import.id).into()), None, window, cx);
        }
    }

    /// Does something to an import, one at a time, and says what came of it.
    fn work<T: Send + 'static>(
        &mut self,
        id: String,
        work: impl FnOnce(&str) -> qaqr_core::error::Result<T> + Send + 'static,
        done: impl FnOnce(T, &mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.working.is_some() {
            return;
        }
        self.working = Some(id.clone());
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = task::attempt(move || work(&id)).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.working = None;
                match result {
                    Ok(result) => done(result, window, cx),
                    Err(error) => Toast::error(&error).show_in(window, cx),
                }
                this.read(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn switch(&mut self, id: String, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let done = move |switched: Switched, window: &mut Window, cx: &mut App| {
            let count = switched.changed.iter().filter(|version| version.enabled == on).count();
            let text = match on {
                true => t!("desktop.ark.imports.used", count = count),
                false => t!("desktop.ark.imports.released", count = count),
            };
            say_switched(text, &switched, true, window, cx);
        };
        self.work(id, move |id| api::arknights_import_switch(id, on), done, window, cx);
    }

    /// Asks with the number of versions and the names of those in use, then removes them.
    fn remove(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        // Packages of the same name that came at different times are one entry.
        let import = self.imports.get().and_then(|imports| imports.iter().find(|import| import.id == id));
        let package = import.filter(|import| import.packages == 0).map(|import| import.title.clone());
        cx.spawn_in(window, async move |this, cx| {
            let wanted = id.clone();
            let versions = match task::attempt(move || api::arknights_import_versions(&wanted)).await {
                Ok(versions) => versions,
                Err(error) => {
                    let _ = cx.update(|window, cx| Toast::error(&error).show_in(window, cx));
                    return;
                }
            };
            let used: Vec<_> = versions.iter().filter(|(_, enabled)| *enabled).map(|(name, _)| name).collect();
            let (title, mut notes) = match package {
                Some(name) => (
                    t!("desktop.ark.imports.removePackageTitle", count = versions.len(), name = name),
                    vec![say("removePackageHint")],
                ),
                None => (t!("desktop.ark.imports.removeTitle", count = versions.len()), Vec::new()),
            };
            let mut question = Question::new(title).danger().action(t!("common.actions.recycle"));
            if used.is_empty() {
                notes.push(t!("mods.delete.recycleHint"));
                question = question.detail(notes.join("\n"));
            } else {
                let name = |name: &&qaqr_core::api::arknights::ModName| {
                    let (part, version) = (part_label(&name.mod_name), version_label(&name.mod_name));
                    format!("{} · {part} · {version}", name.character_name)
                };
                let mut lines: Vec<_> = used.iter().take(LISTED).map(name).collect();
                if used.len() > LISTED {
                    lines.push(t!("desktop.arknights.andMore", count = used.len() - LISTED));
                }
                notes.push(t!("desktop.ark.imports.removeUsed", count = used.len()));
                question = question.detail(notes.join("\n")).lines(lines);
            }
            let Ok(agreed) = cx.update(|window, cx| question.confirm(window, cx)) else { return };
            if agreed.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    let done = |removed, window: &mut Window, cx: &mut App| say_removed(&removed, window, cx);
                    this.work(id, api::arknights_import_remove, done, window, cx);
                });
            }
        })
        .detach();
    }

    fn menu(&mut self, row: usize, cx: &mut Context<Self>) -> Menu {
        let Some(import) = self.import(row) else { return Menu::new() };
        let (id, busy) = (import.id.clone(), self.working.is_some());
        let (all_used, none_used) = (import.in_use == import.count, import.in_use == 0);
        let (to_use, to_release, to_remove) = (id.clone(), id.clone(), id);
        Menu::new()
            .item(
                MenuItem::new(say("show"))
                    .icon(Lucide::Layers)
                    .on_click(cx.listener(move |this, _, window, cx| this.show(row, window, cx))),
            )
            .separator()
            .item(MenuItem::new(say("useAll")).icon(Lucide::CheckCheck).disabled(busy || all_used).on_click(
                cx.listener(move |this, _, window, cx| this.switch(to_use.clone(), true, window, cx)),
            ))
            .item(MenuItem::new(say("releaseAll")).icon(Lucide::RotateCcw).disabled(busy || none_used).on_click(
                cx.listener(move |this, _, window, cx| this.switch(to_release.clone(), false, window, cx)),
            ))
            .separator()
            .item(
                MenuItem::new(say("remove"))
                    .icon(Lucide::Trash)
                    .danger()
                    .disabled(busy)
                    .on_click(cx.listener(move |this, _, window, cx| this.remove(to_remove.clone(), window, cx))),
            )
    }

    fn buttons(&self, import: &Import, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let busy = self.working.is_some();
        let (to_use, to_release, to_remove) = (import.id.clone(), import.id.clone(), import.id.clone());
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .child(
                IconButton::new("use all", Lucide::CheckCheck, say("useAll"))
                    .filled()
                    .loading(self.working.as_ref() == Some(&import.id))
                    .disabled(busy || import.in_use == import.count)
                    .on_click(cx.listener(move |this, _, window, cx| this.switch(to_use.clone(), true, window, cx))),
            )
            .child(
                IconButton::new("release all", Lucide::RotateCcw, say("releaseAll"))
                    .filled()
                    .disabled(busy || import.in_use == 0)
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.switch(to_release.clone(), false, window, cx)),
                    ),
            )
            .child(
                IconButton::new("remove", Lucide::Trash, say("remove"))
                    .filled()
                    .danger()
                    .disabled(busy)
                    .on_click(cx.listener(move |this, _, window, cx| this.remove(to_remove.clone(), window, cx))),
            )
    }

    fn row(&mut self, row: usize, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(import) = self.import(row).cloned() else { return div().into_any_element() };
        let tokens = cx.tokens().clone();
        let left_out =
            (import.left_out > 0).then(|| t!("desktop.ark.imports.leftOut", count = import.left_out).to_string());
        let about = match import.packages {
            0 => say("byPackage"),
            _ => import.sources.join("、"),
        };
        let about = SharedString::from([Some(about), left_out].into_iter().flatten().collect::<Vec<_>>().join(" · "));
        let size = self.sizes.get(&import.id).map(|size| bytes(*size)).unwrap_or_default();
        let fixed = |width: f32, text: String, color: Hsla| {
            div()
                .w(px(width))
                .flex()
                .flex_none()
                .justify_end()
                .text_size(text::SMALL)
                .text_color(color)
                .child(text)
        };
        let in_use = (import.in_use > 0).then(|| t!("desktop.ark.imports.inUse", count = import.in_use).to_string());
        div()
            .id("import")
            .size_full()
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(12.))
            .rounded(px(11.))
            .cursor_pointer()
            .hover(|style| style.bg(tokens.hover))
            .child(icon(Lucide::PackageOpen, px(18.), tokens.fg3))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(div().truncate().child(title(&import)))
                    .child(
                        div()
                            .id("about")
                            .truncate()
                            .text_size(text::SMALL)
                            .text_color(tokens.fg3)
                            .child(about.clone())
                            .tooltip(tooltip(about)),
                    ),
            )
            .child(fixed(96., t!("desktop.ark.imports.versions", count = import.count), tokens.fg2))
            .child(fixed(92., in_use.unwrap_or_default(), tokens.success))
            .child(fixed(72., size, tokens.fg2))
            .child(fixed(44., moment(import.at).1, tokens.fg3))
            .child(self.buttons(&import, cx))
            .context_menu(view_menu(cx, move |this, _, cx| this.menu(row, cx)))
            .on_click(cx.listener(move |this, _, window, cx| this.show(row, window, cx)))
            .into_any_element()
    }

    fn heading(&mut self, day: usize, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let tokens = cx.tokens();
        let name = self.days.get(day).map(|(name, _)| name.clone()).unwrap_or_default();
        div()
            .size_full()
            .px(px(10.))
            .flex()
            .items_center()
            .text_size(text::SMALL)
            .text_color(tokens.fg3)
            .child(name)
            .into_any_element()
    }

    fn body(&mut self, insets: Insets, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.rows.is_empty() {
            let page = div().size_full().pt(insets.top);
            return match &self.imports {
                Known::Reading => page
                    .px(px(16.))
                    .pt(insets.top + px(14.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .children((0..7).map(|_| Skeleton::new().height(px(46.)).corner(radius::CONTROL)))
                    .into_any_element(),
                Known::Failed(error) => {
                    let retry = cx.weak_entity();
                    page.p(px(16.))
                        .pt(insets.top + px(14.))
                        .child(InlineError::new(error.clone()).on_retry(move |_, cx| {
                            let _ = retry.update(cx, |this, cx| this.read(cx));
                        }))
                        .into_any_element()
                }
                Known::Here(imports) if imports.is_empty() => {
                    page.child(EmptyState::new(Lucide::PackageOpen, say("empty"))).into_any_element()
                }
                Known::Here(_) => page.child(EmptyState::new(Lucide::SearchX, say("nothing"))).into_any_element(),
            };
        }
        let counts = self.days.iter().map(|(_, count)| *count).collect();
        let keys: Vec<_> = (0..self.rows.len()).filter_map(|row| Some(self.import(row)?.id.clone())).collect();
        VirtualList::new("imports", &self.list, self.rows.len(), cx.processor(Self::row))
            .item_height(ROW)
            .padding(px(12.))
            .top(insets.top)
            .sections(counts, HEADING, cx.processor(Self::heading))
            .key(move |row, _, _| keys.get(row).cloned())
            .on_open(cx.listener(|this, row: &usize, window, cx| this.show(*row, window, cx)))
            .into_any_element()
    }
}

impl Render for ImportsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.imports.get().map_or(0, |imports| imports.len());
        let note = (count > 0).then(|| t!("desktop.ark.imports.count", count = count).into());
        let search = div().w(px(240.)).child(
            SearchField::new("search imports", self.query.clone())
                .placeholder(t!("common.actions.search"))
                .on_change(cx.listener(|this, query: &SharedString, _, cx| {
                    this.query = query.clone();
                    this.list.scroll_to_top();
                    this.arrange(cx);
                })),
        );
        let bar = Place::Imports.bar(note, vec![search.into_any_element()], &self.links, cx);
        let body = cx.processor(|this: &mut Self, insets: Insets, window: &mut Window, cx: &mut Context<Self>| {
            this.body(insets, window, cx)
        });
        Place::Imports.island(ScrollPage::new("imports page").bar(bar).body(body), cx)
    }
}
