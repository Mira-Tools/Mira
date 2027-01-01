//! How pictures of Arknights and of its Mods are enlarged, how far that is, and what it takes.

use qaqr_core::{
    api::arknights::{
        ENHANCE_CHANGED, EnhanceStatus, EnhanceWaiting, HdMode, LaunchOption, QualityChange, QualityRequest,
        QualityState, arknights_clear_enhance_cache, arknights_enhance_apply, arknights_enhance_cache,
        arknights_enhance_in_game, arknights_enhance_pause, arknights_enhance_status, arknights_quality,
        arknights_rebuild_estimate, arknights_set_enhance_cache, enhance_time_left,
    },
    error::Result,
    task,
};
use qaqr_ui::prelude::*;

use super::OptionRow;
use crate::{
    registry::{Head, SettingsPart, groups},
    status::{Acting, Acts, Status, act, say},
};

/// GB for finished pictures.
const LIMITS: [u64; 6] = [4, 8, 16, 32, 64, 128];

pub struct QualityPage {
    status: Entity<Status<QualityState>>,
    original: Entity<OptionRow>,
    /// The limit and what is used of it.
    cache: Entity<Status<(u64, u64)>>,
    work: EnhanceStatus,
    acting: Acting,
}

impl Acts for QualityPage {
    fn acting(&mut self) -> &mut Acting {
        &mut self.acting
    }
}

fn gigabytes(bytes: u64) -> String {
    let size = bytes as f64 / (1u64 << 30) as f64;
    if size < 0.1 { format!("{:.0} MB", bytes as f64 / (1u64 << 20) as f64) } else { format!("{size:.1} GB") }
}

