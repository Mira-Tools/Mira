//! Presets of Arknights to and from others: as a file, or as text in a message.

use std::{cmp::Reverse, rc::Rc};

use qaqr_core::{
    api::{
        arknights::ModName,
        arknights_library::{Exported, Recipient, arknights_export},
        arknights_sets::{self as api, ImportPlan, Item, Presence},
        presets::Preset,
    },
    error::Result,
    task,
};
use qaqr_ui::{label::tooltip, prelude::*};

use super::shared;

const ROW: Pixels = px(54.);
const HEADING: Pixels = px(44.);
/// Longer texts do not fit most messengers.
const LONG: usize = 8000;

/// The entry of a menu that hands presets to others.
pub(super) fn item(ids: Vec<String>, name: String) -> MenuItem {
    MenuItem::new(t!("desktop.ark.sets.share")).icon(Lucide::Share2).submenu(move |_, _| {
        let (copied, (saved, name), (packed, title)) = (ids.clone(), (ids.clone(), name.clone()), (ids.clone(), name.clone()));
        Menu::new()
            .item(
                MenuItem::new(t!("desktop.ark.sets.shareText"))
                    .icon(Lucide::Copy)
                    .on_click(move |_, window, cx| copy(copied.clone(), window, cx)),
            )
            .item(
                MenuItem::new(t!("desktop.ark.sets.shareFile"))
                    .icon(Lucide::FileOutput)
                    .on_click(move |_, window, cx| write(saved.clone(), name.clone(), window, cx)),
            )
            .item(
                MenuItem::new(t!("desktop.ark.sets.shareMods"))
                    .icon(Lucide::Package)
                    .on_click(move |_, window, cx| pack(packed.clone(), title.clone(), window, cx)),
            )
    })
}

/// Runs something and hands over what came of it. A failure is said in the window.
fn run<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
    done: impl FnOnce(T, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    window
        .spawn(cx, async move |cx| {
            let result = task::attempt(work).await;
            let _ = cx.update(|window, cx| match result {
                Ok(value) => done(value, window, cx),
                Err(error) if qaqr_core::error::is_canceled(&error) => {}
                Err(error) => Toast::error(&error).show_in(window, cx),
            });
        })
        .detach();
}

fn copy(ids: Vec<String>, window: &mut Window, cx: &mut App) {
    let done = |text: String, window: &mut Window, cx: &mut App| {
        let length = text.len();
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        let toast = Toast::new(t!("desktop.ark.sets.copied"));
        if length > LONG {
            toast.warning().detail(t!("desktop.ark.sets.long", count = length)).show_in(window, cx);
        } else {
            toast.success().show_in(window, cx);
        }
    };
    run(move || api::arknights_share_text(&ids), done, window, cx);
}

pub(super) fn write(ids: Vec<String>, name: String, window: &mut Window, cx: &mut App) {
    let done = |file: Option<std::path::PathBuf>, window: &mut Window, cx: &mut App| {
        if let Some(file) = file {
            Toast::new(t!("mods.presets.exported", path = file.display())).success().show_in(window, cx);
        }
    };
    run(move || api::arknights_share_file(&ids, &name), done, window, cx);
}

/// Writes presets into an archive together with the versions they name.
fn pack(ids: Vec<String>, name: String, window: &mut Window, cx: &mut App) {
    let presets = shared(cx).read(cx).all().to_vec();
    let mut names: Vec<ModName> = Vec::new();
    for item in presets.iter().filter(|preset| ids.contains(&preset.id)).flat_map(|preset| &preset.mods) {
        let version = ModName::new(&item.character_name, &item.mod_name);
        if !names.contains(&version) {
            names.push(version);
        }
    }
    let done = |file: Option<(std::path::PathBuf, Exported)>, window: &mut Window, cx: &mut App| {
        let Some((file, done)) = file else { return };
        let toast = Toast::new(t!("mods.presets.exported", path = file.display()));
        if done.left_out.is_empty() {
            toast.success().show_in(window, cx);
        } else {
            let left: Vec<_> = done.left_out.iter().take(8).map(|(name, reason)| format!("{name}：{reason}")).collect();
            toast.warning().detail(left.join("\n")).show_in(window, cx);
        }
    };
    run(move || arknights_export(&names, &ids, Recipient::Computer, &name), done, window, cx);
}

/// Asks for a file with presets and shows what is in it.
pub(super) fn open_file(window: &mut Window, cx: &mut App) {
    let done = |plan: Option<ImportPlan>, window: &mut Window, cx: &mut App| {
        if let Some(plan) = plan {
            review(plan, window, cx);
        }
    };
    run(api::arknights_open_shared, done, window, cx);
}

