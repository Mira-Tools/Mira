//! The player of movements and the works to choose from, for whichever loader plays them.

use std::rc::Rc;

use qaqr_core::{
    api::spf::MotionSet,
    view::works::{clock, facts},
};
use qaqr_ui::prelude::*;

use crate::chrome::BUTTON;

const ROW: Pixels = px(56.);
/// With more works than this one can search them.
const MANY: usize = 8;

/// A button of the player.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Press {
    Pause,
    Resume,
    Stop,
    Previous,
    Next,
    /// To this second.
    Seek(f64),
}

/// Carries out what was pressed or chosen.
pub type Act<T> = Rc<dyn Fn(T, &mut Window, &mut App)>;

/// What plays.
pub struct Playback {
    pub name: String,
    pub playing: bool,
    /// It is still being read.
    pub loading: bool,
    pub time: f64,
    pub length: f64,
    pub actors: u32,
    pub problem: Option<String>,
    /// There are works before and after it.
    pub has_others: bool,
}

impl Playback {
    /// `texts` is the group of the loader's words, `more` a line below the buttons.
    pub fn player(self, texts: &'static str, more: Option<AnyElement>, act: Act<Press>, tokens: &Tokens) -> Div {
        let button = |id: &'static str, symbol: Lucide, press: Press| {
            let act = act.clone();
            IconButton::new(id, symbol, t!(format!("{texts}.{id}"))).size(BUTTON).on_click(move |_, window, cx| act(press, window, cx))
        };
        let main = match self.playing {
            true => button("pause", Lucide::Pause, Press::Pause),
            false => button("resume", Lucide::Play, Press::Resume),
        };
        let length = self.length.max(0.1);
        let seek = act.clone();
        let place = Slider::new("motion-place", self.time.clamp(0., length))
            .range(0., length)
            .step(0.1)
            .format(move |value| format!("{} / {}", clock(value), clock(length)))
            .disabled(self.loading)
            .on_commit(move |value: &f64, window, cx| seek(Press::Seek(*value), window, cx));
        div()
            .py(px(10.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(text::LARGE)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.name),
                    )
                    .when(self.loading, |row| row.child(Spinner::new().color(tokens.accent_text)))
                    .when(self.actors > 1, |row| row.child(Badge::new(t!(format!("{texts}.actors"), count = self.actors)))),
            )
            .child(place)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .child(button("previous", Lucide::SkipBack, Press::Previous).disabled(!self.has_others))
                    .child(main.filled().size(px(44.)).disabled(self.loading))
                    .child(button("next", Lucide::SkipForward, Press::Next).disabled(!self.has_others))
                    .child(button("stop", Lucide::Square, Press::Stop)),
            )
            .children(more)
            .children(self.problem.map(|problem| Notice::new(Tone::Warning, problem)))
    }
}

/// The works with a way to their folder.
pub struct Works<'a> {
    pub sets: &'a [MotionSet],
    /// The one that plays.
    pub current: Option<u32>,
    /// The game can play them now.
    pub live: bool,
    pub query: SharedString,
    pub texts: &'static str,
    pub search: String,
    /// What stands beside the title.
    pub actions: Vec<AnyElement>,
    pub on_search: Act<SharedString>,
    /// Plays the work at this place of `sets`.
    pub on_play: Act<usize>,
}

impl Works<'_> {
    fn work(&self, place: usize, set: &MotionSet, tokens: &Tokens) -> impl IntoElement + use<> {
        let is_on = self.current == Some(set.index);
        let (note, color) = match &set.error {
            Some(error) => (error.clone(), tokens.warning),
            None => (facts(set, self.texts), tokens.fg2),
        };
        let can = self.live && set.error.is_none();
        let play = self.on_play.clone();
        div()
            .id(("work", place))
            .min_h(ROW)
            .pl(px(12.))
            .pr(px(10.))
            .flex()
            .items_center()
            .gap(px(10.))
            .rounded(radius::CARD)
            .bg(if is_on { tokens.accent_soft2 } else { tokens.control })
            .when(can, |row| {
                row.cursor_pointer()
                    .hover(|style| style.bg(tokens.control_hover))
                    .on_click(move |_, window, cx| play(place, window, cx))
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().when(is_on, |name| name.font_weight(FontWeight::SEMIBOLD)).child(set.name.clone()))
                    .when(!note.is_empty(), |words| {
                        words.child(div().truncate().text_size(text::SMALL).text_color(color).child(note))
                    }),
            )
            .when(can, |row| {
                let color = if is_on { tokens.accent_text } else { tokens.fg2 };
                row.child(icon(if is_on { Lucide::Music } else { Lucide::Play }, px(18.), color))
            })
    }

    pub fn list(mut self, tokens: &Tokens) -> AnyElement {
        let text = |key: &str| t!(format!("{}.{key}", self.texts));
        let actions = div().flex().items_center().gap(px(2.)).children(std::mem::take(&mut self.actions));
        if self.sets.is_empty() {
            return EmptyState::new(Lucide::Music, text("none")).detail(text("noneHint")).action(actions).into_any_element();
        }
        let query = self.query.trim().to_lowercase();
        let shown = self.sets.iter().enumerate().filter(|(_, set)| query.is_empty() || set.name.to_lowercase().contains(&query));
        let rows: Vec<_> = shown.map(|(place, set)| self.work(place, set, tokens)).collect();
        let on_search = self.on_search.clone();
        let search = (self.sets.len() > MANY).then(|| {
            SearchField::new("work-search", self.query.clone())
                .placeholder(self.search.clone())
                .on_change(move |query: &SharedString, window, cx| on_search(query.clone(), window, cx))
        });
        let title = div().flex_1().text_size(text::LARGE).font_weight(FontWeight::SEMIBOLD).child(text("works"));
        div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(div().flex().items_center().child(title).child(actions))
            .children(search)
            .when(rows.is_empty(), |list| list.child(EmptyState::new(Lucide::SearchX, t!("common.status.noResults"))))
            .children(rows)
            .into_any_element()
    }
}
