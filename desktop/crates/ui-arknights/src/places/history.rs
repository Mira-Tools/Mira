//! The last switches, each with the way back to before it, and a restore point for each day.

use qaqr_core::{
    api::arknights_library::{
        self as api, HISTORY_CHANGED, LeftOut, PointInfo, Reason, Step, Switched, arknights_restore, arknights_undo,
    },
    error::Result,
    games::arknights::layout::{ModName, version_label},
    task,
    view::dates,
};
use qaqr_ui::{label::tooltip, prelude::*};

use super::Place;
use crate::{
    actions::{SWITCHED, reload_text, say_reload},
    library::ArknightsLibrary,
    page::{Focus, Links, Target},
};

/// Versions a step names before the rest is only counted.
const NAMED: usize = 3;
const LISTED: usize = 12;

fn say(name: &str) -> String {
    t!(&format!("desktop.ark.history.{name}"))
}

/// What switched the versions.
fn reason_name(reason: &Reason) -> String {
    match reason {
        Reason::Choice | Reason::Other => say("choice"),
        Reason::Preset(name) => t!("desktop.ark.history.preset", name = name),
        Reason::Rotation => say("rotation"),
        Reason::Hotkey => say("hotkey"),
        Reason::Pause => say("pause"),
        Reason::Removal => say("removal"),
        Reason::Undo => say("undone"),
        Reason::Restore => say("restored"),
    }
}

const fn reason_icon(reason: &Reason) -> Lucide {
    match reason {
        Reason::Choice | Reason::Other => Lucide::MousePointerClick,
        Reason::Preset(_) => Lucide::Layers,
        Reason::Rotation => Lucide::Shuffle,
        Reason::Hotkey => Lucide::Keyboard,
        Reason::Pause => Lucide::EyeOff,
        Reason::Removal => Lucide::Trash,
        Reason::Undo => Lucide::Undo2,
        Reason::Restore => Lucide::CalendarClock,
    }
}

fn name_of(version: &ModName) -> String {
    format!("{} · {}", version.character_name, version_label(&version.mod_name))
}

/// Says what became of a switch: what was left out, what the running game still has to do, and,
/// with `way_back`, offers to take it back. The message takes the place of the one before.
pub(crate) fn say_switched(text: String, switched: &Switched, way_back: bool, window: &mut Window, cx: &mut App) {
    let left: Vec<_> = switched.left_out.iter().take(LISTED).map(describe).collect();
    let toast = Toast::new(text).key(SWITCHED);
    let toast = match (&switched.reload_error, left.is_empty()) {
        (Some(error), _) => toast.warning().detail(t!("arknights.reloadToggleFailed", error = error)),
        (None, false) => toast.warning().detail(left.join("\n")).sticky(),
        (None, true) => toast.success(),
    };
    // A game that is still loading gets a message of its own, which goes when it has caught up.
    let toast = match reload_text(&switched.reload).filter(|_| left.is_empty() && !switched.reload.waiting) {
        Some(note) => toast.detail(note),
        None => toast,
    };
    let step = api::arknights_last_step().filter(|_| way_back && !switched.changed.is_empty());
    let toast = match step {
        Some(step) => toast.action(say("undo"), move |window, cx| undo(step.clone(), window, cx)),
        None => toast,
    };
    toast.show_in(window, cx);
    if switched.reload.waiting {
        say_reload(&switched.reload, window, cx);
    }
}

fn describe(left: &LeftOut) -> String {
    t!("desktop.ark.history.leftOut", name = name_of(&left.version), reason = left.reason)
}

/// Goes back to before a step and says so.
pub(crate) fn undo(step: String, window: &mut Window, cx: &mut App) {
    perform(move || arknights_undo(&step), say("done"), window, cx);
}

