//! Two versions of a part over the whole window: side by side, laid over each other, divided by
//! a line that is dragged, or only where they differ. What high resolution makes of a picture is
//! compared the same way, with the plain picture and both ways of enlarging next to each other.
//! An import that resembles a version asks here whether to keep it.

mod load;
mod sounds;
mod view;

use std::{cell::RefCell, path::PathBuf, rc::Rc, sync::OnceLock};

use qaqr_core::{
    api::arknights_preview::{
        ComparedItem, ComparedVersion, Comparison, ComparisonRequest, PartDifference, ReviewHost,
        arknights_open_comparison, set_review_host,
    },
    error::{Error, Result},
    games::arknights::view::{parts::Part, spine::facts::ModelDifference},
    task,
};
use qaqr_ui::{gpu::versus::VersusMode, prelude::*, viewer::FullWindow};

use crate::{
    part::PartScope,
    preview::{Order, Phase, Playing, Sharpener},
};
use load::{Loaded, Numbers, Side};

const ZOOM: (f32, f32) = (0.25, 32.);

/// What the files of both versions say.
enum Details {
    /// The files of the game itself are not compared, only what the models hold.
    Models,
    Reading,
    Ready(PartDifference),
    Failed(SharedString),
}

pub(crate) struct Compare {
    comparison: Option<Comparison>,
    title: SharedString,
    /// The versions on the two sides.
    versions: [usize; 2],
    lists: Option<[Vec<ComparedItem>; 2]>,
    items: [usize; 2],
    /// The clips of both versions, when the part is heard and not seen.
    sounds: Option<sounds::Sounds>,
    /// What is loaded: both versions, or the plain picture and every way of enlarging it.
    sides: Option<Vec<Side>>,
    error: Option<SharedString>,
    mode: VersusMode,
    amount: f32,
    gain: f32,
    other_paper: bool,
    zoom: f32,
    /// How far the pictures are moved, in pixels of the window.
    offset: Point<Pixels>,
    /// Where the pointer was, and whether it holds the dividing line.
    drag: Option<(Point<Pixels>, bool)>,
    /// The animation all sides play, and where it is.
    animation: SharedString,
    phase: Rc<RefCell<Phase>>,
    /// Draws the time while the models move.
    ticking: Option<Task<()>>,
    /// The figure of a portrait and its face.
    variant: usize,
    face: Option<u32>,
    numbers: Option<Numbers>,
    measuring: Option<Task<()>>,
    models: Option<ModelDifference>,
    details: Option<Details>,
    reading: Option<Task<()>>,
    asking: Option<Task<()>>,
    /// Waits for the answer of an import.
    answer: Option<async_channel::Sender<bool>>,
    area: Bounds<Pixels>,
}

/// Compares two versions of a part, given by their places behind each other with the game's own
/// after them. With `quality` the second one is compared with itself in both resolutions.
pub(crate) fn open(
    part: &Part,
    scope: &PartScope,
    sides: [usize; 2],
    quality: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let versions = part.versions.iter().map(|version| ComparedVersion {
        character_name: version.owner().character_name.clone(),
        mod_name: version.owner().mod_name.clone(),
        title: version.title().to_owned(),
    });
    let request = ComparisonRequest {
        key: part.key.clone(),
        character_name: scope.character.as_ref().filter(|_| scope.story.is_none()).map(ToString::to_string),
        versions: versions.collect(),
        initial: Some(sides),
        quality,
        title: part.full_title(),
    };
    let title = SharedString::from(part.full_title());
    let view = cx.new(|cx| {
        let mut compare = Compare::empty(title, quality, None);
        compare.opening(request, cx);
        compare
    });
    show(view, window, cx);
}

fn show(view: Entity<Compare>, window: &mut Window, cx: &mut App) {
    let closed = view.clone();
    let on_close = move |_: &mut Window, cx: &mut App| {
        closed.update(cx, |compare, cx| {
            Sharpener::forget(cx.entity_id(), cx);
            // Closing an import's comparison leaves the version out.
            if let Some(answer) = compare.answer.take() {
                let _ = answer.try_send(false);
            }
        })
    };
    FullWindow::open(view, None, on_close, window, cx);
}

