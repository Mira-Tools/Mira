//! How fast a running game is and what its Mods take of it, for EFMR and for the engine of the importers.

use qaqr_core::{
    api::efmr::{CompareState, Comparison, FrameTimes, Performance},
    i18n,
};
use qaqr_ui::prelude::*;

/// More than this part of the memory in use makes the game load again and again.
const FULL: f64 = 0.95;
/// A hitch of longer ago says little about now.
const RECENT: f64 = 60.;
/// Milliseconds below which something is not worth a line.
const LITTLE: f64 = 0.005;

pub fn text(key: &str) -> String {
    t!(format!("desktop.efmr.perf.{key}"))
}

/// Something with what it takes of each frame, in milliseconds.
pub struct Cost {
    pub name: SharedString,
    pub ms: f64,
}

fn stat(label: String, value: String, tokens: &Tokens) -> Div {
    div()
        .flex_1()
        .min_w(px(84.))
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(div().text_size(text::SMALL).text_color(tokens.fg3).child(label))
        .child(div().text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).child(value))
}

/// Frames, memory and hitches. The first answer of a game has no frames yet. `label` is what `perf.mods` is called.
pub fn numbers(perf: &Performance, label: String, tokens: &Tokens) -> SettingGroup {
    let times = perf.times;
    if times.frames == 0 {
        let spinner = Spinner::new().color(tokens.accent_text);
        return SettingGroup::new("").child(div().py(px(14.)).flex().justify_center().child(spinner));
    }
    let stats = div()
        .py(px(10.))
        .flex()
        .flex_wrap()
        .gap(px(12.))
        .child(stat(text("fps"), format!("{:.0}", times.fps), tokens))
        .child(stat(text("low1"), format!("{:.0}", times.low1), tokens))
        .child(stat(text("frame"), format!("{:.1} ms", times.median), tokens));
    let memory = perf.memory;
    let used = if memory.budget > 0. { memory.usage / memory.budget } else { 0. };
    let gigabytes = |mebibytes: f64| format!("{:.1}", mebibytes / 1024.);
    let all = (memory.budget > 0.).then(|| {
        let mut words = t!("desktop.efmr.perf.memoryOf", used = gigabytes(memory.usage), all = gigabytes(memory.budget));
        if memory.mods > 0. {
            words = format!("{words} · {}", t!("desktop.efmr.perf.memoryMods", size = gigabytes(memory.mods)));
        }
        InfoRow::new(text("memory"), words).tone(if used > FULL { Tone::Warning } else { Tone::Neutral })
    });
    let hitch = match perf.hitch.filter(|hitch| hitch.ago < RECENT) {
        Some(hitch) => t!("desktop.efmr.perf.hitchAgo", ms = format!("{:.0}", hitch.ms), seconds = format!("{:.0}", hitch.ago)),
        None => text("noHitch"),
    };
    let mods = if perf.hidden { text("modsHidden") } else { format!("{:.2} ms", perf.mods.ms) };
    SettingGroup::new("")
        .child(stats)
        .children(all)
        .child(InfoRow::new(text("hitch"), hitch))
        .child(InfoRow::new(label, mods))
}

/// The most expensive first, at most `listed`. Nothing when none takes anything worth a line.
pub fn costs(id: &'static str, costs: impl IntoIterator<Item = Cost>, listed: usize, names: Pixels) -> Option<RankBars> {
    let mut costs: Vec<Cost> = costs.into_iter().filter(|cost| cost.ms >= LITTLE).collect();
    costs.sort_by(|a, b| b.ms.total_cmp(&a.ms));
    costs.truncate(listed);
    (!costs.is_empty()).then(|| {
        let bars = RankBars::new(id).name_width(names).format(|value| format!("{value:.2} ms"));
        costs.into_iter().fold(bars, |bars, cost| bars.row(cost.name, cost.ms))
    })
}

/// Bars below a heading and a line about it.
pub fn ranked(title: String, hint: String, bars: RankBars) -> SettingGroup {
    SettingGroup::new(title).description(hint).child(div().pt(px(8.)).child(bars))
}

fn table(shown: FrameTimes, hidden: FrameTimes, tokens: &Tokens) -> Div {
    let line = |label: String, values: [String; 2]| {
        let [with, without] = values;
        div()
            .h(px(32.))
            .flex()
            .items_center()
            .child(div().flex_1().min_w_0().truncate().text_color(tokens.fg2).child(label))
            .child(div().w(px(92.)).text_right().child(with))
            .child(div().w(px(92.)).text_right().child(without))
    };
    let both = |value: fn(&FrameTimes) -> f64, digits: usize| [shown, hidden].map(|times| format!("{:.digits$}", value(&times)));
    let more = shown.average - hidden.average;
    let words = match more {
        more if more.abs() < 0.05 => text("same"),
        more if more > 0. => t!("desktop.efmr.perf.slower", ms = format!("{more:.1}")),
        more => t!("desktop.efmr.perf.faster", ms = format!("{:.1}", -more)),
    };
    div()
        .pb(px(8.))
        .flex()
        .flex_col()
        .child(line(String::new(), [text("withMods"), text("withoutMods")]).text_size(text::SMALL).text_color(tokens.fg3))
        .child(line(text("fps"), both(|times| times.fps, 0)))
        .child(line(text("low1"), both(|times| times.low1, 0)))
        .child(line(text("frameMs"), both(|times| times.average, 1)))
        .child(div().pt(px(4.)).text_color(tokens.fg2).child(words))
}

/// What came of the last comparison, or why it ended early. Nothing before one.
pub fn comparison(compare: &Comparison, tokens: &Tokens) -> Option<AnyElement> {
    match (compare.state, compare.shown, compare.hidden) {
        (CompareState::Done, Some(shown), Some(hidden)) => Some(table(shown, hidden, tokens).into_any_element()),
        (CompareState::Stopped, ..) => {
            let known = format!("desktop.efmr.perf.ended.{}", compare.reason.as_deref().unwrap_or_default());
            let words = if i18n::exists(&known) { t!(known) } else { text("ended.other") };
            Some(div().pb(px(8.)).child(Notice::new(Tone::Info, words)).into_any_element())
        }
        _ => None,
    }
}
