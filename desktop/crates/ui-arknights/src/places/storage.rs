//! What the library and everything made from it takes on disk. Each size is shown when it is
//! known; nothing waits for the others.

mod duplicates;

use std::{collections::HashMap, rc::Rc};

use qaqr_core::{
    api::{arknights_storage as api, desktop},
    error::{Result, is_canceled},
    games::arknights::view::listed::Tab,
    task::{self, CancelToken},
};
use qaqr_ui::prelude::*;

use super::Place;
use crate::{
    actions::quietly,
    library::ArknightsLibrary,
    page::{Links, Target},
};
use api::{Amount, Cleared, Database, Found, Item, Removed, Same, Versions};

/// As wide as a page of settings.
const COLUMN: Pixels = px(860.);
/// Less than this is not worth writing the database anew.
const WORTH: u64 = 32 << 20;

/// `1.5 GB`.
pub(crate) fn bytes(value: u64) -> String {
    const KB: u64 = 1024;
    match value {
        0..KB => format!("{value} B"),
        KB..0x10_0000 => format!("{} KB", (value as f64 / 1024.).round()),
        0x10_0000..0x4000_0000 => format!("{:.1} MB", value as f64 / 1_048_576.),
        _ => format!("{:.1} GB", value as f64 / 1_073_741_824.),
    }
}

fn say(name: &str) -> String {
    t!(format!("desktop.ark.storage.{name}"))
}

fn amount(amount: Amount) -> String {
    t!("desktop.ark.storage.amount", count = amount.count, size = bytes(amount.bytes))
}

/// Says how many versions went to the recycle bin, and why others did not.
pub(super) fn say_removed(removed: &Removed, window: &mut Window, cx: &mut App) {
    let count = removed.removed;
    let toast = match removed.failed.first() {
        None => Toast::new(t!("desktop.ark.storage.removed", count = count)).success(),
        Some((_, reason)) => {
            let failed = removed.failed.len();
            Toast::new(t!("desktop.ark.storage.removedPartly", count = count, failed = failed))
                .detail(reason.clone())
                .warning()
        }
    };
    toast.show_in(window, cx);
}

/// Something that is being found out.
#[derive(Default)]
pub(super) enum Known<T> {
    #[default]
    Reading,
    Failed(SharedString),
    Here(T),
}

impl<T> Known<T> {
    pub fn get(&self) -> Option<&T> {
        match self {
            Self::Here(value) => Some(value),
            _ => None,
        }
    }
    /// Takes an answer. What is known stays when reading it again was given up.
    pub fn receive(&mut self, answer: Result<T>) {
        match answer {
            Ok(value) => *self = Self::Here(value),
            Err(error) if is_canceled(&error) => {}
            Err(error) => *self = Self::Failed(format!("{error:#}").into()),
        }
    }
}

/// What the page is doing. One thing at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Work {
    Clear(Item),
    Compact,
    Covers,
}

pub struct StoragePage {
    links: Links,
    versions: Known<Versions>,
    same: Known<Rc<Vec<Same>>>,
    /// The items there are, in order, and what is known of each.
    present: Vec<Item>,
    items: HashMap<Item, Known<Option<Found>>>,
    database: Known<Database>,
    /// Covers that are still to be written in the smaller form.
    covers_left: usize,
    work: Option<Work>,
    cancel: CancelToken,
    /// What is being read. It ends with the page.
    reading: Vec<Task<()>>,
    /// How many of them have not ended.
    open: usize,
}

impl Drop for StoragePage {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

impl StoragePage {
    pub fn new(links: Links, _: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.spawn(async |this, cx| {
            let mut changes = api::COVERS_LEFT.stream();
            while let Some(left) = changes.latest().await {
                let told = this.update(cx, |this, cx| {
                    let is_done = left == 0 && this.covers_left > 0;
                    this.covers_left = left;
                    if is_done && this.work.is_none() {
                        this.read(cx);
                    }
                    cx.notify();
                });
                if told.is_err() {
                    break;
                }
            }
        })
        .detach();
        let mut this = Self {
            links,
            versions: Known::default(),
            same: Known::default(),
            present: Vec::new(),
            items: HashMap::new(),
            database: Known::default(),
            covers_left: api::arknights_covers_left(),
            work: None,
            cancel: CancelToken::new(),
            reading: Vec::new(),
            open: 0,
        };
        this.read(cx);
        this
    }