impl Compare {
    fn empty(title: SharedString, quality: bool, answer: Option<async_channel::Sender<bool>>) -> Self {
        Self {
            comparison: None,
            title,
            versions: [0, 1],
            lists: None,
            items: [0, 0],
            sounds: None,
            sides: None,
            error: None,
            mode: if quality { VersusMode::SideBySide } else { VersusMode::Divided },
            amount: 0.5,
            gain: if quality { 4. } else { 1. },
            other_paper: false,
            zoom: 1.,
            offset: Point::default(),
            drag: None,
            animation: SharedString::default(),
            phase: Rc::default(),
            ticking: None,
            variant: 0,
            face: None,
            numbers: None,
            measuring: None,
            models: None,
            details: None,
            reading: None,
            asking: None,
            answer,
            area: Bounds::default(),
        }
    }

    fn opening(&mut self, request: ComparisonRequest, cx: &mut Context<Self>) {
        self.reading = Some(cx.spawn(async move |this, cx| {
            let opened = task::attempt(move || arknights_open_comparison(request)).await;
            let _ = this.update(cx, |this, cx| match opened {
                Ok(comparison) => this.start(comparison, cx),
                Err(error) => this.fail(&error, cx),
            });
        }));
    }

    fn start(&mut self, comparison: Comparison, cx: &mut Context<Self>) {
        self.versions = comparison.info().initial;
        if !comparison.info().title.is_empty() {
            self.title = comparison.info().title.clone().into();
        }
        self.comparison = Some(comparison);
        self.list(cx);
    }

    fn fail(&mut self, error: &Error, cx: &mut Context<Self>) {
        self.reading = None;
        self.error = Some(error.to_string().into());
        cx.notify();
    }

    fn is_quality(&self) -> bool {
        self.comparison.as_ref().is_some_and(|comparison| comparison.info().quality)
    }

    /// Whether both sides are versions of the library, whose files can be compared.
    fn has_files(&self) -> bool {
        let Some(comparison) = &self.comparison else { return false };
        let original = comparison.info().titles.len() - 1;
        !comparison.info().quality && self.versions[0] != self.versions[1] && !self.versions.contains(&original)
    }

    /// The two sides that lie over each other, by their place among what is loaded.
    fn pair(&self) -> [usize; 2] {
        if self.is_quality() { self.versions } else { [0, 1] }
    }

    /// What is next to each other, or the two that are compared.
    fn shown(&self) -> Vec<usize> {
        if self.is_quality() && self.mode == VersusMode::SideBySide { vec![0, 1, 2] } else { self.pair().to_vec() }
    }

