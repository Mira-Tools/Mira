//! Whether Mods still fit after an update of the game, by Mod, and what the engine does about those that do not.

use std::time::{Duration, Instant};

use qaqr_core::{
    api::engine::{self, BoneTrust, EngineField, EngineFile, MatchReport, MatchState, ModMatches},
    task,
};
use qaqr_ui::{prelude::*, session::LibraryTarget};

use super::state::{Engine, Held, text};
use crate::registry::{Head, SettingsPart, groups};

const COMMAND: &str = "matches";
/// How old the counts of a running game get, which grow as characters appear.
const FRESH: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Filter {
    #[default]
    All,
    Of(MatchState),
}

impl Filter {
    const ALL: [Self; 4] =
        [Self::All, Self::Of(MatchState::Suspected), Self::Of(MatchState::Remapped), Self::Of(MatchState::Unseen)];

    fn keeps(self, state: MatchState) -> bool {
        match self {
            Self::All => true,
            Self::Of(own) => own == state,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Of(state) => state_name(state),
        }
    }
}

const fn state_name(state: MatchState) -> &'static str {
    match state {
        MatchState::Suspected => "suspected",
        MatchState::Remapped => "remapped",
        MatchState::Unseen => "unseen",
        MatchState::Fits => "fits",
    }
}

const fn state_tone(state: MatchState) -> Tone {
    match state {
        MatchState::Suspected => Tone::Warning,
        MatchState::Remapped => Tone::Info,
        MatchState::Unseen => Tone::Neutral,
        MatchState::Fits => Tone::Success,
    }
}

/// The positions of the Mods a filter and a search leave.
fn visible(mods: &[ModMatches], filter: Filter, query: &str) -> Vec<usize> {
    let query = query.trim().to_lowercase();
    let keeps = |own: &ModMatches| filter.keeps(own.state()) && own.title.to_lowercase().contains(&query);
    mods.iter().enumerate().filter(|(_, own)| keeps(own)).map(|(index, _)| index).collect()
}

pub struct MatchesPage {
    engine: Entity<Engine>,
    report: Option<Result<MatchReport, SharedString>>,
    /// The scripts of this generation were asked about, and when.
    asked: Option<(u32, Instant)>,
    has_record: bool,
    reading: bool,
    filter: Filter,
    query: SharedString,
}