fn perform(
    work: impl FnOnce() -> Result<Switched> + Send + 'static,
    text: String,
    window: &mut Window,
    cx: &mut App,
) {
    window
        .spawn(cx, async move |cx| {
            let result = task::attempt(work).await;
            let _ = cx.update(|window, cx| match result {
                Ok(switched) => say_switched(text, &switched, false, window, cx),
                Err(error) => Toast::error(&error).show_in(window, cx),
            });
        })
        .detach();
}

pub struct HistoryPage {
    links: Links,
    steps: Vec<Step>,
    points: Vec<PointInfo>,
    is_read: bool,
    /// The step or the day that is being gone back to.
    working: Option<SharedString>,
}

impl HistoryPage {
    pub fn new(links: Links, _: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.spawn(async |this, cx| {
            let mut changes = HISTORY_CHANGED.stream();
            loop {
                let found = task::attempt(|| Ok((api::arknights_steps(), api::arknights_restore_points()))).await;
                let known = this.update(cx, |this, cx| {
                    if let Ok((steps, points)) = found {
                        (this.steps, this.points) = (steps, points);
                    }
                    this.is_read = true;
                    cx.notify();
                });
                if known.is_err() || changes.latest().await.is_none() {
                    break;
                }
            }
        })
        .detach();
        // It knows what the versions are called.
        let library = ArknightsLibrary::global(cx);
        cx.observe(&library, |_, _, cx| cx.notify()).detach();
        Self { links, steps: Vec::new(), points: Vec::new(), is_read: false, working: None }
    }

    fn work(
        &mut self,
        id: SharedString,
        work: impl FnOnce() -> Result<Switched> + Send + 'static,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.working.is_some() {
            return;
        }
        self.working = Some(id);
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = task::attempt(work).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.working = None;
                cx.notify();
                match result {
                    Ok(switched) => say_switched(text, &switched, false, window, cx),
                    Err(error) => Toast::error(&error).show_in(window, cx),
                }
            });
        })
        .detach();
    }

    fn step(&self, at: usize, step: &Step, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let tokens = cx.tokens().clone();
        let directory = ArknightsLibrary::global(cx).read(cx).directory().clone();
        let name_of = |name: &ModName| format!("{} · {}", name.character_name, directory.title_of(name));
        let on = step.changes.iter().filter(|change| change.enabled).count();
        let counts = [(on, "on"), (step.changes.len() - on, "off")];
        let counts = counts.into_iter().filter(|(count, _)| *count > 0);
        let counts: Vec<_> = counts.map(|(count, name)| t!(&format!("desktop.ark.history.{name}"), count = count)).collect();
        // What was switched on says more than what made room for it.
        let mut changes: Vec<_> = step.changes.iter().collect();
        changes.sort_by_key(|change| !change.enabled);
        let names: Vec<_> = changes.iter().take(NAMED).map(|change| name_of(&change.name)).collect();
        let hint: Vec<_> = changes
            .iter()
            .take(LISTED)
            .map(|change| format!("{} {}", if change.enabled { "+" } else { "−" }, name_of(&change.name)))
            .chain((changes.len() > LISTED).then(|| t!("desktop.arknights.andMore", count = changes.len() - LISTED)))
            .collect();
        let first = changes.first().map(|change| change.name.clone()).filter(|_| changes.len() <= NAMED);
        let id = SharedString::from(step.id.clone());
        let running = self.working.as_ref() == Some(&id);
        let undo = {
            let (id, newer) = (id.clone(), at);
            cx.listener(move |this, _: &ClickEvent, window, cx| {
                let step = id.to_string();
                let work = move || arknights_undo(&step);
                if newer == 0 {
                    return this.work(id.clone(), work, say("done"), window, cx);
                }
                let (view, id) = (cx.entity(), id.clone());
                Question::new(t!("desktop.ark.history.backTitle", count = newer + 1))
                    .detail(say("backDetail"))
                    .action(say("back"))
                    .then(window, cx, move |window, cx| {
                        view.update(cx, |this, cx| this.work(id, work, say("done"), window, cx));
                    });
            })
        };
        let open = self.links.open.clone();
        div()
            .id(id)
            .w_full()
            .min_h(px(58.))
            .px(px(12.))
            .py(px(8.))
            .flex()
            .items_center()
            .gap(px(12.))
            .rounded(px(11.))
            .hover(|style| style.bg(tokens.hover))
            .tooltip(tooltip(hint.join("\n")))
            .when_some(first, |row, version| {
                row.cursor_pointer().on_click(move |_, window, cx| {
                    let (target, focus): (Target, Option<Focus>) = Target::of_mod(&version, cx);
                    open(target, focus, window, cx);
                })
            })
            .child(icon(reason_icon(&step.reason), px(18.), tokens.fg3))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div().truncate().child(format!("{} · {}", reason_name(&step.reason), counts.join("，"))),
                    )
                    .child(
                        div().truncate().text_size(text::SMALL).text_color(tokens.fg3).child(names.join("、")),
                    ),
            )
            .child(div().flex_none().text_size(text::SMALL).text_color(tokens.fg3).child(dates::from_millis(step.at)))
            .child(
                IconButton::new("undo", Lucide::Undo2, if at == 0 { say("undo") } else { say("back") })
                    .filled()
                    .loading(running)
                    .disabled(self.working.is_some())
                    .on_click(undo),
            )
    }

    fn point(&self, point: &PointInfo, cx: &mut Context<Self>) -> SettingRow {
        let id = SharedString::from(point.day.clone());
        let running = self.working.as_ref() == Some(&id);
        SettingRow::new(id.clone(), point.day.clone())
            .description(t!("desktop.ark.history.pointNote", count = point.count, time = dates::from_millis(point.at)))
            .control(
                Button::new("restore", say("restore"))
                    .loading(running)
                    .disabled(self.working.is_some())
                    .on_click(cx.listener(move |_, _, window, cx| {
                        let (day, view, id) = (id.to_string(), cx.entity(), id.clone());
                        Question::new(t!("desktop.ark.history.restoreTitle", day = day))
                            .detail(say("restoreDetail"))
                            .action(say("restore"))
                            .then(window, cx, move |window, cx| {
                                let work = move || arknights_restore(&day);
                                view.update(cx, |this, cx| this.work(id, work, say("restoredDone"), window, cx));
                            });
                    })),
            )
    }
}

