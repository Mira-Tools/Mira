//! What SPF does in the running game, what it costs, what is wrong with Mods, and what to send when something is.

use std::{collections::HashMap, sync::Arc, time::Duration};

use qaqr_core::{
    api::spf::{self, LoadErrors, MediaState, Perf, Scene, Severity, SpfField, SpfFile, SpfLog, SpfSettings, said},
    task,
};
use qaqr_ui::{
    chart::{LineChart, RankBars},
    prelude::*,
};

use super::state::{Live, Spf, text};
use crate::{
    registry::{Head, SettingsPart, groups},
    rows::Rows,
};

/// SPF measures for five seconds after each question.
const LOOK: Duration = Duration::from_secs(1);
/// Costs that are shown, the highest first.
const COSTS: usize = 6;
const ERRORS: usize = 30;

pub struct DiagnosticsPage {
    spf: Entity<Spf>,
    perf: Option<Arc<Perf>>,
    media: Option<MediaState>,
    errors: Option<LoadErrors>,
    logs: Vec<SpfLog>,
    /// What Mods are called, by their ids.
    names: HashMap<String, String>,
    /// The Mods of this generation were asked about.
    asked: Option<u32>,
    shown: bool,
    looking: bool,
    exporting: bool,
}

impl DiagnosticsPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let spf = Spf::of(window, cx);
        cx.observe(&spf, |page: &mut Self, _, cx| page.follow(cx)).detach();
        Self {
            spf,
            perf: None,
            media: None,
            errors: None,
            logs: Vec::new(),
            names: HashMap::new(),
            asked: None,
            shown: false,
            looking: false,
            exporting: false,
        }
    }

    /// Asks the running game what this page shows beside the state all pages have.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let spf = self.spf.read(cx);
        let Some(live) = spf.live().filter(|_| self.shown) else {
            if !spf.is_running() {
                (self.perf, self.media, self.errors, self.asked) = (None, None, None, None);
            }
            return;
        };
        let (measures, generation) = (live.features.has("perf"), live.status.generation);
        if generation.is_some() && self.asked != generation {
            self.asked = generation;
            self.read_errors(cx);
        }
        if measures {
            self.measure(cx);
        }
    }

    fn read_errors(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let errors = task::attempt(spf::errors).await.ok();
            let _ = this.update(cx, |this, cx| {
                this.errors = errors;
                cx.notify();
            });
        })
        .detach();
    }

    fn measure(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.looking, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                let answer = task::attempt(|| Ok((spf::perf()?, spf::media(false).ok()))).await.ok();
                let (perf, media) = answer.map_or((None, None), |(perf, media)| (Some(perf), media));
                let go_on = this.update(cx, |this, cx| {
                    this.looking = this.shown && perf.is_some();
                    this.perf = perf.map(Arc::new);
                    this.media = media;
                    cx.notify();
                    this.looking
                });
                if !go_on.unwrap_or(false) {
                    break;
                }
                cx.background_executor().timer(LOOK).await;
            }
        })
        .detach();
    }

    fn state(&self, live: &Live, settings: &SpfSettings) -> SettingGroup {
        let status = &live.status;
        let mut group = SettingGroup::new(text("diagnostics.state"));
        if status.paused {
            let key = settings.key(SpfField::PauseKey).map(|key| key.label()).unwrap_or_default();
            group = group.child(Notice::new(Tone::Warning, t!("desktop.spf.diagnostics.paused", key = key)));
        }
        let version = status.version.clone().unwrap_or_default();
        let mods = status.mods.unwrap_or_default();
        let mut loaded = InfoRow::new(text("diagnostics.mods"), mods.to_string());
        if status.failures > 0 {
            let failures = t!("desktop.spf.diagnostics.failures", count = status.failures);
            loaded = InfoRow::new(text("diagnostics.mods"), format!("{mods} · {failures}")).tone(Tone::Warning);
        }
        group = group.child(InfoRow::new(text("diagnostics.version"), version).copyable()).child(loaded);
        let Some(view) = &live.view else { return group };
        let source = match view.camera.source.as_str() {
            source @ ("modifier" | "viewpoint" | "actor") => text(&format!("diagnostics.sources.{source}")),
            _ => text("diagnostics.sources.none"),
        };
        group
            .child(InfoRow::new(text("diagnostics.scene"), scene(&view.scene)))
            .child(InfoRow::new(text("diagnostics.cameraSource"), source))
            .children(self.media.filter(|media| *media != MediaState::default()).map(|media| {
                let MediaState { sounds, textures, meshes } = media;
                let parts = [
                    (textures.count, t!("desktop.spf.diagnostics.pictures", count = textures.count, size = format!("{:.0}", textures.mib))),
                    (meshes, t!("desktop.spf.diagnostics.models", count = meshes)),
                    (sounds, t!("desktop.spf.diagnostics.sounds", count = sounds)),
                    (textures.failed, t!("desktop.spf.diagnostics.failedPictures", count = textures.failed)),
                ];
                let words: Vec<_> = parts.into_iter().filter(|part| part.0 > 0).map(|part| part.1).collect();
                let tone = if textures.failed > 0 { Tone::Warning } else { Tone::Neutral };
                InfoRow::new(text("panel.media"), words.join(" · ")).tone(tone)
            }))
    }

    fn name(&self, id: &str) -> String {
        self.names.get(&id.to_ascii_lowercase()).cloned().unwrap_or_else(|| id.to_owned())
    }

    fn performance(&self, perf: &Perf, cx: &App) -> SettingGroup {
        let tokens = cx.tokens().clone();
        let stat = |label: String, value: String| {
            div()
                .flex_1()
                .min_w(px(120.))
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(div().text_size(text::SMALL).text_color(tokens.fg3).child(label))
                .child(div().text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).child(value))
        };
        let stats = div()
            .py(px(10.))
            .flex()
            .flex_wrap()
            .gap(px(12.))
            .child(stat(text("diagnostics.fps"), format!("{:.0}", perf.fps)))
            .children(perf.shown.map(|shown| stat(text("diagnostics.shownFps"), format!("{shown:.0}"))))
            .child(stat(text("diagnostics.low1"), format!("{:.0}", perf.low1)))
            .child(stat(text("diagnostics.spfMs"), format!("{:.2} ms", perf.spf_ms)));
        let mods = perf.mods.iter().map(|cost| (self.name(&cost.name), cost.ms));
        let features = perf.features.iter().map(|cost| (feature_name(&cost.name), cost.ms));
        let mut costs: Vec<_> = mods.chain(features).filter(|(_, ms)| *ms >= 0.005).collect();
        costs.sort_by(|a, b| b.1.total_cmp(&a.1));
        let chart = (perf.history.len() > 1).then(|| {
            let labels = vec![SharedString::default(); perf.history.len()];
            div().h(px(150.)).child(
                LineChart::new("frames", labels)
                    .series(text("diagnostics.frame"), perf.history.clone())
                    .format(|value| format!("{value:.1} ms")),
            )
        });
        let ranks = (!costs.is_empty()).then(|| {
            let bars = RankBars::new("costs").format(|value| format!("{value:.2} ms"));
            costs.into_iter().take(COSTS).fold(bars, |bars, (name, ms)| bars.row(name, ms))
        });
        SettingGroup::new(text("diagnostics.perf")).description(text("diagnostics.perfHint")).child(stats).children(chart).children(
            ranks.map(|ranks| {
                div()
                    .pt(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(div().text_size(text::SMALL).text_color(tokens.fg3).child(text("diagnostics.costs")))
                    .child(ranks)
            }),
        )
    }

    fn errors(&self, live: Option<&Live>, cx: &App) -> SettingGroup {
        let tokens = cx.tokens();
        let group = SettingGroup::new(text("diagnostics.errors"));
        let quiet = |words: String| div().py(px(10.)).text_color(tokens.fg3).child(words);
        let Some(live) = live else { return group.child(quiet(text("diagnostics.errorsLater"))) };
        let Some(found) = &self.errors else {
            let words = if live.status.failures > 0 || live.features.is_old() { "errorsUnsupported" } else { "noErrors" };
            return group.child(quiet(text(&format!("diagnostics.{words}"))));
        };
        if found.errors.is_empty() {
            return group.child(quiet(text("diagnostics.noErrors")));
        }
        let rows = found.errors.iter().take(ERRORS).enumerate().map(|(index, error)| {
            let tone = if error.severity == Severity::Error { Tone::Danger } else { Tone::Warning };
            let place = match error.line {
                0 => error.file.clone(),
                line => t!("desktop.spf.diagnostics.place", file = error.file, line = line),
            };
            // One without a Mod is about SPF's own settings, or about a work that cannot be played.
            let is_settings = SpfFile::ALL.iter().any(|file| error.file.ends_with(file.name()));
            let (title, words) = match (error.mod_id.is_empty(), is_settings) {
                (false, _) => (self.name(&error.mod_id), error.text.clone()),
                (true, true) => (text("errors.settings"), said::setting(&error.text)),
                (true, false) => (text("pages.motion"), said::movement(&error.text)),
            };
            let row = SettingRow::new(("error", index), title).description(place).note(tone, words);
            let source = div().max_w(px(320.)).truncate().font_family(theme::FONT_MONO).text_size(text::SMALL);
            row.when(!error.source.is_empty(), |row| row.control(source.child(error.source.trim().to_owned())))
        });
        let more = found.truncated || found.errors.len() > ERRORS;
        let count = found.errors.len().min(ERRORS);
        group
            .children(rows.collect::<Vec<_>>())
            .children(more.then(|| quiet(t!("desktop.spf.diagnostics.truncated", count = count))))
    }

    fn export(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.exporting, true) {
            return;
        }
        cx.notify();
        cx.spawn(async move |this, cx| {
            let answer = task::attempt(spf::export_diagnostics).await;
            let _ = this.update(cx, |this, cx| {
                this.exporting = false;
                match answer {
                    Ok(_) => Toast::new(text("diagnostics.exported")).success().show(cx),
                    Err(error) => Toast::error(&error).show(cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn reports(&self, rows: &Rows<Spf>, settings: &SpfSettings, exports: bool, cx: &mut Context<Self>) -> SettingGroup {
        let locked = settings.protected(SpfFile::Main).is_some();
        let spf = self.spf.downgrade();
        let levels = ["error", "warn", "info", "debug", "off"]
            .into_iter()
            .fold(Select::new("log-level", settings.word(SpfField::LogLevel)).width(px(160.)), |levels, level| {
                levels.option(level.to_owned(), text(&format!("diagnostics.levels.{level}")))
            })
            .locked(locked)
            .on_change(move |level: &String, _, cx| {
                let level = level.clone();
                let _ = spf.update(cx, |spf, cx| spf.set(SpfField::LogLevel, level.as_str(), cx));
            });
        let corners = ["top_left", "top_right", "bottom_left", "bottom_right"]
            .map(|corner| (corner, text(&format!("diagnostics.corners.{corner}"))));
        let log = |log: SpfLog, name: &'static str| {
            Button::new(name, text(&format!("diagnostics.{name}"))).small().icon(Lucide::ScrollText).disabled(!self.logs.contains(&log)).on_click(
                cx.listener(move |page, _, _, cx| {
                    page.spf.update(cx, |spf, cx| spf.run(move || spf::open_log(log), |()| None, cx));
                }),
            )
        };
        let logs = SettingRow::new("logs", text("diagnostics.logs"))
            .control(log(SpfLog::Spf, "spfLog"))
            .control(log(SpfLog::Aurora, "auroraLog"));
        SettingGroup::new(text("diagnostics.reports"))
            .child(SettingRow::new("log-level", text("diagnostics.log_level")).disabled(locked).control(levels))
            .child(rows.switch(SpfField::PerfOverlay))
            .when(settings.is_on(SpfField::PerfOverlay), |group| group.child(rows.choice(SpfField::PerfCorner, &corners)))
            .child(
                SettingRow::new("export", text("diagnostics.export")).description(text("diagnostics.exportHint")).control(
                    Button::new("export", text("diagnostics.exportAction"))
                        .small()
                        .loading(self.exporting)
                        .disabled(!exports)
                        .on_click(cx.listener(|page, _, _, cx| page.export(cx))),
                ),
            )
            .child(logs)
    }
}

/// What the game is doing, in the order of what covers what.
fn scene(scene: &Scene) -> String {
    let states = [
        (scene.loading, "loading"),
        (scene.cutscene, "cutscene"),
        (scene.dialogue, "dialogue"),
        (scene.photo, "photo"),
        (scene.menu, "menu"),
        (scene.fight, "fight"),
    ];
    let state = states.into_iter().find(|state| state.0).map_or("world", |state| state.1);
    text(&format!("diagnostics.scenes.{state}"))
}

/// A feature under the name of its page.
fn feature_name(name: &str) -> String {
    match name {
        "view" => text("pages.camera"),
        "motion" => text("pages.motion"),
        "media" => text("panel.media"),
        "inspect" => text("pages.inspect"),
        name => name.to_owned(),
    }
}

impl SettingsPart for DiagnosticsPage {
    fn head(&mut self, head: Head, _: &mut Window, cx: &mut Context<Self>) -> Head {
        Spf::bar(&self.spf, head, "diagnostics", cx)
    }

    fn shown(&mut self, shown: bool, _: Option<SharedString>, _: &mut Window, cx: &mut Context<Self>) {
        self.shown = shown;
        self.asked = None;
        self.spf.update(cx, |spf, cx| spf.show(shown, cx));
        if shown {
            cx.spawn(async move |this, cx| {
                let (logs, names) = task::attempt(|| Ok((spf::logs(), spf::mod_names()))).await.unwrap_or_default();
                let _ = this.update(cx, |this, cx| {
                    (this.logs, this.names) = (logs, names);
                    cx.notify();
                });
            })
            .detach();
        }
    }
}

impl Render for DiagnosticsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(instead) = Spf::instead(&self.spf, cx) {
            return groups().child(instead);
        }
        let spf = self.spf.read(cx);
        let exports = spf.can("diagnostics");
        let live = spf.live().cloned();
        let Some(held) = spf.held(cx).cloned() else { return groups() };
        let rows = Rows::new(&self.spf, &held.settings, "diagnostics");
        let state = match &live {
            Some(live) => self.state(live, &held.settings),
            None => SettingGroup::new(text("diagnostics.state"))
                .child(div().py(px(10.)).text_color(cx.tokens().fg3).child(text("diagnostics.notRunning"))),
        };
        groups()
            .children(Spf::notes(&self.spf, &[SpfFile::Main, SpfFile::Inspect], cx))
            .child(state)
            .children(self.perf.as_ref().map(|perf| self.performance(perf, cx)))
            .child(self.errors(live.as_ref(), cx))
            .child(self.reports(&rows, &held.settings, exports, cx))
    }
}