    /// Looks at everything again. What is shown stays until the new size is there.
    fn read(&mut self, cx: &mut Context<Self>) {
        self.cancel.cancel();
        self.cancel = CancelToken::new();
        let (all, same) = (self.cancel.clone(), self.cancel.clone());
        let versions = cx.spawn(async move |this, cx| {
            let found = task::attempt(move || api::arknights_storage_versions(&all)).await;
            let _ = this.update(cx, |this, cx| {
                this.versions.receive(found);
                cx.notify();
            });
            let found = task::attempt(move || api::arknights_storage_duplicates(&same)).await;
            let _ = this.update(cx, |this, cx| {
                this.same.receive(found.map(Rc::new));
                this.ended(cx);
            });
        });
        let items = cx.spawn(async move |this, cx| {
            let present = task::run(api::arknights_storage_items).await;
            let asked = present.clone();
            let _ = this.update(cx, |this, cx| {
                this.items.retain(|item, _| present.contains(item));
                this.present = present;
                cx.notify();
            });
            for item in asked {
                let found = task::attempt(move || api::arknights_storage_item(item)).await;
                let _ = this.update(cx, |this, cx| {
                    this.items.entry(item).or_default().receive(found);
                    cx.notify();
                });
            }
            let _ = this.update(cx, |this, cx| this.ended(cx));
        });
        let database = cx.spawn(async move |this, cx| {
            let found = task::attempt(api::arknights_storage_database).await;
            let _ = this.update(cx, |this, cx| {
                this.database.receive(found);
                this.ended(cx);
            });
        });
        self.reading = vec![versions, items, database];
        self.open = self.reading.len();
        cx.notify();
    }

    fn ended(&mut self, cx: &mut Context<Self>) {
        self.open = self.open.saturating_sub(1);
        cx.notify();
    }

