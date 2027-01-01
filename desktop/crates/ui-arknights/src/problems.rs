//! The Mods that are not used, or not whole, each with its reason and what helps. One sheet for
//! the manager and the window in the game.

use std::{rc::Rc, time::Duration};

use qaqr_core::{
    api::{
        arknights::{
            ModName, PROBLEMS_CHANGED, Problem, ProblemAction, SwitchSet, arknights_problem_count, arknights_problems,
            arknights_switch_set, needing_attention,
        },
        games::{self, LaunchRequest},
    },
    desktop::notifications::{ChangeReason, MODS_CHANGED, ModsChanged},
    games::definitions::ARKNIGHTS,
    task,
};
use qaqr_ui::{label::tooltip, prelude::*};

use crate::{
    page::{Links, Target},
    tools,
};

const ROW: Pixels = px(92.);

/// How many Mods need attention, for the entries that lead here.
pub struct Problems {
    count: usize,
}

struct Current(Entity<Problems>);

impl Global for Current {}

impl Problems {
    pub fn global(cx: &mut App) -> Entity<Self> {
        if !cx.has_global::<Current>() {
            let problems = cx.new(|cx: &mut Context<Self>| {
                cx.spawn(async |this, cx| {
                    let mut changes = PROBLEMS_CHANGED.stream();
                    while let Some(count) = changes.latest().await {
                        if this.update(cx, |this: &mut Self, cx| this.receive(count, cx)).is_err() {
                            break;
                        }
                    }
                })
                .detach();
                cx.spawn(async |this, cx| {
                    let mut changes = MODS_CHANGED.stream();
                    // What an earlier session left. Counting reads the library, so pages go first.
                    let mut pause = Duration::from_secs(4);
                    loop {
                        cx.background_executor().timer(pause).await;
                        pause = Duration::from_millis(1500);
                        if let Ok(count) = task::attempt(|| Ok(arknights_problem_count())).await
                            && this.update(cx, |this: &mut Self, cx| this.receive(count, cx)).is_err()
                        {
                            return;
                        }
                        let concerns = |change: &ModsChanged| {
                            change.game_id == ARKNIGHTS && change.reason != ChangeReason::Preview
                        };
                        loop {
                            match changes.next().await {
                                Some(change) if concerns(&change) => break,
                                Some(_) => {}
                                None => return,
                            }
                        }
                    }
                })
                .detach();
                Self { count: 0 }
            });
            cx.set_global(Current(problems));
        }
        cx.global::<Current>().0.clone()
    }

    fn receive(&mut self, count: usize, cx: &mut Context<Self>) {
        if self.count != count {
            self.count = count;
            cx.notify();
        }
    }
}

/// The entry in a header. It takes no room while nothing needs attention.
pub fn entry(links: &Links, size: Pixels, cx: &mut App) -> Option<impl IntoElement + use<>> {
    let count = Problems::global(cx).read(cx).count;
    let links = links.clone();
    (count > 0).then(|| {
        let label = t!("desktop.arknights.problems.entry", count = count);
        IconButton::new("problems", Lucide::TriangleAlert, label)
            .size(size)
            .on_click(move |_, window, cx| open(links.clone(), window, cx))
    })
}

struct List {
    links: Links,
    problems: Option<Rc<Vec<Problem>>>,
    /// The version that is being switched off.
    working: Option<String>,
    error: Option<SharedString>,
    list: VirtualState,
}