impl MatchesPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let engine = Engine::of(window, cx);
        cx.observe(&engine, |page: &mut Self, engine, cx| {
            let live = engine.read(cx).live().filter(|live| live.can(COMMAND));
            let generation = live.and_then(|live| live.status.generation);
            match generation {
                None => (page.report, page.asked) = (None, None),
                Some(generation) => {
                    let is_fresh = |(asked, at): (u32, Instant)| asked == generation && at.elapsed() < FRESH;
                    if !page.asked.is_some_and(is_fresh) {
                        page.asked = Some((generation, Instant::now()));
                        page.read(cx);
                    }
                }
            }
        })
        .detach();
        Self {
            engine,
            report: None,
            asked: None,
            has_record: false,
            reading: false,
            filter: Filter::All,
            query: SharedString::default(),
        }
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.reading, true) {
            return;
        }
        let game_id = self.engine.read(cx).game_id.clone();
        cx.spawn(async move |this, cx| {
            let report = task::attempt(move || engine::matches(&game_id)).await;
            let _ = this.update(cx, |page, cx| {
                page.reading = false;
                page.report = Some(report.map_err(|error| error.to_string().into()));
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn look_for_record(&mut self, cx: &mut Context<Self>) {
        let game_id = self.engine.read(cx).game_id.clone();
        cx.spawn(async move |this, cx| {
            let has = task::attempt(move || Ok(engine::has_match_record(&game_id))).await.unwrap_or_default();
            let _ = this.update(cx, |page, cx| {
                page.has_record = has;
                cx.notify();
            });
        })
        .detach();
    }

    fn forget(&mut self, cx: &mut Context<Self>) {
        let page = cx.weak_entity();
        self.engine.update(cx, |engine, cx| {
            let said = if engine.is_running() { "matches.forgottenNow" } else { "matches.forgotten" };
            let done = move |(), cx: &mut App| {
                let _ = page.update(cx, |page, cx| {
                    page.look_for_record(cx);
                    // The running game looks again from here on.
                    page.asked = None;
                });
                Some(Toast::new(text(said)).success())
            };
            engine.run(engine::forget_matches, done, cx);
        });
    }

    fn rules(&self, held: &Held, running: bool, cx: &mut Context<Self>) -> SettingGroup {
        let on = held.settings.is_on(EngineField::Remap);
        let locked = held.settings.protected(EngineField::Remap).is_some();
        let engine = self.engine.downgrade();
        let remap = SettingRow::new("remap", text("matches.remap")).description(text("matches.remapHint")).disabled(locked).control(
            Switch::new("remap", on).disabled(locked).on_change(move |on: &bool, _, cx| {
                let _ = engine.update(cx, |engine, cx| engine.set(EngineField::Remap, *on, cx));
            }),
        );
        // A running game holds what it found out. An older build would write it back.
        let at_once = self.engine.read(cx).can(engine::FORGET_MATCHES);
        let hint = match (running, self.has_record) {
            (true, _) if at_once => "matches.forgetNow",
            (true, _) => "matches.forgetRunning",
            (false, true) => "matches.forgetHint",
            (false, false) => "matches.forgetNothing",
        };
        let forget = SettingRow::new("forget", text("matches.forget")).description(text(hint)).control(
            Button::new("forget-button", text("matches.forget"))
                .small()
                .icon(Lucide::RotateCcw)
                .disabled(if running { !at_once } else { !self.has_record })
                .on_click(cx.listener(|page, _, _, cx| page.forget(cx))),
        );
        SettingGroup::new("").child(remap).child(forget)
    }

    /// What keeps the engine from following meshes: it does not look at them, or bone counts tell nothing here.
    fn trouble(&self, report: &MatchReport) -> Option<AnyElement> {
        if let Some(reason) = &report.disabled {
            let is_ours = reason == "watch";
            let notice = Notice::new(Tone::Info, text(if is_ours { "matches.watchOff" } else { "matches.trackRegions" }));
            let engine = self.engine.downgrade();
            return Some(match is_ours {
                true => notice
                    .action(Button::new("watch", text("matches.watchOn")).small().on_click(move |_, _, cx| {
                        let _ = engine.update(cx, |engine, cx| engine.set(EngineField::Watch, true, cx));
                    }))
                    .into_any_element(),
                false => notice.into_any_element(),
            });
        }
        let BoneTrust::Useless(bones) = report.bones else { return None };
        let words = t!("desktop.engine.matches.bonesUseless", compared = bones.compared);
        Some(Notice::new(Tone::Warning, words).title(text("matches.bones")).into_any_element())
    }

    /// Below the list, while the engine has compared too few meshes to trust their bones.
    fn progress(report: &MatchReport, tokens: &Tokens) -> Option<Div> {
        let BoneTrust::Waiting(bones) = report.bones else { return None };
        let words = t!("desktop.engine.matches.bonesWaiting", compared = bones.compared);
        let shows = report.disabled.is_none() && !report.mods.is_empty();
        shows.then(|| div().text_size(text::SMALL).text_color(tokens.fg3).child(words))
    }

    fn row(index: usize, own: &ModMatches) -> SettingRow {
        let state = own.state();
        let counts = [
            (own.meshes > 0).then(|| t!("desktop.engine.matches.meshes", hits = own.mesh_hits, total = own.meshes)),
            (own.textures > 0).then(|| t!("desktop.engine.matches.textures", hits = own.texture_hits, total = own.textures)),
            (own.remapped > 0).then(|| t!("desktop.engine.matches.remappedCount", count = own.remapped)),
            (state == MatchState::Unseen).then(|| text("matches.unseenHint")),
        ];
        let counts = counts.into_iter().flatten().collect::<Vec<_>>().join(" · ");
        let mut row = SettingRow::new(("mod", index), own.title.clone())
            .badge(Badge::new(text(&format!("matches.states.{}", state_name(state)))).tone(state_tone(state)))
            .description(counts);
        if state == MatchState::Suspected {
            let reasons = own.doubts.join(&t!("common.listSeparator"));
            let count = t!("desktop.engine.matches.suspectedCount", count = own.suspected);
            row = row.note(Tone::Warning, format!("{count}：{reasons}"));
        }
        let Some(name) = own.name.clone() else { return row };
        row.control(IconButton::new(("open", index), Lucide::ArrowUpRight, text("matches.openMod")).on_click(move |_, _, cx| {
            let target = LibraryTarget {
                character: Some(name.character.clone().into()),
                game_mod: Some(name.mod_name.clone().into()).filter(|name: &SharedString| !name.is_empty()),
                resource: None,
            };
            session::open(Route::Library(target), cx);
        }))
    }

    fn list(&self, report: &MatchReport, cx: &mut Context<Self>) -> Div {
        let count = |state: MatchState| report.mods.iter().filter(|own| own.state() == state).count();
        if report.mods.is_empty() {
            return groups().child(EmptyState::new(Lucide::SearchCheck, text("matches.empty")));
        }
        let filters = Filter::ALL.into_iter().fold(Segmented::new("match-filter", self.filter), |filters, filter| {
            let filters = filters.option(filter, text(&format!("matches.filters.{}", filter.name())));
            match filter {
                Filter::Of(state) if count(state) > 0 => filters.count(count(state).to_string()),
                _ => filters,
            }
        });
        let filters = filters.on_change(cx.listener(|page, filter: &Filter, _, cx| {
            page.filter = *filter;
            cx.notify();
        }));
        let search = SearchField::new("match-search", self.query.clone()).placeholder(text("matches.search")).on_change(
            cx.listener(|page, query: &SharedString, _, cx| {
                page.query = query.clone();
                cx.notify();
            }),
        );
        let rows = visible(&report.mods, self.filter, &self.query);
        let bar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(10.))
            .child(filters)
            .child(div().flex_1().min_w(px(200.)).child(search));
        let list = match rows.is_empty() {
            true => EmptyState::new(Lucide::SearchX, text("matches.nothing")).into_any_element(),
            false => {
                let rows: Vec<_> = rows.iter().map(|index| Self::row(*index, &report.mods[*index])).collect();
                SettingGroup::new("").children(rows).into_any_element()
            }
        };
        groups().gap(px(14.)).child(bar).child(list)
    }
}

impl SettingsPart for MatchesPage {
    fn head(&mut self, head: Head, _: &mut Window, cx: &mut Context<Self>) -> Head {
        let refresh = IconButton::new("refresh", Lucide::RefreshCw, t!("common.actions.refresh"))
            .loading(self.reading)
            .disabled(!self.engine.read(cx).can(COMMAND))
            .on_click(cx.listener(|page, _, _, cx| page.read(cx)));
        Engine::bar(&self.engine, head, "matches", cx).action(refresh)
    }

    fn shown(&mut self, shown: bool, _: Option<SharedString>, _: &mut Window, cx: &mut Context<Self>) {
        self.engine.update(cx, |engine, cx| engine.show(shown, cx));
        if shown {
            self.look_for_record(cx);
            // Characters have come and gone since the last visit.
            self.asked = None;
        }
    }
}

impl Render for MatchesPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(instead) = Engine::instead(&self.engine, |status| status.support.matches, COMMAND, cx) {
            return groups().child(instead);
        }
        let engine = self.engine.read(cx);
        let (running, live) = (engine.is_running(), engine.can(COMMAND));
        let Some(held) = engine.held(cx).cloned() else { return groups() };
        let report = match &self.report {
            _ if !running => Some(EmptyState::new(Lucide::Gamepad2, text("matches.notRunning")).into_any_element()),
            _ if !live => None,
            None => Some(super::super::placeholder_rows(4).into_any_element()),
            Some(Err(error)) => {
                let page = cx.weak_entity();
                let retry = move |_: &mut Window, cx: &mut App| {
                    let _ = page.update(cx, |page, cx| page.read(cx));
                };
                Some(InlineError::new(error.clone()).busy(self.reading).on_retry(retry).into_any_element())
            }
            Some(Ok(report)) => {
                let report = report.clone();
                let progress = Self::progress(&report, cx.tokens());
                let list = groups().gap(px(14.)).child(self.list(&report, cx)).children(progress);
                Some(groups().children(self.trouble(&report)).child(list).into_any_element())
            }
        };
        groups()
            .children(Engine::notes(&self.engine, &[EngineFile::Match], COMMAND, cx))
            .child(self.rules(&held, running, cx))
            .children(report)
    }
}

#[cfg(test)]
mod tests {
    use qaqr_core::api::engine::{MatchState, ModMatches};

    use super::{Filter, visible};

    #[test]
    fn a_filter_and_a_search_leave_the_mods_they_name() {
        let own = |title: &str, suspected, mesh_hits| ModMatches { title: title.into(), suspected, mesh_hits, ..Default::default() };
        let mods = [own("甲 / Coat", 2, 4), own("乙 / Dress", 0, 0), own("甲 / Hat", 0, 3)];
        assert_eq!(visible(&mods, Filter::All, ""), [0, 1, 2]);
        assert_eq!(visible(&mods, Filter::All, " 甲 "), [0, 2]);
        assert_eq!(visible(&mods, Filter::Of(MatchState::Suspected), ""), [0]);
        assert_eq!(visible(&mods, Filter::Of(MatchState::Unseen), "dress"), [1]);
    }
}