/// Shows the presets of a copied text. Without one it asks for the text.
pub(super) fn paste(window: &mut Window, cx: &mut App) {
    let text = cx.read_from_clipboard().and_then(|item| item.text()).unwrap_or_default();
    window
        .spawn(cx, async move |cx| {
            let copied = text.clone();
            let plan = task::attempt(move || api::arknights_read_shared(&copied)).await;
            let _ = cx.update(|window, cx| match plan {
                Ok(plan) => review(plan, window, cx),
                Err(_) => ask_for_text(window, cx),
            });
        })
        .detach();
}

fn ask_for_text(window: &mut Window, cx: &mut App) {
    let text = cx.new(|cx| TextareaState::new(window, cx).placeholder(t!("desktop.ark.sets.pasteHint")));
    let focus = text.read(cx).focus_handle(cx);
    let shown = text.clone();
    Dialog::new(t!("desktop.ark.sets.paste"))
        .subtitle(t!("desktop.ark.sets.pasteDetail"))
        .focus(&focus)
        .body_with(move |_, _| TextArea::new(&shown).rows(6).mono())
        .buttons(move |_, cx| {
            let pasted = text.read(cx).value().to_string();
            vec![
                DialogButton::cancel(),
                DialogButton::new(t!("desktop.ark.sets.open")).primary().disabled(pasted.trim().is_empty()).on_click(
                    move |window, cx| {
                        let pasted = pasted.clone();
                        run(move || api::arknights_read_shared(&pasted), review, window, cx);
                    },
                ),
            ]
        })
        .open(window, cx);
}

/// What presets from someone else bring, before they are saved.
struct Review {
    plan: ImportPlan,
    /// The items of each preset, those that need a look first.
    order: Vec<Vec<usize>>,
    list: VirtualState,
    saving: bool,
    saved: Option<Box<dyn FnOnce(&mut App)>>,
}

/// Shows which versions of some presets are there, and adds them when the user agrees.
pub fn review(plan: ImportPlan, window: &mut Window, cx: &mut App) {
    review_then(plan, |_| {}, window, cx);
}

/// [`review`] that says when they were added.
pub fn review_then(plan: ImportPlan, saved: impl FnOnce(&mut App) + 'static, window: &mut Window, cx: &mut App) {
    let order = plan.presets.iter().map(|preset| {
        let mut items: Vec<usize> = (0..preset.items.len()).collect();
        items.sort_by_key(|item| Reverse(preset.items[*item].presence()));
        items
    });
    let order = order.collect();
    let view = cx.new(|cx| Review {
        plan,
        order,
        list: VirtualState::new(cx),
        saving: false,
        saved: Some(Box::new(saved)),
    });
    let own: Rc<std::cell::RefCell<Option<LayerHandle>>> = Rc::default();
    let (buttons, closing) = (view.clone(), own.clone());
    let handle = Sheet::new(t!("desktop.ark.sets.review"))
        .subtitle(t!("desktop.ark.sets.reviewDetail"))
        .width(px(560.))
        .fill()
        .body(view)
        .buttons(move |_, cx| {
            let (view, handle, saving) = (buttons.clone(), closing.clone(), buttons.read(cx).saving);
            vec![
                DialogButton::cancel(),
                DialogButton::new(t!("desktop.ark.sets.add")).primary().keep_open().busy(saving).on_click(
                    move |window, cx| {
                        if let Some(handle) = handle.borrow().clone() {
                            view.update(cx, |view, cx| view.save(handle, window, cx));
                        }
                    },
                ),
            ]
        })
        .open(window, cx);
    *own.borrow_mut() = Some(handle);
}

/// Where a version can be found, when its sender said so.
fn link(address: &str) -> Option<IconButton> {
    let address = address.to_owned();
    (!address.is_empty()).then(|| {
        IconButton::new("link", Lucide::ExternalLink, address.clone())
            .small()
            .on_click(move |_, _, cx| cx.open_url(&address))
    })
}

/// A version in a list with what is known of it.
fn row(item: &Item, about: String, presence: Presence, tokens: &Tokens) -> Div {
    let (mark, tone, hint) = match presence {
        Presence::Here => (Lucide::Check, Tone::Success, "desktop.ark.sets.here"),
        Presence::Similar => (Lucide::CircleQuestionMark, Tone::Warning, "desktop.ark.sets.similar"),
        Presence::Missing => (Lucide::CircleDashed, Tone::Neutral, "desktop.ark.sets.missing"),
    };
    let name = if item.name.is_empty() { about.clone() } else { item.name.clone() };
    let note = [about, item.author.clone()].into_iter().filter(|text| !text.is_empty() && *text != name);
    let note = note.collect::<Vec<_>>().join(" · ");
    div()
        .size_full()
        .px(px(8.))
        .flex()
        .items_center()
        .gap(px(10.))
        .child(
            div().id("presence").flex_none().child(icon(mark, px(16.), tone.color(tokens))).tooltip(tooltip(t!(hint))),
        )
        .child(
            div()
                .id("name")
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(div().truncate().child(name.clone()))
                .child(div().truncate().text_size(text::SMALL).text_color(tokens.fg3).child(note.clone()))
                .tooltip(tooltip(if note.is_empty() { name } else { format!("{name}\n{note}") })),
        )
}

