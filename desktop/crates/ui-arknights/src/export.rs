//! Writing versions, presets or a part into files for somebody else, or for working on them.

use std::path::{Path, PathBuf};

use qaqr_core::{
    api::{
        arknights::ModName,
        arknights_library::{
            Base, Exported, LIVE_EDIT_CHANGED, LiveEdit, Recipient, arknights_export, arknights_export_part,
            arknights_live_edit, arknights_start_live_edit, arknights_stop_live_edit,
        },
        desktop,
    },
    games::arknights::{layout::version_label, service},
    task,
};
use qaqr_ui::{label::tooltip, prelude::*};

use crate::{actions::quietly, places::bytes};

fn say(name: &str) -> String {
    t!(&format!("desktop.ark.export.{name}"))
}

/// Asks whom an archive of these versions is for, then where it goes.
pub fn open(names: Vec<ModName>, window: &mut Window, cx: &mut App) {
    if names.is_empty() {
        return;
    }
    let title = match names.as_slice() {
        [only] => version_label(&only.mod_name).to_owned(),
        names => t!("desktop.ark.export.several", count = names.len()),
    };
    let recipient = cx.new(|_| Recipient::default());
    let shown = recipient.clone();
    Dialog::new(say("version"))
        .subtitle(title.clone())
        .small()
        .body_with(move |_, cx| {
            let (chosen, view) = (*shown.read(cx), shown.clone());
            let choice = |recipient: Recipient, name: &str| (recipient, say(name), say(&format!("{name}Hint")));
            let choices = [choice(Recipient::Computer, "computer"), choice(Recipient::Phone, "phone")];
            let mut list = RadioList::new("recipient", chosen);
            for (recipient, label, hint) in choices {
                list = list.option(recipient, label).description(hint);
            }
            list.on_change(move |recipient: &Recipient, _, cx| {
                let recipient = *recipient;
                view.update(cx, |own, cx| {
                    *own = recipient;
                    cx.notify();
                });
            })
        })
        .buttons(move |_, _| {
            let (names, title, recipient) = (names.clone(), title.clone(), recipient.clone());
            vec![
                DialogButton::cancel(),
                DialogButton::new(say("choose")).primary().on_click(move |window, cx| {
                    let recipient = *recipient.read(cx);
                    write(names.clone(), Vec::new(), recipient, title.clone(), window, cx);
                }),
            ]
        })
        .open(window, cx);
}

/// Writes an archive where the user wants it and says what came of it.
pub fn write(
    names: Vec<ModName>,
    presets: Vec<String>,
    recipient: Recipient,
    title: String,
    window: &mut Window,
    cx: &mut App,
) {
    window
        .spawn(cx, async move |cx| {
            let done = task::attempt(move || arknights_export(&names, &presets, recipient, &title)).await;
            let _ = cx.update(|window, cx| match done {
                Ok(Some((file, done))) => say_exported(&file, &done, window, cx),
                Ok(None) => {}
                Err(error) => Toast::error(&error).show_in(window, cx),
            });
        })
        .detach();
}

fn say_exported(file: &Path, done: &Exported, window: &mut Window, cx: &mut App) {
    let text = t!("desktop.ark.export.done", count = done.versions, size = bytes(done.bytes));
    let left: Vec<_> = done.left_out.iter().take(8).map(|(name, reason)| format!("{name}：{reason}")).collect();
    let toast = if left.is_empty() { Toast::new(text).success() } else { Toast::new(text).warning().detail(left.join("\n")) };
    let file = file.to_owned();
    toast
        .action(t!("arknights.version.folder"), move |window, cx| {
            let file = file.clone();
            quietly(move || desktop::open_path_in_explorer(&file), window, cx);
        })
        .show_in(window, cx);
}

/// Whether the tools can write a part out.
pub fn can_edit() -> bool {
    service::supports_capability("export-v1")
}

