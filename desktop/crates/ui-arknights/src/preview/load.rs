//! Reading a source and unpacking what the user looks at. What is on the screen goes first; a few
//! things beside it are made ready afterwards.

use std::{io::Read as _, sync::Arc};

use qaqr_core::{
    api::{
        arknights::HdMode,
        arknights_preview::{
            Enlarged, ExtractRequest, ItemFiles, ItemKind, PreviewItem, PreviewListing, PreviewSource, Priority,
            arknights_preview_extract, arknights_preview_open,
        },
    },
    error::{Error, Result},
    games::arknights::{
        preview::{bundle_of_item, enlarged::mode_of},
        view::tree::{self, Shown},
    },
    task,
};
use qaqr_ui::{
    prelude::*,
    viewer::ViewerState,
};

use super::{
    Art, Figure, KEPT, Kept, Model, Order, Place, Portrait, Prepared, Previewer, Sharpener, Sheet, Timing, find_enlarged,
};
use crate::library::ArknightsLibrary;

/// As much of a text file as is shown.
const TEXT: u64 = 2 << 20;

/// What one item is shown with.
pub(super) enum Stage {
    Picture(Art),
    Portrait(Portrait),
    Model(Box<Model>),
    Text { text: SharedString, note: Option<SharedString> },
}

/// What a worker makes ready of an item.
enum Made {
    Picture(Sheet),
    Portrait(Vec<Figure>),
    Model { prepared: Box<Prepared>, borrowed: bool },
    Text { text: String, note: Option<String> },
}

fn size_text(bytes: u64) -> String {
    let bytes = bytes as f64;
    if bytes >= 1048576. {
        format!("{:.1} MB", bytes / 1048576.)
    } else {
        format!("{:.0} KB", (bytes / 1024.).round().max(1.))
    }
}

/// Unpacks items. A file that disappeared since is unpacked once more.
pub(super) fn extract(
    source: &PreviewSource,
    key: &str,
    ids: Vec<String>,
    priority: Priority,
) -> Result<Vec<Arc<ItemFiles>>> {
    let ask = |repair: bool| -> Result<Vec<ItemFiles>> {
        let request = ExtractRequest { priority, repair, ..ExtractRequest::new(source.clone(), key, ids.clone()) };
        let mut found = arknights_preview_extract(&request)?;
        Ok(ids.iter().map(|id| found.remove(id).unwrap_or_default()).collect())
    };
    let is_there = |files: &ItemFiles| {
        let names = [&files.image, &files.model, &files.audio, &files.text];
        let own = names.into_iter().flatten().chain(files.variants.iter().map(|variant| &variant.image));
        let loose = files.page.iter().map(|page| page.path.clone()).chain(files.parts.iter().map(|parts| parts.skeleton.clone()));
        own.map(|name| files.path(name)).chain(loose).all(|path| path.exists())
    };
    let mut found = ask(false)?;
    if !found.iter().all(is_there) {
        found = ask(true)?;
        if !found.iter().all(is_there) {
            return Err(Error::msg(t!("arknights.preview.errors.unreadable")));
        }
    }
    Ok(found.into_iter().map(Arc::new).collect())
}

fn make(item: &PreviewItem, files: Arc<ItemFiles>) -> Result<Made> {
    if let Some(error) = &files.error {
        return Err(Error::msg(error.clone()));
    }
    let unreadable = || Error::msg(t!("arknights.preview.errors.unreadable"));
    let bundle = bundle_of_item(item);
    Ok(match item.kind {
        ItemKind::Spine => {
            let prepared = files.model_files().and_then(|parts| Prepared::read(parts, bundle));
            let prepared = prepared.map_err(|error| {
                // What is wrong with the file says nothing to a player.
                log::warn!("model {}: {error:#}", item.name);
                Error::msg(t!("arknights.preview.errors.damagedModel"))
            })?;
            Made::Model { prepared, borrowed: files.origins.borrowed() }
        }
        ItemKind::Portrait if files.variants.is_empty() => return Err(unreadable()),
        ItemKind::Portrait => Made::Portrait(Portrait::read(&files, bundle)?),
        ItemKind::Text if files.binary => {
            let size = size_text(files.size);
            let text = if files.spine {
                t!("arknights.preview.spineData", size = size)
            } else {
                t!("arknights.preview.binary", size = size)
            };
            Made::Text { text: String::new(), note: Some(text) }
        }
        ItemKind::Text => {
            let file = files.text.as_ref().map(|name| files.path(name)).ok_or_else(unreadable)?;
            let (mut text, mut is_cut) = (Vec::new(), files.truncated);
            std::fs::File::open(file)?.take(TEXT + 1).read_to_end(&mut text)?;
            is_cut |= text.len() as u64 > TEXT;
            text.truncate(TEXT as usize);
            let text = String::from_utf8_lossy(&text).into_owned();
            Made::Text { text, note: is_cut.then(|| t!("arknights.preview.truncated")) }
        }
        ItemKind::Image | ItemKind::Audio => {
            let page = files.picture().ok_or_else(unreadable)?;
            Made::Picture(Art::read(page, bundle)?)
        }
    })
}