    /// Clears something after the user agreed, says what came of it and looks again.
    fn clear(&mut self, work: Work, cx: &mut Context<Self>) {
        if self.work.is_some() {
            return;
        }
        self.work = Some(work);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let cleared = task::attempt(move || match work {
                Work::Clear(item) => api::arknights_storage_clear(item),
                Work::Compact => api::arknights_storage_compact(),
                Work::Covers => api::arknights_storage_clear_covers(),
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                this.work = None;
                match cleared {
                    Ok(Cleared { freed, failed: 0 }) => {
                        Toast::new(t!("desktop.ark.storage.cleared", size = bytes(freed))).success().show(cx)
                    }
                    Ok(Cleared { freed, failed }) => {
                        let text = t!("desktop.ark.storage.clearedPartly", size = bytes(freed), count = failed);
                        Toast::new(text).warning().show(cx)
                    }
                    Err(error) if is_canceled(&error) => {}
                    Err(error) => Toast::error(&error).show(cx),
                }
                if matches!(work, Work::Clear(Item::Stills | Item::Previews)) {
                    ArknightsLibrary::global(cx).update(cx, |library, cx| library.pictures_cleared(cx));
                }
                this.read(cx);
            });
        })
        .detach();
    }

    fn ask(&self, work: Work, question: Question, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        question.then(window, cx, move |_, cx| {
            let _ = this.update(cx, |this, cx| this.clear(work, cx));
        });
    }

    fn clear_button(&self, work: Work, label: String, possible: bool) -> Button {
        let id = SharedString::from(format!("{work:?}"));
        Button::new(id, label).loading(self.work == Some(work)).disabled(!possible || self.work.is_some())
    }

    /// The share each kind of thing has of everything that is known so far.
    fn shares(&self) -> (u64, ShareBar) {
        let item = |item: Item| self.items.get(&item).and_then(Known::get).and_then(Option::as_ref);
        let sum = |items: &[Item]| items.iter().filter_map(|own| Some(item(*own)?.files.bytes)).sum::<u64>();
        let versions = self.versions.get().map_or(0, |versions| versions.all.bytes);
        let database = self.database.get().map_or(0, |database| database.bytes);
        let shares = [
            ("versions", versions),
            ("bundles", sum(&[Item::Bundles, Item::Patches, Item::Variants])),
            ("textures", sum(&[Item::Textures])),
            ("pictures", sum(&[Item::Previews, Item::Stills]) + database),
            ("originals", sum(&[Item::Originals])),
            ("rest", sum(&[Item::Backup, Item::Leftovers])),
        ];
        let total = shares.iter().map(|(_, bytes)| bytes).sum::<u64>();
        let bar = shares.into_iter().enumerate().filter(|(_, (_, bytes))| *bytes > 0).fold(
            ShareBar::new("shares").format(|value| bytes(value as u64)),
            |bar, (hue, (name, bytes))| bar.share(say(&format!("shares.{name}")), bytes as f64).hue(hue),
        );
        (total, bar)
    }

    fn link(&self, id: &'static str, target: Target) -> Button {
        let open = self.links.open.clone();
        Button::new(id, say("show"))
            .on_click(move |_, window, cx| open(target.clone(), None, window, cx))
    }

    fn versions(&self, cx: &mut Context<Self>) -> SettingGroup {
        let group = SettingGroup::new(say("versions"));
        let versions = match &self.versions {
            Known::Reading => return group.children((0..3).map(|_| waiting())),
            Known::Failed(error) => return group.child(failed(error, cx)),
            Known::Here(versions) => versions,
        };
        let tabs: Vec<Tab> = versions.tabs.iter().map(|(tab, _)| *tab).collect();
        let open = self.links.open.clone();
        let kinds = versions.tabs.iter().fold(
            RankBars::new("kinds").name_width(px(170.)).format(|value| bytes(value as u64)),
            |bars, (tab, own)| bars.row(format!("{} · {}", tab.name(), own.count), own.bytes as f64),
        );
        let kinds = kinds.on_click(move |at, window, cx| {
            if let Some(tab) = tabs.get(*at) {
                open(Target::Tab(*tab), None, window, cx);
            }
        });
        let row = |name: &'static str, own: Amount, query: &'static str| {
            SettingRow::new(name, say(name))
                .description(say(&format!("{name}Hint")))
                .control(value(amount(own), own.count > 0, cx))
                .when(own.count > 0, |row| row.control(self.link(name, Target::Versions(query.into()))))
        };
        let same = SettingRow::new("same", say("same")).description(say("sameHint"));
        let same = match &self.same {
            Known::Reading => same.control(Skeleton::new().width(px(110.)).height(px(14.))),
            Known::Failed(error) => same.note(Tone::Warning, error.clone()),
            Known::Here(groups) if groups.is_empty() => same.control(value(say("sameNone"), false, cx)),
            Known::Here(groups) => {
                let spare = groups.iter().map(Same::spare).sum();
                let (groups, page) = (groups.clone(), cx.entity());
                same.control(value(amount(spare), true, cx)).control(
                    Button::new("show same", say("show"))
                        .disabled(self.work.is_some())
                        .on_click(move |_, window, cx| duplicates::open(groups.clone(), page.clone(), window, cx)),
                )
            }
        };
        group
            .action(value(amount(versions.all), true, cx))
            .children((versions.all.count > 0).then(|| div().py(px(8.)).child(kinds)))
            .child(row("never", versions.never, "是:从未使用"))
            .child(row("idle", versions.idle, "是:很久没用"))
            .child(same)
    }

    fn item(&self, item: Item, cx: &mut Context<Self>) -> Option<AnyElement> {
        let row = SettingRow::new(SharedString::from(item.id()), item.name()).description(item.details());
        let found = match self.items.get(&item) {
            Some(Known::Here(found)) => found.as_ref()?,
            Some(Known::Failed(error)) => return Some(row.note(Tone::Warning, error.clone()).into_any_element()),
            None | Some(Known::Reading) => {
                return Some(row.control(Skeleton::new().width(px(70.)).height(px(14.))).into_any_element());
            }
        };
        let is_partial = !found.denied && found.clearable.bytes > 0 && found.clearable != found.files;
        let clear = self
            .clear_button(Work::Clear(item), say("clear"), !found.denied && found.clearable.bytes > 0)
            .on_click(cx.listener(move |this, _, window, cx| this.ask_to_clear(item, window, cx)));
        let row = if found.denied {
            row.note(Tone::Warning, say("admin"))
        } else {
            row.control(value(bytes(found.files.bytes), true, cx))
        };
        let row = row.when(is_partial, |row| {
            row.note(Tone::Info, t!("desktop.ark.storage.clearable", size = bytes(found.clearable.bytes)))
        });
        Some(row.control(clear).control(folder_button(&found.folder)).into_any_element())
    }

    fn ask_to_clear(&mut self, item: Item, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Known::Here(Some(found))) = self.items.get(&item) else { return };
        let size = t!("desktop.ark.storage.clearSize", size = bytes(found.clearable.bytes));
        let question = Question::new(t!("desktop.ark.storage.clearTitle", name = item.name()))
            .detail(size + &say(&format!("items.{}.question", item.id())))
            .action(say("clear"))
            .danger();
        self.ask(Work::Clear(item), question, window, cx);
    }

    fn database(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let row = SettingRow::new("database", say("database"));
        let database = match &self.database {
            Known::Reading => {
                return vec![row.control(Skeleton::new().width(px(70.)).height(px(14.))).into_any_element()];
            }
            Known::Failed(error) => return vec![row.note(Tone::Warning, error.clone()).into_any_element()],
            Known::Here(database) => database,
        };
        let Database { file, covers, orphaned, free, .. } = database.clone();
        let is_worth = free >= WORTH;
        let compact = self.clear_button(Work::Compact, say("compact"), is_worth).on_click(cx.listener(
            move |this, _, window, cx| {
                let question = Question::new(say("compactTitle"))
                    .detail(t!("desktop.ark.storage.compactHint", size = bytes(free)))
                    .action(say("compact"));
                this.ask(Work::Compact, question, window, cx);
            },
        ));
        let row = row
            .description(t!("desktop.ark.storage.databaseHint", covers = bytes(covers.bytes)))
            .control(value(bytes(database.bytes), true, cx))
            .control(compact)
            .control(folder_button(&file));
        let row = if self.covers_left > 0 {
            row.note(Tone::Info, t!("desktop.ark.storage.encoding", count = self.covers_left))
        } else if is_worth {
            row.note(Tone::Info, t!("desktop.ark.storage.compactable", size = bytes(free)))
        } else {
            row
        };
        let gone = (orphaned.count > 0).then(|| {
            let clear = self.clear_button(Work::Covers, say("clear"), true).on_click(cx.listener(
                move |this, _, window, cx| {
                    let name = say("orphanedCovers");
                    let question = Question::new(t!("desktop.ark.storage.clearTitle", name = name))
                        .detail(t!("desktop.ark.storage.orphanedQuestion", size = bytes(orphaned.bytes)))
                        .action(say("clear"))
                        .danger();
                    this.ask(Work::Covers, question, window, cx);
                },
            ));
            SettingRow::new("orphaned covers", say("orphanedCovers"))
                .description(say("orphanedHint"))
                .control(value(amount(orphaned), true, cx))
                .control(clear)
                .into_any_element()
        });
        [Some(row.into_any_element()), gone].into_iter().flatten().collect()
    }

    fn items(&self, items: &[Item], cx: &mut Context<Self>) -> Vec<AnyElement> {
        let present = self.present.iter().filter(|item| items.contains(item));
        present.filter_map(|item| self.item(*item, cx)).collect()
    }
}

