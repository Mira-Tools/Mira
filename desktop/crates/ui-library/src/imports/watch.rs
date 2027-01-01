//! New files in the folder the user chose for downloads.

use std::{cell::RefCell, path::PathBuf, rc::Rc};

use qaqr_core::{
    api::arknights_transfer::{self as transfer, FILES_FOUND},
    games::arknights::GAME,
    system::files,
    task,
};
use qaqr_ui::{prelude::*, session::LibraryTarget};

use super::{ImportTarget, sheet::ImportSheet, start};

const KEY: &str = "watched-folder";

/// Offers new downloads for import in this window, those of one time together.
pub fn offer_downloads(window: &Window, cx: &mut App) {
    let window = window.window_handle();
    cx.spawn(async move |cx| {
        // Groups nobody answered yet are one question.
        let waiting: Rc<RefCell<Vec<PathBuf>>> = Rc::default();
        let mut found = FILES_FOUND.stream();
        while let Some(files) = found.next().await {
            waiting.borrow_mut().extend(files);
            if window.update(cx, |_, window, cx| offer(&waiting, window, cx)).is_err() {
                break;
            }
        }
    })
    .detach();
}

fn offer(waiting: &Rc<RefCell<Vec<PathBuf>>>, window: &mut Window, cx: &mut App) {
    let (taken, dismissed) = (waiting.clone(), waiting.clone());
    let files = waiting.borrow();
    let names = files.iter().take(3).filter_map(|file| file.file_name()).map(|name| name.to_string_lossy().into_owned());
    let mut names = names.collect::<Vec<_>>().join(&t!("common.listSeparator"));
    if files.len() > 3 {
        names = t!("desktop.import.andMore", names = names, count = files.len());
    }
    Toast::new(t!("desktop.ark.watch.found", count = files.len()))
        .detail(names)
        .info()
        .key(KEY)
        .sticky()
        .action(t!("desktop.ark.watch.import"), move |window, cx| {
            let files = std::mem::take(&mut *taken.borrow_mut());
            if cx.session().read(cx).is_game(GAME) {
                start(files, ImportTarget::default(), window, cx);
            } else {
                Toast::new(t!("characters.import.gameChanged")).warning().show_in(window, cx);
            }
        })
        .on_dismiss(move |_, _| dismissed.borrow_mut().clear())
        .show_in(window, cx);
}

impl ImportSheet {
    /// Other ways a Mod for Arknights gets here, and what came before.
    pub(super) fn arknights_sources(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let place = |id: &'static str, symbol: Lucide, label: String| {
            Button::new(id, label).small().ghost().icon(symbol).on_click(move |_, window, cx| {
                super::close(window, cx);
                let target = LibraryTarget { resource: Some(format!("place:{id}").into()), ..Default::default() };
                session::open(Route::Library(target), cx);
            })
        };
        let watched = self.watched.as_ref().map(|folder| folder.file_name().unwrap_or(folder.as_os_str()).to_string_lossy().into_owned());
        let label = match watched {
            Some(name) => t!("desktop.ark.watch.watching", name = name),
            None => t!("desktop.ark.watch.title"),
        };
        div()
            .flex()
            .justify_center()
            .gap(px(4.))
            .child(place("transfer", Lucide::Smartphone, t!("desktop.ark.transfer.receiveFrom")))
            .child(place("imports", Lucide::PackageOpen, t!("desktop.ark.imports.title")))
            .child(Button::new("watch", label).small().ghost().icon(Lucide::FolderSearch).menu(view_menu(cx, Self::watch_menu)))
    }

    fn watch_menu(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Menu {
        let menu = Menu::new().item(
            MenuItem::new(t!("desktop.ark.watch.choose"))
                .description(t!("desktop.ark.watch.hint"))
                .icon(Lucide::Folder)
                .on_click(cx.listener(|this, _, window, cx| {
                    this.change_watched(|| Ok(transfer::arknights_choose_watch_folder()?.or_else(transfer::arknights_watch_folder)), window, cx);
                })),
        );
        let Some(folder) = self.watched.clone() else { return menu };
        menu.item(MenuItem::new(t!("common.actions.openFolder")).icon(Lucide::FolderOpen).on_click(move |_, window, cx| {
            let folder = folder.clone();
            crate::overview::perform(move || files::open_path(&folder).map(|()| String::new()), window, cx);
        }))
        .separator()
        .item(MenuItem::new(t!("desktop.ark.watch.stop")).icon(Lucide::X).on_click(cx.listener(|this, _, window, cx| {
            this.change_watched(|| transfer::arknights_clear_watch_folder().map(|()| None), window, cx);
        })))
    }

    fn change_watched(
        &mut self,
        change: impl FnOnce() -> qaqr_core::error::Result<Option<PathBuf>> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let result = task::attempt(change).await;
            let _ = this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(folder) => this.watched = folder,
                    Err(error) => Toast::error(&error).show_in(window, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
