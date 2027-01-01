//! Saves what a preview shows: a moment or an animation of a model, or a picture as it is.

use std::path::PathBuf;

use qaqr_core::{
    error::Result,
    games::arknights::view::spine::{
        Page,
        export::{Format, ModelExport, compose, export, export_picture},
    },
    support::{
        dialogs::{FileFilter, PickOptions, save_file},
        jobs::{self, JobProgress, JobSpec},
    },
    task::{self, CancelToken},
};
use qaqr_ui::prelude::*;

use super::{Previewer, load::Stage, tune::Ground};

/// The longer side of a saved picture.
const SIDES: [u32; 4] = [512, 1024, 2048, 4096];

/// What can be saved of what is on show.
enum Shown {
    /// Everything but what the form asks for.
    Model(Box<ModelExport>),
    /// An artwork, or a figure with the face over it.
    Picture(Page, Option<(Page, [f64; 4])>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    /// What the preview frames when nothing is zoomed.
    Whole,
    /// What is seen now.
    View,
}

/// The choices of the dialog for a model.
struct Form {
    own: Box<ModelExport>,
    /// The world of both parts.
    worlds: [qaqr_core::games::arknights::view::spine::Bounds; 2],
    title: SharedString,
    has_time: bool,
    format: Format,
    part: Part,
    side: u32,
    rate: u32,
    ground: Ground,
}

/// A file name of what is shown.
fn file_name(title: &str, extension: &str) -> String {
    let name: String = title.chars().map(|own| if r#"\/:*?"<>|"#.contains(own) { '_' } else { own }).collect();
    format!("{}.{extension}", name.trim())
}

fn ask(title: &str, extension: &str) -> Option<PathBuf> {
    save_file(&PickOptions {
        title: t!("desktop.arkPreview.export.title"),
        default_path: Some(PathBuf::from(file_name(title, extension))),
        filters: vec![FileFilter { name: extension.to_uppercase(), extensions: vec![extension.to_owned()] }],
    })
    .map(|path| if path.extension().is_some() { path } else { path.with_extension(extension) })
}

/// Asks for a file and writes it, as a job in the bar.
fn save(title: SharedString, extension: &'static str, write: impl FnOnce(&std::path::Path, &dyn Fn(u64, u64), &CancelToken) -> Result<()> + Send + 'static, window: &mut Window, cx: &mut App) {
    let handle = window.window_handle();
    cx.spawn(async move |cx| {
        let done = task::attempt(move || {
            let Some(target) = ask(&title, extension) else { return Ok(None) };
            let cancel = CancelToken::new();
            let name = target.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let spec = JobSpec::new("arknights-export", "desktop.arkPreview.export.job").value("name", &name).cancel(&cancel);
            jobs::track(spec, |job| {
                let progress = |done, total| job.progress(JobProgress::phase("desktop.arkPreview.export.frames").of(done, total));
                write(&target, &progress, &cancel)
            })?;
            Ok(Some(name))
        })
        .await;
        let _ = handle.update(cx, |_, window, cx| match done {
            Ok(Some(name)) => Toast::new(t!("desktop.arkPreview.export.done", name = name)).success().show_in(window, cx),
            Ok(None) => {}
            Err(error) if qaqr_core::error::is_canceled(&error) => {}
            Err(error) => Toast::error(&error).show_in(window, cx),
        });
    })
    .detach();
}

impl Previewer {
    fn exported(&self) -> Option<(Shown, [qaqr_core::games::arknights::view::spine::Bounds; 2])> {
        let qaqr_core::games::arknights::view::tree::Shown::Item(item) = self.selected else { return None };
        let kept = self.kept.iter().find(|kept| kept.item == item)?;
        let nothing = Default::default();
        Some(match &kept.stage {
            Stage::Picture(art) => (Shown::Picture(art.sheet.shown_page().clone(), None), [nothing; 2]),
            Stage::Portrait(portrait) => {
                let (figure, face) = portrait.pages();
                (Shown::Picture(figure, face), [nothing; 2])
            }
            Stage::Model(model) => {
                let player = model.player();
                let area = kept.viewer.bounds().size;
                let whole = model.seen(None, ViewTransform::default(), model.size(None));
                let view = model.seen(None, kept.viewer.transform(), area);
                let own = ModelExport {
                    files: model.files.clone(),
                    pages: Some(model.sheets.iter().map(|sheet| sheet.shown_page().clone()).collect()),
                    skin: player.model().skin().and_then(|at| model.skins.get(at)).map(ToString::to_string),
                    animation: player.animation().map(|own| own.name.clone()),
                    time: player.time(),
                    hidden: player.slots().enumerate().filter(|(_, slot)| slot.is_hidden).map(|(at, _)| at).collect(),
                    world: whole,
                    size: (1, 1),
                    rate: 30,
                    speed: self.options.clock.read().speed * player.model().settings.speed(),
                    background: None,
                    format: Format::Png,
                };
                (Shown::Model(Box::new(own)), [whole, view])
            }
            Stage::Text { .. } => return None,
        })
    }

    /// Lets the user save what is on show.
    pub(super) fn open_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((shown, worlds)) = self.exported() else { return };
        let title = if self.options.title.is_empty() { SharedString::from(t!("desktop.arkPreview.export.file")) } else { self.options.title.clone() };
        let own = match shown {
            Shown::Model(own) => own,
            Shown::Picture(figure, face) => {
                return save(title, "png", move |target, _, _| {
                    export_picture(&compose(&figure, face.as_ref().map(|(page, place)| (page, *place)))?, target)
                }, window, cx);
            }
        };
        let has_time = self.model().is_some_and(|model| model.has_time());
        let form = Form {
            own, worlds, title, has_time, format: Format::Png, part: Part::Whole, side: 1024, rate: 30, ground: self.ground,
        };
        let form = cx.new(|_| form);
        let saved = form.clone();
        window.defer(cx, move |window, cx| {
            Dialog::new(t!("desktop.arkPreview.export.title"))
                .small()
                .icon(Lucide::ImageDown, Tone::Neutral)
                .body(form)
                .buttons(move |_, _| {
                    let saved = saved.clone();
                    vec![
                        DialogButton::cancel(),
                        DialogButton::new(t!("desktop.arkPreview.export.save"))
                            .primary()
                            .on_click(move |window, cx| saved.update(cx, |form, cx| form.save(window, cx))),
                    ]
                })
                .open(window, cx);
        });
    }
}

impl Form {
    fn size(&self) -> (u32, u32) {
        let world = self.worlds[self.part as usize];
        let scale = f64::from(self.side) / world.width.max(world.height).max(0.001);
        let pixels = |length: f64| ((length * scale / 2.).round() as u32 * 2).clamp(2, 8192);
        (pixels(world.width), pixels(world.height))
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let own = ModelExport {
            world: self.worlds[self.part as usize],
            size: self.size(),
            rate: self.rate,
            background: self.ground.color(),
            format: self.format,
            ..(*self.own).clone()
        };
        let extension = if self.format == Format::Webp { "webp" } else { "png" };
        let name = own.animation.as_ref().map_or(self.title.to_string(), |animation| format!("{} · {animation}", self.title));
        save(name.into(), extension, move |target, progress, cancel| export(&own, target, progress, cancel), window, cx);
    }
}

impl Render for Form {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = cx.tokens().clone();
        let (width, height) = self.size();
        let formats = Segmented::new("format", self.format)
            .option(Format::Png, t!("desktop.arkPreview.export.moment"))
            .option(Format::Webp, t!("desktop.arkPreview.export.webp"))
            .option(Format::Apng, t!("desktop.arkPreview.export.apng"))
            .on_change(cx.listener(|this, format: &Format, _, cx| {
                this.format = *format;
                cx.notify();
            }));
        let parts = Segmented::new("part", self.part)
            .option(Part::Whole, t!("desktop.arkPreview.export.whole"))
            .option(Part::View, t!("desktop.arkPreview.export.view"))
            .on_change(cx.listener(|this, part: &Part, _, cx| {
                this.part = *part;
                cx.notify();
            }));
        let sides = SIDES.into_iter().fold(Segmented::new("side", self.side), |own, side| own.option(side, side.to_string()));
        let sides = sides.on_change(cx.listener(|this, side: &u32, _, cx| {
            this.side = *side;
            cx.notify();
        }));
        let rates = Segmented::new("rate", self.rate).option(30, "30").option(60, "60").on_change(cx.listener(
            |this, rate: &u32, _, cx| {
                this.rate = *rate;
                cx.notify();
            },
        ));
        let grounds = Ground::ALL.into_iter().fold(Segmented::new("ground", self.ground), |own, ground| {
            own.option(ground, if ground == Ground::Page { t!("desktop.arkPreview.export.transparent") } else { ground.label() })
        });
        let grounds = grounds.on_change(cx.listener(|this, ground: &Ground, _, cx| {
            this.ground = *ground;
            cx.notify();
        }));
        let moves = self.format != Format::Png;
        div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .when(self.has_time, |form| form.child(Labeled::new(t!("desktop.arkPreview.export.format"), formats)))
            .child(Labeled::new(t!("desktop.arkPreview.export.part"), parts))
            .child(Labeled::new(t!("desktop.arkPreview.export.side"), sides))
            .when(moves, |form| form.child(Labeled::new(t!("desktop.arkPreview.export.rate"), rates)))
            .child(Labeled::new(t!("desktop.arkPreview.ground.title"), grounds))
            .child(div().text_size(text::SMALL).text_color(tokens.fg3).child(format!("{width} × {height}")))
    }
}