    /// Takes what both versions have to show.
    fn list(&mut self, cx: &mut Context<Self>) {
        let Some(comparison) = self.comparison.clone() else { return };
        (self.lists, self.sides, self.error, self.details, self.asking) = (None, None, None, None, None);
        self.sounds = None;
        self.phase.borrow_mut().playing = Playing::No;
        let versions = self.versions;
        self.reading = Some(cx.spawn(async move |this, cx| {
            let quality = comparison.info().quality;
            let lists = task::attempt(move || -> Result<_> {
                if quality {
                    // All sides are the same version, and each has to know its items.
                    let lists = (0..comparison.info().titles.len()).map(|side| comparison.items(side)).collect::<Result<Vec<_>>>()?;
                    let list = lists.into_iter().next().unwrap_or_default();
                    return Ok(([list.clone(), list], None));
                }
                let lists = [comparison.items(versions[0])?, comparison.items(versions[1])?];
                let sounds = if lists.iter().all(Vec::is_empty) { sounds::read(&comparison, versions)? } else { None };
                Ok((lists, sounds))
            })
            .await;
            let _ = this.update(cx, |this, cx| match lists {
                Ok((_, Some(found))) => {
                    this.reading = None;
                    this.sounds = Some(sounds::Sounds::new(found, cx));
                    cx.notify();
                }
                Ok((lists, _)) if lists.iter().any(Vec::is_empty) => {
                    this.fail(&Error::msg(t!("arknights.visual.noImage")), cx);
                }
                Ok((lists, _)) => {
                    this.items = ComparedItem::first_pair(&lists[0], &lists[1]);
                    this.lists = Some(lists);
                    this.load(cx);
                }
                Err(error) => this.fail(&error, cx),
            });
        }));
        cx.notify();
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let Some(comparison) = self.comparison.clone() else { return };
        (self.sides, self.error, self.numbers, self.measuring, self.models) = (None, None, None, None, None);
        self.phase.borrow_mut().playing = Playing::No;
        Sharpener::forget(cx.entity_id(), cx);
        let (versions, items) = (self.versions, self.items);
        let wanted: Vec<(usize, usize)> = if comparison.info().quality {
            (0..comparison.info().titles.len()).map(|version| (version, items[0])).collect()
        } else {
            versions.into_iter().zip(items).collect()
        };
        self.reading = Some(cx.spawn(async move |this, cx| {
            let own = wanted.clone();
            let made = task::attempt(move || {
                let read = |(version, item): (usize, usize)| {
                    load::read(comparison.load(version, item)?, &comparison.bundle(version, item), comparison.mode(version))
                };
                own.into_iter().map(read).collect::<Result<Vec<Loaded>>>()
            })
            .await;
            let _ = this.update(cx, |this, cx| match made {
                Ok(loaded) => {
                    let versions = wanted.into_iter().map(|(version, _)| version);
                    this.receive(loaded.into_iter().zip(versions).collect(), cx);
                }
                Err(error) => this.fail(&error, cx),
            });
        }));
        cx.notify();
    }

    fn receive(&mut self, mut loaded: Vec<(Loaded, usize)>, cx: &mut Context<Self>) {
        let missing: Vec<_> = loaded.iter_mut().map(|(own, _)| std::mem::take(&mut own.missing)).collect();
        let waiting: Vec<usize> = missing.iter().map(Vec::len).collect();
        let mut sides: Vec<Side> = loaded.into_iter().map(|(own, version)| Side::new(own, version, &self.phase)).collect();
        if sides.iter().any(|side| !side.is_like(&sides[0])) {
            return self.fail(&Error::msg(t!("arknights.visual.mismatch")), cx);
        }
        self.reading = None;
        for (side, waiting) in sides.iter_mut().zip(waiting) {
            side.waiting = waiting;
        }
        let common = load::common_animations(&sides);
        let initial = sides[0].model().and_then(|model| model.player().animation().map(|own| SharedString::from(own.name.clone())));
        let initial = initial.filter(|initial| common.contains(initial));
        self.animation = initial.or(common.into_iter().next()).unwrap_or_default();
        self.models = if self.is_quality() { None } else { load::compare_models(&sides) };
        self.sides = Some(sides);
        (self.variant, self.face) = (0, None);
        self.reset(cx);
        self.animate(cx);
        self.measure(cx);
        self.order(missing, cx);
    }

    /// Has enlarged pictures made that are not there yet.
    fn order(&mut self, missing: Vec<Vec<(usize, qaqr_core::api::arknights::EnhancePage)>>, cx: &mut Context<Self>) {
        let (Some(comparison), Some(sides)) = (self.comparison.clone(), &self.sides) else { return };
        let versions: Vec<usize> = sides.iter().map(|side| side.version).collect();
        let view = cx.entity_id();
        for (place, rows) in missing.into_iter().enumerate().filter(|(_, rows)| !rows.is_empty()) {
            let pages: Vec<(String, usize)> = rows.iter().map(|(at, row)| (row.key.clone(), *at)).collect();
            let this = cx.weak_entity();
            let ready = Box::new(move |key: &str, file: Option<PathBuf>, cx: &mut App| {
                let Some((_, at)) = pages.iter().find(|(own, _)| own == key) else { return };
                let _ = this.update(cx, |this, cx| this.take(place, *at, file, cx));
            });
            let rows = rows.into_iter().map(|(_, row)| row).collect();
            Sharpener::order(Order { view, part: place, mode: comparison.mode(versions[place]), rows, ready }, cx);
        }
    }