impl Stage {
    pub fn size(&self) -> Option<Size<Pixels>> {
        match self {
            Self::Picture(art) => Some(art.size()),
            Self::Portrait(portrait) => Some(portrait.size()),
            Self::Model(model) => Some(model.shape),
            Self::Text { .. } => None,
        }
    }

    fn new(made: Made, timing: Timing) -> Self {
        match made {
            Made::Picture(sheet) => Self::Picture(Art::new(sheet)),
            Made::Portrait(figures) => Self::Portrait(Portrait::new(figures)),
            Made::Model { prepared, borrowed } => Self::Model(Box::new(Model::new(prepared, borrowed, timing))),
            Made::Text { text, note } => Self::Text { text: text.into(), note: note.map(Into::into) },
        }
    }

    /// The pictures on show, each with its place among all of the stage.
    fn shown_sheets(&self) -> Vec<(usize, Sheet)> {
        match self {
            Self::Picture(art) => vec![(0, art.sheet.clone())],
            Self::Portrait(portrait) => {
                portrait.shown_sheets().into_iter().filter_map(|at| Some((at, portrait.sheet(at)?.clone()))).collect()
            }
            Self::Model(model) => model.sheets.iter().cloned().enumerate().collect(),
            Self::Text { .. } => Vec::new(),
        }
    }

    fn sheet_mut(&mut self, at: usize) -> Option<&mut Sheet> {
        match self {
            Self::Picture(art) => (at == 0).then_some(&mut art.sheet),
            Self::Portrait(portrait) => portrait.sheet_mut(at),
            Self::Model(model) => model.sheets.get_mut(at),
            Self::Text { .. } => None,
        }
    }

    /// Draws with the pictures the sheets have now.
    fn show_sheets(&mut self) {
        match self {
            Self::Picture(art) => art.show_sheet(),
            Self::Portrait(portrait) => portrait.show_sheets(),
            Self::Model(model) => model.show_sheets(),
            Self::Text { .. } => {}
        }
    }
}

impl Previewer {
    /// Reads the source again and keeps the tab that is open.
    pub fn open(&mut self, cx: &mut Context<Self>) {
        let source = self.source.clone();
        self.opening = Some(cx.spawn(async move |this, cx| {
            let listing = task::attempt(move || arknights_preview_open(&source)).await;
            let _ = this.update(cx, |this, cx| this.receive(listing.map(Arc::new), cx));
        }));
    }

    pub(super) fn receive(&mut self, listing: Result<Arc<PreviewListing>>, cx: &mut Context<Self>) {
        self.opening = None;
        match listing {
            Ok(listing) => {
                let is_same = self.listing.as_ref().is_some_and(|known| known.key == listing.key);
                if is_same {
                    self.find_again(cx);
                }
                self.error = None;
                self.set_listing(listing);
                if !is_same {
                    self.kept.clear();
                    self.loading.clear();
                    self.failed.clear();
                    self.ahead = None;
                    self.sharpening = None;
                    self.sounds.stop();
                }
                self.show(cx);
            }
            Err(error) => {
                self.listing = None;
                self.selected = Shown::Nothing;
                self.error = Some(error.to_string().into());
            }
        }
        cx.notify();
    }

    /// Gets what the open tab shows.
    pub(super) fn show(&mut self, cx: &mut Context<Self>) {
        match self.shown() {
            Shown::Item(item) => self.load(item, None, cx),
            Shown::Sounds(sounds) => {
                let mut lines = tree::sound_lines(self.items(), &sounds);
                if let ([line], Some(name)) = (&mut lines[..], &self.options.sound) {
                    line.title = name.to_string();
                }
                self.sounds.set_lines(lines);
            }
            Shown::Nothing => {}
        }
    }

    pub(super) fn retry(&mut self, cx: &mut Context<Self>) {
        self.failed.clear();
        if self.listing.is_none() {
            self.open(cx)
        } else {
            self.show(cx)
        }
        cx.notify();
    }