impl QualityPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.spawn(async |this, cx| {
            let mut changes = ENHANCE_CHANGED.stream();
            while let Some(status) = changes.latest().await {
                let update = this.update(cx, |page: &mut Self, cx| {
                    page.work = status;
                    cx.notify();
                });
                if update.is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            status: Status::new(&[], || arknights_quality(&QualityRequest::default()), window, cx),
            original: cx.new(|cx| OptionRow::new(LaunchOption::OriginalHd, window, cx)),
            cache: Status::new(&[], || Ok(arknights_enhance_cache()), window, cx),
            work: EnhanceStatus::default(),
            acting: Acting::default(),
        }
    }

    /// Turning it on or off changes every bundle. What that takes is said before.
    fn choose(&mut self, mode: HdMode, window: &mut Window, cx: &mut Context<Self>) {
        let before = self.status.read(cx).value().map(|state| state.quality.mode);
        if before == Some(mode) || self.acting.is_busy() {
            return;
        }
        let change = move |page: &mut Self, cx: &mut Context<Self>| {
            let request = QualityRequest { change: Some(QualityChange::Global { mode }), ..Default::default() };
            let done = |page: &mut Self, state, cx: &mut Context<Self>| {
                page.status.update(cx, |status, cx| status.publish(state, cx));
                say(t!("desktop.arknights.hd.saved"), cx);
            };
            act(page, "mode", task::attempt(move || arknights_quality(&request)), done, cx);
        };
        let this = cx.weak_entity();
        window
            .spawn(cx, async move |cx| {
                let estimate = task::attempt(move || Ok(arknights_rebuild_estimate(mode))).await.ok().flatten();
                let Some((count, minutes)) = estimate else {
                    let _ = this.update(cx, change);
                    return;
                };
                let asked = cx.update(|window, cx| {
                    Question::new(t!("desktop.arknights.hd.rebuildTitle"))
                        .detail(t!("desktop.arknights.hd.rebuildDetail", count = count, minutes = minutes))
                        .action(t!("common.actions.confirm"))
                        .confirm(window, cx)
                });
                if let Ok(asked) = asked
                    && asked.await
                {
                    let _ = this.update(cx, change);
                }
            })
            .detach();
    }

    fn run(&mut self, id: &'static str, work: impl FnOnce() -> Result<()> + Send + 'static, cx: &mut Context<Self>) {
        let done = |page: &mut Self, (), cx: &mut Context<Self>| page.cache.update(cx, |cache, cx| cache.refresh(cx));
        act(self, id, task::attempt(work), done, cx);
    }

    fn apply(&mut self, cx: &mut Context<Self>) {
        let done = |_: &mut Self, count: usize, cx: &mut Context<Self>| {
            say(t!("desktop.arknights.reloadedBundles", count = count), cx);
        };
        act(self, "apply", task::attempt(|| Ok(arknights_enhance_apply()?.bundle_count)), done, cx);
    }

    fn mode_row(&self, mode: HdMode, known: bool, cx: &mut Context<Self>) -> SettingRow {
        let mut choice = Segmented::new("mode", mode);
        for option in HdMode::ALL {
            let name = format!("desktop.arknights.hd.modes.{}", option.as_str());
            choice = choice
                .option(option, t!(&name))
                .hint(t!(&format!("{name}Hint")))
                .disabled(!known || self.acting.is_busy() || (option != HdMode::Off && !self.work.supported));
        }
        let row = SettingRow::new("mode", t!("arknights.quality.global"))
            .description(t!("arknights.quality.description"))
            .control(choice.on_change(cx.listener(|page, mode: &HdMode, window, cx| page.choose(*mode, window, cx))));
        if self.work.supported { row } else { row.note(Tone::Warning, t!("arknights.originalHD.unsupported")) }
    }

    /// How far the pictures are, and what can be done about it.
    fn work_row(&self, cx: &mut Context<Self>) -> SettingRow {
        let work = &self.work;
        let total = work.left + work.done;
        let text = match (work.left, work.waiting) {
            (_, Some(EnhanceWaiting::NoEngine)) => t!("desktop.arknights.errors.engineUnavailable"),
            (0, Some(EnhanceWaiting::Paused)) => t!("desktop.arknights.hd.pausedBefore"),
            (0, Some(EnhanceWaiting::GameRuns)) => t!("desktop.arknights.hd.afterGame"),
            (0, _) if work.preparing => t!("desktop.arknights.hd.preparing"),
            (0, _) if work.unlisted => t!("desktop.arknights.hd.nextStart"),
            (0, _) if work.ready > 0 => t!("desktop.arknights.hd.ready", count = work.ready),
            (0, _) if work.done > 0 => t!("desktop.arknights.hd.complete"),
            (0, _) => t!("desktop.arknights.hd.idle"),
            (_, Some(EnhanceWaiting::GameRuns)) => t!("desktop.arknights.hd.gameRuns", count = work.left),
            (_, Some(EnhanceWaiting::Paused)) => t!("desktop.arknights.hd.paused", count = work.left),
            _ => match enhance_time_left(work) {
                Some(time) => t!("desktop.arknights.hd.working", count = work.left, time = time),
                None => t!("desktop.arknights.hd.waiting", count = work.left),
            },
        };
        let mut row = SettingRow::new("work", t!("desktop.arknights.hd.background")).description(text);
        if let Some(error) = &work.error {
            row = row.note(Tone::Danger, error.clone());
        } else if work.failed > 0 {
            row = row.note(Tone::Warning, t!("desktop.arknights.hd.failed", count = work.failed));
        }
        let busy = self.acting.is_busy();
        if work.left > 0 && work.waiting == Some(EnhanceWaiting::GameRuns) {
            row = row.control(
                Button::new("in-game", t!("desktop.arknights.hd.inGame"))
                    .loading(self.acting.is("in-game"))
                    .disabled(busy)
                    .on_click(cx.listener(|page, _, _, cx| page.run("in-game", arknights_enhance_in_game, cx))),
            );
        }
        if work.applicable > 0 {
            row = row.control(
                Button::new("apply", t!("desktop.arknights.hd.apply"))
                    .loading(self.acting.is("apply"))
                    .disabled(busy)
                    .on_click(cx.listener(|page, _, _, cx| page.apply(cx))),
            );
        }
        if work.left > 0 || (work.unlisted && work.waiting.is_some()) || work.preparing {
            let paused = matches!(work.waiting, Some(EnhanceWaiting::Paused | EnhanceWaiting::NoEngine));
            let (label, symbol) = if paused {
                (t!("desktop.arknights.hd.resume"), Lucide::Play)
            } else {
                (t!("desktop.arknights.hd.pause"), Lucide::Pause)
            };
            row = row.control(
                Button::new("pause", label).icon(symbol).loading(self.acting.is("pause")).disabled(busy).on_click(
                    cx.listener(move |page, _, _, cx| {
                        page.run("pause", move || arknights_enhance_pause(!paused), cx);
                    }),
                ),
            );
        }
        row.when(total > 0 && work.left > 0, |row| row.child(ProgressBar::new(work.done as f32 / total as f32).thin()))
    }

    fn cache_row(&self, cx: &mut Context<Self>) -> Option<SettingRow> {
        let (limit, used) = *self.cache.read(cx).value()?;
        let needed = self.work.needed_bytes;
        let text = if needed > 0 {
            t!("desktop.arknights.hd.cacheNeeded", used = gigabytes(used), needed = gigabytes(needed))
        } else {
            t!("desktop.arknights.hd.cacheUsed", used = gigabytes(used))
        };
        let busy = self.acting.is_busy();
        let mut choice = Select::new("limit", limit).width(px(110.)).locked(busy);
        for option in LIMITS {
            choice = choice.option(option, format!("{option} GB"));
        }
        let row = SettingRow::new("cache", t!("desktop.arknights.hd.cache"))
            .description(text)
            .control(choice.on_change(cx.listener(|page, limit: &u64, _, cx| {
                let limit = *limit;
                page.run("limit", move || arknights_set_enhance_cache(limit), cx);
            })))
            .control(
                Button::new("clear", t!("desktop.arknights.hd.clear"))
                    .loading(self.acting.is("clear"))
                    .disabled(busy || used == 0)
                    .on_click(cx.listener(|page, _, _, cx| page.run("clear", arknights_clear_enhance_cache, cx))),
            );
        Some(row)
    }
}