/// Leads back to the folder that is followed.
pub fn current_item() -> Option<MenuItem> {
    let live = arknights_live_edit()?;
    let item = MenuItem::new(say("current")).icon(Lucide::RefreshCw).trailing(live.title);
    Some(item.on_click(|_, window, cx| open_workshop(window, cx)))
}

/// Writes a part for an author and offers to follow the folder.
pub fn part(base: Base, title: String, window: &mut Window, cx: &mut App) {
    window
        .spawn(cx, async move |cx| {
            let name = title.clone();
            let done = task::attempt(move || arknights_export_part(&base, &name)).await;
            let _ = cx.update(|window, cx| match done {
                Ok(Some(folder)) => workshop(folder, title, window, cx),
                Ok(None) => {}
                Err(error) => Toast::error(&error).show_in(window, cx),
            });
        })
        .detach();
}

/// The folder an author works in, and whether it is followed.
struct Workshop {
    folder: PathBuf,
    title: String,
    live: Option<LiveEdit>,
    error: Option<SharedString>,
}

/// Opens the sheet for the folder that is followed now.
fn open_workshop(window: &mut Window, cx: &mut App) {
    if let Some(live) = arknights_live_edit() {
        workshop(live.folder, live.title, window, cx);
    }
}

fn workshop(folder: PathBuf, title: String, window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| {
        cx.spawn(async |this, cx| {
            let mut changes = LIVE_EDIT_CHANGED.stream();
            while let Some(live) = changes.latest().await {
                let update = this.update(cx, |this: &mut Workshop, cx| {
                    this.live = live.filter(|live| live.folder == this.folder);
                    cx.notify();
                });
                if update.is_err() {
                    break;
                }
            }
        })
        .detach();
        let live = arknights_live_edit().filter(|live| live.folder == folder);
        Workshop { folder, title: title.clone(), live, error: None }
    });
    Sheet::new(say("workshop"))
        .subtitle(title)
        .width(px(440.))
        .body(view)
        .buttons(|_, _| vec![DialogButton::close()])
        .open(window, cx);
}

impl Workshop {
    fn follow(&mut self, on: bool, cx: &mut Context<Self>) {
        if !on {
            arknights_stop_live_edit();
            return;
        }
        let (folder, title) = (self.folder.clone(), self.title.clone());
        cx.spawn(async move |this, cx| {
            let result = task::attempt(move || arknights_start_live_edit(&folder, &title)).await;
            let _ = this.update(cx, |this, cx| {
                this.error = result.err().map(|error| error.to_string().into());
                cx.notify();
            });
        })
        .detach();
    }
}

impl Render for Workshop {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = cx.tokens().clone();
        let path = self.folder.clone();
        let on = self.live.is_some();
        let state = match &self.live {
            None => say("liveHint"),
            Some(live) if live.updates == 0 => say("liveWaiting"),
            Some(live) => t!("desktop.ark.export.liveUpdated", count = live.updates),
        };
        let error = self.error.clone().or_else(|| self.live.as_ref()?.error.clone().map(SharedString::from));
        div()
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(div().text_color(tokens.fg2).child(say("workshopNote")))
            .child(
                div()
                    .id("path")
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().min_w_0().truncate().child(self.folder.display().to_string()))
                    .tooltip(tooltip(self.folder.display().to_string()))
                    .child(Button::new("open", t!("arknights.version.folder")).icon(Lucide::FolderOpen).on_click(
                        move |_, window, cx| {
                            let path = path.clone();
                            quietly(move || desktop::open_path_in_explorer(&path), window, cx);
                        },
                    )),
            )
            .child(
                SettingGroup::new("").child(
                    SettingRow::new("live", say("live")).description(state).control(
                        Switch::new("live-switch", on).on_change(cx.listener(|this, on: &bool, _, cx| this.follow(*on, cx))),
                    ),
                ),
            )
            .children(error.map(|error| Notice::new(Tone::Warning, error)))
    }
}