impl Review {
    fn save(&mut self, handle: LayerHandle, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.saving, true) {
            return;
        }
        cx.notify();
        let plan = self.plan.clone();
        cx.spawn_in(window, async move |this, cx| {
            let saved = task::attempt(move || api::arknights_save_shared(plan)).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.saving = false;
                match saved {
                    Ok(saved) => {
                        Toast::new(t!("desktop.ark.sets.added", count = saved.len())).success().show_in(window, cx);
                        if let Some(first) = saved.first() {
                            shared(cx).update(cx, |presets, cx| presets.announce_new(&first.id, cx));
                        }
                        handle.close(window, cx);
                        if let Some(done) = this.saved.take() {
                            done(cx);
                        }
                    }
                    Err(error) => Toast::error(&error).show_in(window, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn place(&self, mut row: usize) -> Option<(usize, usize)> {
        for (preset, items) in self.order.iter().enumerate() {
            match items.get(row) {
                Some(item) => return Some((preset, *item)),
                None => row -= items.len(),
            }
        }
        None
    }

    fn item(&mut self, at: usize, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some((preset, at)) = self.place(at) else { return div().into_any_element() };
        let planned = &self.plan.presets[preset].items[at];
        let presence = planned.presence();
        let accepted = planned.accepted;
        row(&planned.item, planned.about.clone(), presence, cx.tokens())
            .when(!planned.similar.is_empty(), |line| {
                line.child(Checkbox::new("accept", accepted).label(t!("desktop.ark.sets.accept")).on_change(cx.listener(
                    move |this, on: &bool, _, cx| {
                        this.plan.presets[preset].items[at].accepted = *on;
                        cx.notify();
                    },
                )))
            })
            .children(link(&planned.item.link).filter(|_| presence != Presence::Here))
            .into_any_element()
    }

    fn heading(&mut self, at: usize, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(preset) = self.plan.presets.get(at) else { return div().into_any_element() };
        let tokens = cx.tokens().clone();
        let count = |wanted: Presence| preset.items.iter().filter(|item| item.presence() == wanted).count();
        let counts = [
            (count(Presence::Here), "desktop.ark.sets.hereCount"),
            (count(Presence::Similar), "desktop.ark.sets.similarCount"),
            (count(Presence::Missing), "desktop.ark.sets.missingCount"),
            (preset.originals.len(), "desktop.ark.sets.originalCount"),
        ];
        let counts: Vec<_> = counts.into_iter().filter(|(count, _)| *count > 0).map(|(count, key)| t!(key, count = count)).collect();
        div()
            .size_full()
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(preset.name.clone()))
            .when(preset.only, |line| line.child(Badge::new(t!("desktop.ark.sets.only"))))
            .child(div().flex_1())
            .child(div().flex_none().text_size(text::SMALL).text_color(tokens.fg3).child(counts.join(" · ")))
            .into_any_element()
    }
}

impl Render for Review {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let counts: Vec<_> = self.order.iter().map(Vec::len).collect();
        VirtualList::new("shared", &self.list, counts.iter().sum(), cx.processor(Self::item))
            .item_height(ROW)
            .sections(counts, HEADING, cx.processor(Self::heading))
            .padding(px(12.))
    }
}

/// The versions a preset from someone else still misses.
pub(super) fn missing(preset: &Preset, window: &mut Window, cx: &mut App) {
    let (name, preset) = (super::name(preset), preset.clone());
    let list = VirtualState::new(cx);
    run(
        move || Ok(api::arknights_wanted(&preset)),
        move |items: Vec<(Item, String)>, window, cx| {
            let items = Rc::new(items);
            Sheet::new(t!("desktop.ark.sets.missingTitle", name = name))
                .subtitle(t!("desktop.ark.sets.missingDetail"))
                .width(px(520.))
                .fill()
                .body_with(move |_, cx| {
                    let (items, tokens) = (items.clone(), cx.tokens().clone());
                    VirtualList::new("missing", &list, items.len(), move |at, _, _| {
                        let (item, about) = &items[at];
                        row(item, about.clone(), Presence::Missing, &tokens).children(link(&item.link))
                    })
                    .item_height(ROW)
                    .padding(px(12.))
                })
                .buttons(|_, _| vec![DialogButton::close()])
                .open(window, cx);
        },
        window,
        cx,
    );
}
