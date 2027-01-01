//! The folder in which new downloads are noticed.

use std::path::PathBuf;

use qaqr_core::{
    api::arknights_transfer::{FOLDER_CHANGED, arknights_choose_watch_folder, arknights_clear_watch_folder, arknights_watch_folder},
    error::canceled,
    task,
};
use qaqr_ui::prelude::*;

use crate::{
    games::open_path,
    status::{Acting, Acts, Status, act, handler},
};

#[derive(Clone, Default)]
struct Watched {
    folder: Option<PathBuf>,
    is_there: bool,
}

fn read() -> Watched {
    let folder = arknights_watch_folder();
    Watched { is_there: folder.as_ref().is_some_and(|folder| folder.is_dir()), folder }
}

pub struct WatchRow {
    status: Entity<Status<Watched>>,
    acting: Acting,
}

impl Acts for WatchRow {
    fn acting(&mut self) -> &mut Acting {
        &mut self.acting
    }
}

impl WatchRow {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // It can be chosen where an import begins too.
        cx.spawn(async |this, cx| {
            let mut changes = FOLDER_CHANGED.stream();
            while changes.next().await.is_some() {
                let told = this.update(cx, |row: &mut Self, cx| row.status.update(cx, |status, cx| status.refresh(cx)));
                if told.is_err() {
                    break;
                }
            }
        })
        .detach();
        Self { status: Status::new(&[], || Ok(read()), window, cx), acting: Acting::default() }
    }

    pub fn show(&mut self, shown: bool, cx: &mut Context<Self>) {
        self.acting.clear();
        self.status.update(cx, |status, cx| status.show(shown, cx));
    }

    fn change(&mut self, choose: bool, cx: &mut Context<Self>) {
        let work = move || {
            if choose {
                // The picker was closed.
                arknights_choose_watch_folder()?.ok_or_else(canceled)?;
            } else {
                arknights_clear_watch_folder()?;
            }
            Ok(read())
        };
        let done = |row: &mut Self, state, cx: &mut Context<Self>| {
            row.status.update(cx, |status, cx| status.publish(state, cx));
        };
        act(self, "change", task::attempt(work), done, cx);
    }
}

impl Render for WatchRow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Watched { folder, is_there } = self.status.read(cx).value().cloned().unwrap_or_default();
        let mut row = PathRow::new("watch", t!("desktop.ark.watch.title"), folder.as_deref())
            .description(t!("desktop.ark.watch.hint"))
            .busy(self.acting.is_busy())
            .on_choose(handler(cx, |row: &mut Self, _, cx| row.change(true, cx)));
        if let Some(error) = self.acting.error() {
            row = row.note(Tone::Danger, error.clone());
        } else if folder.is_some() && !is_there {
            row = row.note(Tone::Warning, t!("desktop.ark.watch.missing"));
        }
        if let Some(folder) = folder {
            row = row
                .on_clear(handler(cx, |row: &mut Self, _, cx| row.change(false, cx)))
                .on_open(move |_, cx| open_path(&folder, cx));
        }
        row
    }
}
