//! The clips of two versions next to each other. Each side of a line plays where it is, so that
//! one is heard right after the other.

use std::rc::Rc;

use qaqr_core::{
    api::arknights_preview::{ComparedSound, Comparison},
    error::Result,
    task,
};
use qaqr_ui::{label::tooltip, prelude::*};

use super::Compare;
use crate::{
    preview::stop_sounds,
    sound::{Player, Sound, set_volume, volume},
};

const LINE: Pixels = px(46.);
const LENGTH: Pixels = px(54.);

/// A clip by the name the game uses, with its length on each side that has it.
struct Row {
    name: String,
    title: SharedString,
    lengths: [Option<f64>; 2],
}

pub(super) struct Sounds {
    rows: Rc<Vec<Row>>,
    list: VirtualState,
    /// The line and the side that play or are about to.
    chosen: Option<(usize, usize)>,
    loading: Option<Task<()>>,
    player: Option<Player>,
    error: Option<SharedString>,
}

fn clock(seconds: f64) -> String {
    format!("{}:{:04.1}", seconds.max(0.) as u64 / 60, seconds.max(0.) % 60.)
}

/// Reads the clips of both versions on a worker. Nothing when neither has any.
pub(super) fn read(comparison: &Comparison, versions: [usize; 2]) -> Result<Option<[Vec<ComparedSound>; 2]>> {
    let found = [comparison.sounds(versions[0])?, comparison.sounds(versions[1])?];
    Ok(found.iter().any(|own| !own.is_empty()).then_some(found))
}

impl Sounds {
    pub fn new([left, right]: [Vec<ComparedSound>; 2], cx: &mut App) -> Self {
        let row = |own: &ComparedSound, lengths| Row {
            name: own.name.clone(),
            title: if own.title.is_empty() { own.name.clone().into() } else { format!("{} · {}", own.title, own.name).into() },
            lengths,
        };
        let mut rows: Vec<Row> = left
            .iter()
            .map(|own| row(own, [Some(own.length), right.iter().find(|other| other.name == own.name).map(|other| other.length)]))
            .collect();
        rows.extend(right.iter().filter(|own| !left.iter().any(|other| other.name == own.name)).map(|own| row(own, [None, Some(own.length)])));
        Self { rows: Rc::new(rows), list: VirtualState::new(cx), chosen: None, loading: None, player: None, error: None }
    }

    fn stop(&mut self) {
        (self.chosen, self.loading, self.player) = (None, None, None);
    }
}

impl Compare {
    fn play_sound(&mut self, line: usize, side: usize, cx: &mut Context<Self>) {
        let (Some(comparison), Some(sounds)) = (self.comparison.clone(), &mut self.sounds) else { return };
        if sounds.chosen == Some((line, side)) {
            match &sounds.player {
                Some(player) if !player.has_ended() => player.set_paused(!player.is_paused()),
                _ => sounds.stop(),
            }
            return cx.notify();
        }
        sounds.stop();
        sounds.error = None;
        let Some(name) = sounds.rows.get(line).map(|row| row.name.clone()) else { return };
        let version = self.versions[side];
        sounds.chosen = Some((line, side));
        sounds.loading = Some(cx.spawn(async move |this, cx| {
            let sound = task::attempt(move || Sound::load(&[comparison.load_sound(version, &name)?])).await;
            let _ = this.update(cx, |this, cx| {
                let Some(sounds) = &mut this.sounds else { return };
                sounds.loading = None;
                match sound.and_then(Player::start) {
                    Ok(player) => sounds.player = Some(player),
                    Err(error) => {
                        sounds.chosen = None;
                        sounds.error = Some(error.to_string().into());
                    }
                }
                cx.notify();
            });
        }));
        cx.defer(stop_sounds);
        cx.notify();
    }

    /// All clips, with a button for each side.
    pub(super) fn sound_table(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tokens = cx.tokens().clone();
        let sounds = self.sounds.as_mut()?;
        if sounds.player.as_ref().is_some_and(Player::has_ended) {
            sounds.stop();
        }
        if sounds.player.as_ref().is_some_and(|player| !player.is_paused()) {
            window.request_animation_frame();
        }
        let (count, list) = (sounds.rows.len(), sounds.list.clone());
        let error = sounds.error.clone();
        let lines = cx.processor(|this: &mut Self, line: usize, _: &mut Window, cx: &mut Context<Self>| this.sound_row(line, cx));
        let loud = Slider::new("volume", f64::from(volume()))
            .range(0., 1.)
            .step(0.01)
            .plain()
            .on_change(cx.listener(|_, value: &f64, _, cx| {
                set_volume(*value as f32, false);
                cx.notify();
            }))
            .on_commit(cx.listener(|_, value: &f64, _, _| set_volume(*value as f32, true)));
        let head = div()
            .h(px(44.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(10.))
            .text_color(tokens.fg3)
            .child(div().flex_1().child(t!("desktop.arkPreview.compare.clips", count = count)))
            .children(error.map(|error| div().truncate().text_color(tokens.danger).child(error)))
            .child(icon(Lucide::Volume2, px(16.), tokens.fg3))
            .child(div().id("loud").w(px(140.)).child(loud).tooltip(tooltip(t!("desktop.arkPreview.volume"))));
        let table = VirtualList::new("clips", &list, count, lines).item_height(LINE);
        Some(
            div()
                .size_full()
                .flex()
                .justify_center()
                .child(
                    div()
                        .w_full()
                        .max_w(px(860.))
                        .h_full()
                        .px(px(16.))
                        .flex()
                        .flex_col()
                        .child(head)
                        .child(div().flex_1().min_h_0().child(table)),
                )
                .into_any_element(),
        )
    }

    fn sound_row(&mut self, line: usize, cx: &mut Context<Self>) -> AnyElement {
        let tokens = cx.tokens().clone();
        let Some(sounds) = &self.sounds else { return div().into_any_element() };
        let Some(row) = sounds.rows.get(line) else { return div().into_any_element() };
        let side = |side: usize| {
            let chosen = sounds.chosen == Some((line, side));
            let player = sounds.player.as_ref().filter(|_| chosen);
            let is_playing = player.is_some_and(|player| !player.is_paused());
            let (symbol, label) = if is_playing {
                (Lucide::Pause, t!("arknights.preview.pause"))
            } else {
                (Lucide::Play, t!("arknights.preview.play"))
            };
            let time = match (player, row.lengths[side]) {
                (Some(player), _) => clock(player.position()),
                (None, Some(length)) => clock(length),
                (None, None) => "—".to_owned(),
            };
            let button = IconButton::new(("play", side), symbol, label)
                .size(px(30.))
                .filled()
                .active(chosen)
                .loading(chosen && sounds.loading.is_some())
                .disabled(row.lengths[side].is_none())
                .on_click(cx.listener(move |this, _, _, cx| this.play_sound(line, side, cx)));
            let time = div().w(LENGTH).text_size(text::SMALL).font_family(theme::FONT_MONO).text_color(tokens.fg3).child(time);
            div().flex().flex_none().items_center().gap(px(6.)).child(if side == 0 { "A" } else { "B" }).child(button).child(time)
        };
        div()
            .id(("clip", line))
            .h(LINE)
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(14.))
            .rounded(radius::CONTROL)
            .map(|own| {
                let chosen = sounds.chosen.is_some_and(|(own, _)| own == line);
                if chosen { own.bg(tokens.accent_soft) } else { own.hover(|own| own.bg(tokens.hover)) }
            })
            .child(div().flex_1().min_w_0().truncate().child(row.title.clone()))
            .child(side(0))
            .child(side(1))
            .into_any_element()
    }
}