/// Opens the list. In the manager `links` lead to its pages, in the game to those of its window.
pub fn open(links: Links, window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx: &mut Context<List>| {
        cx.spawn(async |this, cx| {
            let mut changes = PROBLEMS_CHANGED.stream();
            while changes.latest().await.is_some() {
                if this.update(cx, |this: &mut List, cx| this.read(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        let mut list = List { links, problems: None, working: None, error: None, list: VirtualState::new(cx) };
        list.read(cx);
        list
    });
    Sheet::new(t!("desktop.arknights.problems.title"))
        .subtitle(t!("desktop.arknights.problems.subtitle"))
        .width(px(560.))
        .fill()
        .body(view)
        .buttons(|_, _| vec![DialogButton::close()])
        .open(window, cx);
}

/// Opens the list from anywhere in the manager.
pub fn open_in_manager(window: &mut Window, cx: &mut App) {
    open(Links::of_manager(), window, cx);
}

fn title_of(version: &ModName) -> (String, String) {
    let mut levels: Vec<_> = version.mod_name.split('›').collect();
    let title = levels.pop().unwrap_or_default().to_owned();
    levels.insert(0, &version.character_name);
    (title, levels.join(" · "))
}

impl List {
    fn read(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let found = task::attempt(|| Ok(arknights_problems())).await;
            let _ = this.update(cx, |this, cx| {
                match found {
                    Ok(found) => {
                        let count = needing_attention(&found);
                        Problems::global(cx).update(cx, |problems, cx| problems.receive(count, cx));
                        this.problems = Some(Rc::new(found));
                    }
                    Err(error) => this.error = Some(error.to_string().into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn switch_off(&mut self, version: ModName, cx: &mut Context<Self>) {
        if self.working.is_some() {
            return;
        }
        self.working = Some(version.id());
        self.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let set = SwitchSet { release: vec![version], ..SwitchSet::default() };
            let done = task::attempt(move || arknights_switch_set(set)).await;
            let _ = this.update(cx, |this, cx| {
                this.working = None;
                this.error = done.err().map(|error| error.to_string().into());
                this.read(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// The launcher of the game repairs its files.
    fn open_launcher(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let done = task::attempt(|| games::launch_game(LaunchRequest::Official, Some(ARKNIGHTS))).await;
            let _ = this.update(cx, |this, cx| {
                this.error = done.err().map(|error| error.to_string().into());
                cx.notify();
            });
        })
        .detach();
    }

    fn row(&mut self, at: usize, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(problem) = self.problems.as_ref().and_then(|all| all.get(at)).cloned() else {
            return div().into_any_element();
        };
        let tokens = cx.tokens().clone();
        let Problem { version, kind, reason, step, action, enabled, .. } = problem;
        let (title, place) = title_of(&version);
        let (mark, tone) = match kind {
            kind if !kind.needs_attention() => (Lucide::Info, tokens.info),
            _ if enabled => (Lucide::TriangleAlert, tokens.warning),
            _ => (Lucide::TriangleAlert, tokens.fg3),
        };
        let links = self.links.clone();
        let to_page = {
            let version = version.clone();
            move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                let (target, focus) = Target::of_mod(&version, cx);
                close_layer(window, cx);
                (links.open)(target, focus, window, cx);
            }
        };
        let working = self.working.as_deref() == Some(version.id().as_str());
        let mut buttons = Vec::new();
        if action == ProblemAction::Tools {
            let (owner, title) = (version.clone(), SharedString::from(title.clone()));
            buttons.push(
                IconButton::new("tools", Lucide::Wrench, t!("arknights.tools"))
                    .on_click(move |_, window, cx| tools::open(owner.clone(), title.clone(), window, cx)),
            );
        }
        if action == ProblemAction::OfficialLauncher {
            buttons.push(
                IconButton::new("launcher", Lucide::ExternalLink, t!("games.updates.openOfficial"))
                    .on_click(cx.listener(|this, _, _, cx| this.open_launcher(cx))),
            );
        }
        if enabled && kind.is_of_the_mod() {
            let owner = version.clone();
            buttons.push(
                IconButton::new("off", Lucide::Undo2, t!("desktop.arknights.problems.switchOff"))
                    .loading(working)
                    .on_click(cx.listener(move |this, _, _, cx| this.switch_off(owner.clone(), cx))),
            );
        }
        div()
            .id(("problem", at))
            .h(ROW)
            .w_full()
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(12.))
            .rounded(radius::CONTROL)
            .hover(|style| style.bg(tokens.control_hover))
            .child(icon(mark, px(18.), tone))
            .child(
                div()
                    .id("words")
                    .flex_1()
                    .min_w_0()
                    .cursor_pointer()
                    .on_click(to_page)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(title))
                            .child(
                                div().min_w_0().truncate().text_size(text::SMALL).text_color(tokens.fg3).child(place),
                            ),
                    )
                    .child(
                        div()
                            .id("reason")
                            .mt(px(2.))
                            .line_clamp(2)
                            .text_size(text::SMALL)
                            .text_color(tokens.fg2)
                            .child(reason.clone())
                            .tooltip(tooltip(reason)),
                    )
                    .when(!step.is_empty(), |words| {
                        words.child(
                            div()
                                .mt(px(2.))
                                .truncate()
                                .text_size(text::SMALL)
                                .text_color(tokens.accent_text)
                                .child(step),
                        )
                    }),
            )
            .children(buttons)
            .into_any_element()
    }
}

impl Render for List {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = cx.tokens().clone();
        let view = div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .children(self.error.clone().map(|error| Notice::new(Tone::Danger, error)));
        match self.problems.as_ref().map(|all| all.len()) {
            None => view.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_color(tokens.fg2)
                    .child(Spinner::new())
                    .child(t!("desktop.arknights.problems.reading")),
            ),
            Some(0) => view.child(EmptyState::new(Lucide::CircleCheck, t!("desktop.arknights.problems.none"))),
            Some(count) => view.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(VirtualList::new("problems", &self.list, count, cx.processor(Self::row)).item_height(ROW)),
            ),
        }
    }
}
