//! EFMR of Endfield while playing. Each page asks the game itself, and only while it is open.

mod diagnostics;
mod motion;
mod session;
mod stage;

use std::time::Duration;

use qaqr_core::{api::efmr::Heard, task};
use qaqr_ui::prelude::*;

pub use self::{diagnostics::DiagnosticsPage, motion::MotionPage, session::SessionPage};

const LOOK: Duration = Duration::from_secs(1);
/// While something moves on the page.
const LOOK_CLOSELY: Duration = Duration::from_millis(400);

fn text(key: &str) -> String {
    t!(format!("desktop.efmr.{key}"))
}

/// Asks the game again and again while `wanted` names a revision of the page. An answer to a question from before a
/// command, which raises the revision, does not turn the command back. `receive` says when to ask again.
fn follow<V: 'static, T: Send + 'static>(
    wanted: impl Fn(&V, &App) -> Option<u64> + 'static,
    ask: fn() -> T,
    receive: impl Fn(&mut V, T, &mut Context<V>) -> Duration + 'static,
    cx: &mut Context<V>,
) -> Task<()> {
    cx.spawn(async move |this, cx| {
        loop {
            let Ok(revision) = this.read_with(cx, |this, cx| wanted(this, cx)) else { break };
            let mut pause = LOOK;
            if revision.is_some()
                && let Ok(answer) = task::attempt(move || Ok(ask())).await
            {
                let next = this.update(cx, |this, cx| (wanted(this, cx) == revision).then(|| receive(this, answer, cx)));
                pause = next.ok().flatten().unwrap_or(LOOK_CLOSELY);
            }
            cx.background_executor().timer(pause).await;
        }
    })
}

/// Takes an answer, unless the pipe was busy and there is an earlier one.
fn keep<T>(known: &mut Option<Heard<T>>, answer: Heard<T>) {
    if !matches!((&answer, &known), (Heard::Busy, Some(_))) {
        *known = Some(answer);
    }
}

fn said<T>(known: &Option<Heard<T>>) -> Option<&T> {
    match known {
        Some(Heard::Said(answer)) => Some(answer),
        _ => None,
    }
}

/// Why the game shows nothing on a page.
fn notice<T>(known: &Option<Heard<T>>) -> Option<Notice> {
    match known {
        Some(Heard::Absent) => Some(Notice::new(Tone::Neutral, text("session.absent"))),
        Some(Heard::Old) => Some(Notice::new(Tone::Info, text("session.old"))),
        Some(Heard::Silent(reason)) => Some(Notice::new(Tone::Warning, reason.clone())),
        None | Some(Heard::Busy | Heard::Said(_)) => None,
    }
}

/// What stands on a page before anything was read.
fn placeholder() -> AnyElement {
    let rows = (0..6).map(|_| Skeleton::new().height(px(56.)).corner(radius::CARD));
    div().flex().flex_col().gap(px(8.)).children(rows).into_any_element()
}