/// A size or a number at the right of a row.
fn value(text: impl Into<SharedString>, some: bool, cx: &App) -> Div {
    let tokens = cx.tokens();
    div().flex_none().text_color(if some { tokens.fg } else { tokens.fg3 }).child(text.into())
}

/// The place of a row that is not known yet.
fn waiting() -> impl IntoElement {
    div()
        .h(px(52.))
        .flex()
        .items_center()
        .justify_between()
        .child(Skeleton::new().width(px(140.)).height(px(14.)))
        .child(Skeleton::new().width(px(90.)).height(px(14.)))
}

fn folder_button(path: &std::path::Path) -> IconButton {
    let path = path.to_path_buf();
    IconButton::new(SharedString::from(format!("open {}", path.display())), Lucide::FolderOpen, t!("arknights.version.folder"))
        .filled()
        .on_click(move |_, window, cx| {
            let path = path.clone();
            quietly(move || desktop::open_path_in_explorer(&path), window, cx);
        })
}

fn failed(error: &SharedString, cx: &mut Context<StoragePage>) -> impl IntoElement + use<> {
    let retry = cx.weak_entity();
    div().py(px(10.)).child(InlineError::new(error.clone()).on_retry(move |_, cx| {
        let _ = retry.update(cx, |this, cx| this.read(cx));
    }))
}

impl Render for StoragePage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (total, shares) = self.shares();
        let refresh = IconButton::new("refresh", Lucide::RefreshCw, t!("common.actions.refresh"))
            .loading(self.open > 0)
            .disabled(self.work.is_some())
            .on_click(cx.listener(|this, _, _, cx| this.read(cx)));
        let note = (total > 0).then(|| t!("desktop.ark.storage.total", size = bytes(total)).into());
        let bar = Place::Storage.bar(note, vec![refresh.into_any_element()], &self.links, cx);
        let generated = self.items(&Item::GENERATED, cx);
        let other = self.items(&Item::OTHER, cx);
        let content = div()
            .w_full()
            .max_w(COLUMN)
            .mx_auto()
            .pt(px(8.))
            .pb(px(24.))
            .flex()
            .flex_col()
            .gap(px(30.))
            .child(shares)
            .child(self.versions(cx))
            .when(!generated.is_empty(), |page| page.child(SettingGroup::new(say("generated")).children(generated)))
            .child(SettingGroup::new(say("other")).children(self.database(cx)).children(other));
        Place::Storage.island(ScrollPage::new("storage").bar(bar).child(content), cx)
    }
}