impl SettingsPart for QualityPage {
    fn head(&mut self, head: Head, _: &mut Window, _: &mut Context<Self>) -> Head {
        head.description(t!("arknights.settings.readOnly"))
    }

    fn shown(&mut self, shown: bool, _: Option<SharedString>, _: &mut Window, cx: &mut Context<Self>) {
        self.acting.clear();
        self.status.update(cx, |status, cx| status.show(shown, cx));
        self.cache.update(cx, |cache, cx| cache.show(shown, cx));
        self.original.update(cx, |row, cx| row.show(shown, cx));
        if shown {
            cx.spawn(async |this, cx| {
                let status = task::attempt(|| Ok(arknights_enhance_status())).await;
                let _ = this.update(cx, |page, cx| {
                    page.work = status.unwrap_or_default();
                    cx.notify();
                });
            })
            .detach();
        }
    }
}

impl Render for QualityPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let status = self.status.read(cx);
        let (known, failure) = (status.value().is_some(), status.failure());
        let mode = status.value().map_or(HdMode::Off, |state| state.quality.mode);
        // The game's own art is enlarged only while anything is.
        self.original.update(cx, |row, cx| row.lock(mode == HdMode::Off, cx));
        groups()
            .children(self.acting.notice())
            .children(failure)
            .child(SettingGroup::new("").child(self.mode_row(mode, known, cx)).child(self.original.clone()))
            .when(self.work.supported, |page| {
                page.child(SettingGroup::new("").child(self.work_row(cx)).children(self.cache_row(cx)))
            })
    }
}