impl Render for HistoryPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bar = Place::History.bar(None, Vec::new(), &self.links, cx);
        let page = ScrollPage::new("history").bar(bar);
        if self.is_read && self.steps.is_empty() && self.points.is_empty() {
            let empty = EmptyState::new(Lucide::ListRestart, say("empty")).detail(say("emptyDetail"));
            return Place::History.island(page.child(empty), cx);
        }
        let steps: Vec<_> = self.steps.clone();
        let steps: Vec<_> = steps.iter().enumerate().map(|(at, step)| self.step(at, step, cx).into_any_element()).collect();
        let points: Vec<_> = self.points.clone();
        let points: Vec<_> = points.iter().map(|point| self.point(point, cx)).collect();
        let heading = |text: String| {
            div().px(px(12.)).pb(px(4.)).text_size(text::LARGE).font_weight(FontWeight::SEMIBOLD).child(text)
        };
        let content = div()
            .w_full()
            .max_w(px(920.))
            .mx_auto()
            .flex()
            .flex_col()
            .gap(px(24.))
            .when(!steps.is_empty(), |page| {
                page.child(div().mx(px(-12.)).flex().flex_col().gap(px(2.)).child(heading(say("steps"))).children(steps))
            })
            .when(!points.is_empty(), |page| {
                let group = SettingGroup::new(say("points")).description(say("pointsNote")).children(points);
                page.child(group)
            });
        Place::History.island(page.child(content), cx)
    }
}