    /// A page of a side is finished, or could not be made.
    fn take(&mut self, place: usize, at: usize, file: Option<PathBuf>, cx: &mut Context<Self>) {
        let Some(side) = self.sides.as_mut().and_then(|sides| sides.get_mut(place)) else { return };
        side.waiting = side.waiting.saturating_sub(1);
        cx.notify();
        let (Some(sheet), Some(file)) = (side.sheet(at), file) else { return };
        let page = sheet.page.clone();
        cx.spawn(async move |this, cx| {
            let Ok(sheet) = task::attempt(move || load::enlarged(sheet, file)).await else { return };
            let _ = this.update(cx, |this, cx| {
                let side = this.sides.as_mut().and_then(|sides| sides.get_mut(place));
                let Some(side) = side.filter(|side| side.sheet(at).is_some_and(|own| own.page == page)) else { return };
                side.take(at, sheet);
                this.measure(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Works out the numbers below the pictures.
    fn measure(&mut self, cx: &mut Context<Self>) {
        let Some(sides) = &self.sides else { return };
        let (pages, quality) = (sides.iter().map(Side::pages).collect::<Vec<_>>(), self.is_quality());
        self.measuring = Some(cx.spawn(async move |this, cx| {
            let found = task::attempt(move || load::measure(pages, quality)).await;
            let _ = this.update(cx, |this, cx| {
                this.numbers = found.inspect_err(|error| log::info!("numbers of a comparison: {error:#}")).ok();
                cx.notify();
            });
        }));
    }

    /// Shows the chosen animation on all sides, framed alike.
    fn animate(&mut self, cx: &mut Context<Self>) {
        if let Some(sides) = &mut self.sides {
            for side in sides.iter_mut() {
                side.play(&self.animation);
            }
            load::frame_alike(sides);
            let length = sides.iter().map(Side::duration).fold(0., f64::max);
            let mut phase = self.phase.borrow_mut();
            (phase.at, phase.length) = (0., length);
        }
        cx.notify();
    }

    fn is_playing(&self) -> bool {
        let phase = self.phase.borrow();
        phase.playing == Playing::Yes && phase.length > 0.
    }

    /// Draws the time again in a moment. The models move without this.
    fn tick(&mut self, cx: &mut Context<Self>) {
        const PACE: std::time::Duration = std::time::Duration::from_millis(40);
        self.ticking = self.is_playing().then(|| {
            cx.spawn(async |this, cx| {
                cx.background_executor().timer(PACE).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
        });
    }

    fn show_face(&mut self, variant: usize, face: Option<u32>, cx: &mut Context<Self>) {
        (self.variant, self.face) = (variant, face);
        for side in self.sides.iter_mut().flatten() {
            side.show_face(variant, face);
        }
        self.measure(cx);
        cx.notify();
    }

    /// The place that differs most, large and in the middle.
    fn go_to_difference(&mut self, cx: &mut Context<Self>) {
        let (Some(numbers), Some(sides)) = (&self.numbers, &self.sides) else { return };
        let Some([x, y]) = numbers.differences.first().copied().flatten().and_then(|found| found.place) else { return };
        let Some((_, page)) = sides.first().and_then(|side| side.pages().into_iter().next()) else { return };
        let Ok((width, height)) = page.size() else { return };
        const CLOSE: f32 = 4.;
        let columns = if self.mode == VersusMode::SideBySide { 2. } else { 1. };
        let (wide, high) = (f32::from(self.area.size.width) / columns, f32::from(self.area.size.height));
        let fit = (wide / width as f32).min(high / height as f32) * CLOSE;
        self.zoom = CLOSE;
        self.offset = point(px((0.5 - x) * width as f32 * fit), px((0.5 - y) * height as f32 * fit));
        cx.notify();
    }

    fn reset(&mut self, cx: &mut Context<Self>) {
        (self.zoom, self.offset) = (1., Point::default());
        cx.notify();
    }

    /// The middle of the area that the side under the pointer has.
    fn center(&self, pointer: Point<Pixels>) -> Point<Pixels> {
        let mut center = self.area.center();
        let columns = self.shown().len() as f32;
        if self.mode == VersusMode::SideBySide {
            let wide = self.area.size.width / columns;
            let column = ((pointer.x - self.area.left()) / wide).floor().clamp(0., columns - 1.);
            center.x = self.area.left() + wide * (column + 0.5);
        }
        center
    }

    fn zoom_at(&mut self, factor: f32, pointer: Point<Pixels>, cx: &mut Context<Self>) {
        let zoom = (self.zoom * factor).clamp(ZOOM.0, ZOOM.1);
        let from = pointer - self.center(pointer);
        self.offset = from - (from - self.offset) * (zoom / self.zoom);
        self.zoom = zoom;
        cx.notify();
    }

    /// Chooses what a side shows. The other side follows when it has the same.
    fn pick(&mut self, side: usize, item: usize, cx: &mut Context<Self>) {
        let Some(lists) = &self.lists else { return };
        self.items[side] = item;
        if let Some(same) = lists[side].get(item).and_then(|chosen| chosen.counterpart(&lists[1 - side])) {
            self.items[1 - side] = same;
        }
        self.load(cx);
    }

    fn set_version(&mut self, side: usize, version: usize, cx: &mut Context<Self>) {
        self.versions[side] = version;
        if self.is_quality() {
            // Every side is there already.
            return cx.notify();
        }
        self.list(cx);
    }

    fn swap(&mut self, cx: &mut Context<Self>) {
        self.versions.reverse();
        if self.is_quality() {
            return cx.notify();
        }
        self.list(cx);
    }

    /// Reads how the files of both versions differ, or puts that away.
    fn inspect(&mut self, cx: &mut Context<Self>) {
        if self.details.take().is_some() {
            self.asking = None;
            return cx.notify();
        }
        let Some(comparison) = self.comparison.clone() else { return };
        let [left, right] = self.versions;
        if !self.has_files() {
            self.details = Some(Details::Models);
            return cx.notify();
        }
        self.details = Some(Details::Reading);
        self.asking = Some(cx.spawn(async move |this, cx| {
            let found = task::attempt(move || comparison.details(left, right)).await;
            let _ = this.update(cx, |this, cx| {
                this.details = Some(match found {
                    Ok(found) => Details::Ready(found),
                    Err(error) => Details::Failed(error.to_string().into()),
                });
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn decide(&mut self, keep: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(answer) = self.answer.take() {
            let _ = answer.try_send(keep);
        }
        window.defer(cx, |window, cx| FullWindow::close(window, cx));
    }
}

type Asked = (Comparison, async_channel::Sender<bool>);

struct Host(async_channel::Sender<Asked>);

impl ReviewHost for Host {
    fn review(&self, comparison: Comparison) -> bool {
        let (reply, answer) = async_channel::bounded(1);
        self.0.send_blocking((comparison, reply)).is_ok() && answer.recv_blocking().unwrap_or(false)
    }
}

/// Lets imports ask in this window whether to keep a version that resembles another one.
/// Questions come one after the other. Call it once, for the main window.
pub fn host_reviews(window: &mut Window, cx: &mut App) {
    static HOSTED: OnceLock<()> = OnceLock::new();
    if HOSTED.set(()).is_err() {
        return;
    }
    let (send, questions) = async_channel::unbounded::<Asked>();
    set_review_host(Host(send));
    window
        .spawn(cx, async move |cx| {
            while let Ok((comparison, reply)) = questions.recv().await {
                let (done, closed) = async_channel::bounded::<bool>(1);
                let opened = cx.update(|window, cx| {
                    window.activate_window();
                    let view = cx.new(|cx| {
                        let mut compare = Compare::empty(SharedString::default(), false, Some(done));
                        compare.start(comparison, cx);
                        compare
                    });
                    show(view, window, cx);
                });
                let keep = opened.is_ok() && closed.recv().await.unwrap_or(false);
                let _ = reply.try_send(keep);
            }
        })
        .detach();
}