    fn load(&mut self, item: usize, ready_files: Option<Arc<ItemFiles>>, cx: &mut Context<Self>) {
        let Some(listing) = self.listing.clone() else { return };
        if self.loading.contains_key(&item) || self.failed.contains_key(&item) || self.kept(item).is_some() {
            return;
        }
        let source = self.source.clone();
        let ready = cx.spawn(async move |this, cx| {
            let made = task::attempt(move || {
                let item = &listing.items[item];
                let files = match ready_files {
                    Some(files) => files,
                    None => extract(&source, &listing.key, vec![item.id.clone()], Priority::User)?.remove(0),
                };
                make(item, files)
            }).await;
            let _ = this.update(cx, |this, cx| {
                this.loading.remove(&item);
                let timing = Timing::Shared(this.options.clock.clone(), cx.entity_id());
                match made {
                    Ok(made) => this.keep(item, Stage::new(made, timing), cx),
                    Err(error) => {
                        log::debug!("preview: {error:#}");
                        this.failed.insert(item, error.to_string().into());
                    }
                }
                cx.notify();
            });
        });
        self.loading.insert(item, ready);
    }

    fn keep(&mut self, item: usize, stage: Stage, cx: &mut Context<Self>) {
        if self.kept.len() >= KEPT {
            let shown = self.shown();
            if let Some(old) = self.kept.iter().position(|kept| shown != Shown::Item(kept.item)) {
                self.kept.remove(old);
            }
        }
        self.measured = stage.size().or(self.measured);
        self.kept.push(Kept { item, stage, viewer: ViewerState::new(cx) });
        if self.shown() == Shown::Item(item) {
            self.sharpen(cx);
        }
        // The other side of a figure or the other picture of an outfit is one click away. A page
        // may hold a hundred figures, so only the nearest are made ready.
        if self.options.place == Place::Card && self.shown() == Shown::Item(item) && self.ahead.is_none() {
            let mut near = Vec::with_capacity(KEPT);
            self.tree.collect_items(&mut near, KEPT);
            near.retain(|at| *at != item && matches!(self.items()[*at].kind, ItemKind::Image | ItemKind::Spine));
            near.truncate(KEPT - 1);
            if near.is_empty() {
                return;
            }
            self.ahead = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_millis(400)).await;
                // The tools process one request at a time. Unpack the adjacent items together,
                // leaving anything the user has since picked to its higher-priority request.
                let Ok(Some((source, key, ids))) = this.update(cx, |this, _| {
                    let listing = this.listing.as_ref()?;
                    near.retain(|at| !this.loading.contains_key(at)
                        && !this.kept.iter().any(|kept| kept.item == *at)
                        && !this.failed.contains_key(at));
                    if near.is_empty() {
                        return None;
                    }
                    let ids = near.iter().map(|at| listing.items[*at].id.clone()).collect();
                    Some((this.source.clone(), listing.key.clone(), ids))
                }) else { return };
                let Ok(files) = task::attempt(move || extract(&source, &key, ids, Priority::Prefetch)).await else { return };
                let _ = this.update(cx, |this, cx| {
                    for (other, files) in near.into_iter().zip(files) {
                        this.load(other, Some(files), cx);
                    }
                });
            }));
        }
    }

    /// A Mod that was switched on or off has other paths and the same contents. What was read stays,
    /// and is read from the new place when it is needed again.
    fn find_again(&mut self, cx: &mut Context<Self>) {
        let Some(listing) = self.listing.clone() else { return };
        let ids: Vec<_> = self.kept.iter().map(|kept| listing.items[kept.item].clone()).collect();
        if !matches!(self.source, PreviewSource::Mod { .. }) || ids.is_empty() {
            return;
        }
        let source = self.source.clone();
        cx.spawn(async move |this, cx| {
            let found = task::attempt(move || {
                let own: Vec<String> = ids.iter().map(|item| item.id.clone()).collect();
                let files = extract(&source, &listing.key, own, Priority::Prefetch)?;
                let pages = ids.iter().zip(&files).flat_map(|(item, files)| {
                    let parts = files.parts.iter().flat_map(|parts| parts.atlases.iter().flat_map(|atlas| atlas.pages.clone()));
                    files.page.clone().into_iter().chain(parts).map(|page| (bundle_of_item(item).to_owned(), page)).collect::<Vec<_>>()
                });
                // Textures are known by their files, wherever those are.
                for (bundle, page) in pages {
                    Sheet::new(page, &bundle, None)?;
                }
                Ok(ids.into_iter().map(|item| item.id).zip(files).collect::<Vec<_>>())
            })
            .await;
            let Ok(found) = found else { return };
            let _ = this.update(cx, |this, _| {
                for (id, files) in found {
                    let item = this.items().iter().position(|item| item.id == id);
                    let Some(kept) = item.and_then(|item| this.kept(item)) else { continue };
                    if let (Stage::Model(model), Some(parts)) = (&mut kept.stage, &files.parts) {
                        model.files = parts.clone();
                        let pages = parts.atlases.iter().flat_map(|atlas| &atlas.pages);
                        model.sheets.iter_mut().zip(pages).for_each(|(sheet, page)| sheet.page = page.clone());
                    }
                    if let (Stage::Picture(art), Some(page)) = (&mut kept.stage, files.page.clone()) {
                        art.sheet.page = page;
                    }
                }
            });
        })
        .detach();
    }

    /// Shows the pictures the way the game will: enlarged, when the user wants that for this part.
    /// What is not made yet is ordered.
    pub(super) fn sharpen(&mut self, cx: &mut Context<Self>) {
        let view = cx.entity_id();
        self.sharpening = None;
        let (Shown::Item(item), Some(listing)) = (self.shown(), self.listing.clone()) else {
            return Sharpener::forget(view, cx);
        };
        let quality = ArknightsLibrary::global(cx).read(cx).quality().cloned().unwrap_or_default();
        let part = listing.part_keys.get(&listing.items[item].id).cloned().unwrap_or_default();
        let mode = mode_of(&quality, &self.source, &part);
        let Some(kept) = self.kept(item) else { return };
        let sheets = kept.stage.shown_sheets();
        if mode == HdMode::Off {
            for (at, _) in sheets {
                if let Some(sheet) = kept.stage.sheet_mut(at) {
                    sheet.enlarged = None;
                }
            }
            kept.stage.show_sheets();
            return Sharpener::forget(view, cx);
        }
        let (places, sheets): (Vec<_>, Vec<_>) = sheets.into_iter().filter(|(_, sheet)| sheet.enlarged.is_none()).unzip();
        if sheets.is_empty() {
            return Sharpener::forget(view, cx);
        }
        self.sharpening = Some(cx.spawn(async move |this, cx| {
            let own = sheets.clone();
            let found = match task::attempt(move || find_enlarged(&own, mode)).await {
                Ok(found) => found,
                Err(error) => return log::info!("enlarged pictures of a preview: {error:#}"),
            };
            let (mut rows, mut pages) = (Vec::new(), Vec::new());
            let mut ready = Vec::new();
            for (at, enlarged) in places.into_iter().zip(found) {
                match enlarged {
                    Enlarged::Never => {}
                    Enlarged::Ready { file, .. } => ready.push((at, file)),
                    Enlarged::Missing(row) => {
                        pages.push((row.key.clone(), at));
                        rows.push(*row);
                    }
                }
            }
            let _ = this.update(cx, |this, cx| {
                for (at, file) in ready {
                    this.take_enlarged(item, at, file, cx);
                }
                let this = cx.weak_entity();
                let ready = Box::new(move |key: &str, file: Option<std::path::PathBuf>, cx: &mut App| {
                    let (Some(file), Some((_, at))) = (file, pages.iter().find(|(own, _)| own == key)) else { return };
                    let _ = this.update(cx, |this, cx| this.take_enlarged(item, *at, file, cx));
                });
                Sharpener::order(Order { view, part: 0, mode, rows, ready }, cx);
            });
        }));
    }

    /// Reads a finished texture and draws with it from then on.
    fn take_enlarged(&mut self, item: usize, at: usize, file: std::path::PathBuf, cx: &mut Context<Self>) {
        let Some(mut sheet) = self.kept(item).and_then(|kept| kept.stage.sheet_mut(at).cloned()) else { return };
        let page = sheet.page.clone();
        cx.spawn(async move |this, cx| {
            let read = task::attempt(move || sheet.enlarge(file).map(|()| sheet)).await;
            let Ok(sheet) = read.inspect_err(|error| log::warn!("an enlarged picture: {error:#}")) else { return };
            let _ = this.update(cx, |this, cx| {
                let Some(kept) = this.kept(item) else { return };
                if let Some(own) = kept.stage.sheet_mut(at).filter(|own| own.page == page) {
                    own.enlarged = sheet.enlarged;
                    kept.stage.show_sheets();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Follows changes of the library: high resolution was switched, or files changed.
    pub fn follow_library(&mut self, cx: &mut Context<Self>) {
        let library = ArknightsLibrary::global(cx);
        cx.subscribe(&library, |this, _, event: &crate::library::ArknightsEvent, cx| {
            use crate::library::ArknightsEvent as Event;
            if *event == Event::Quality {
                for kept in &mut this.kept {
                    for (at, _) in kept.stage.shown_sheets() {
                        kept.stage.sheet_mut(at).into_iter().for_each(|sheet| sheet.enlarged = None);
                    }
                    kept.stage.show_sheets();
                }
                this.sharpen(cx);
                cx.notify();
            }
            let changed = match (event, &this.source) {
                (Event::Mods(None), _) => true,
                (Event::Mods(Some(name)), PreviewSource::Mod { character_name, .. }) => {
                    *character_name == name.as_ref()
                }
                (Event::Mods(Some(_)), source) => source.is_effective(),
                _ => false,
            };
            if changed {
                this.open(cx);
            }
        })
        .detach();
    }
}
