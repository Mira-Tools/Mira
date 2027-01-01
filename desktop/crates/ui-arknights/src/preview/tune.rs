//! How a moving model is played and looked at: animation, time, speed, skin, ground, bones.

use qaqr_core::{games::arknights::view::tree::Shown, task};
use qaqr_ui::{choice_strip::ChoiceStrip, prelude::*};

use super::{Model, Playing, Prepared, Previewer, Timing, clock::SPEEDS, load::Stage};

/// What lies behind a picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Ground {
    #[default]
    Page,
    Dark,
    Light,
    Green,
}

impl Ground {
    pub const ALL: [Self; 4] = [Self::Page, Self::Dark, Self::Light, Self::Green];

    pub fn color(self) -> Option<[u8; 3]> {
        match self {
            Self::Page => None,
            Self::Dark => Some([24, 24, 28]),
            Self::Light => Some([242, 242, 245]),
            Self::Green => Some([0, 177, 64]),
        }
    }

    pub fn label(self) -> String {
        t!(match self {
            Self::Page => "desktop.arkPreview.ground.page",
            Self::Dark => "desktop.arkPreview.ground.dark",
            Self::Light => "desktop.arkPreview.ground.light",
            Self::Green => "desktop.arkPreview.ground.green",
        })
    }
}

fn clock(seconds: f64) -> String {
    let hundredths = (seconds.max(0.) * 100.).floor() as u64;
    format!("{:02}:{:02}.{:02}", hundredths / 6000, hundredths / 100 % 60, hundredths % 100)
}

fn speed_label(speed: f64) -> String {
    format!("{speed}×")
}

impl Previewer {
    pub(super) fn model(&self) -> Option<&Model> {
        let Shown::Item(item) = self.selected else { return None };
        match &self.kept.iter().find(|kept| kept.item == item)?.stage {
            Stage::Model(model) => Some(model),
            _ => None,
        }
    }

    pub(super) fn model_mut(&mut self) -> Option<&mut Model> {
        let Shown::Item(item) = self.selected else { return None };
        match &mut self.kept(item)?.stage {
            Stage::Model(model) => Some(model),
            _ => None,
        }
    }

    /// The animation a tap on the model plays, and the one that goes on afterwards.
    fn answer_to_tap(&self) -> Option<(String, String)> {
        let player = self.model()?.player();
        let named = |wanted: &str| {
            let found = player.animations().iter().find(|own| own.name.eq_ignore_ascii_case(wanted) && own.duration > 0.);
            found.map(|own| own.name.clone())
        };
        let answer = named("Interact").or_else(|| named("Special"))?;
        let shown = player.animation().map(|own| own.name.clone()).filter(|name| *name != answer);
        let rest = shown.or_else(|| ["Idle", "Relax", "Default"].iter().find_map(|name| named(name)))?;
        (rest != answer).then_some((answer, rest))
    }

    pub(super) fn tap(&mut self, cx: &mut Context<Self>) {
        if let Some((answer, rest)) = self.answer_to_tap() {
            self.options.clock.clone().choose_once(answer, rest, cx);
        }
    }

    /// Whether the picture changes by itself now.
    pub(super) fn is_moving(&self) -> bool {
        let plays = self.options.clock.read().playing == Playing::Yes;
        plays && self.model().is_some_and(|model| model.has_time() || model.player().is_mixing())
    }

    /// Draws the time again in a moment. The model moves without this.
    pub(super) fn tick(&mut self, cx: &mut Context<Self>) {
        const PACE: std::time::Duration = std::time::Duration::from_millis(40);
        self.ticking = self.is_moving().then(|| {
            cx.spawn(async |this, cx| {
                cx.background_executor().timer(PACE).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
        });
    }

    fn change_skin(&mut self, skin: SharedString, cx: &mut Context<Self>) {
        let (Some(model), Shown::Item(item)) = (self.model(), self.shown()) else { return };
        let files = model.files.clone();
        let bundle = model.sheets.first().map(|sheet| sheet.bundle.clone()).unwrap_or_default();
        self.dressing = Some(cx.spawn(async move |this, cx| {
            let read = task::attempt(move || Prepared::dressed(files, &bundle, Some(&skin))).await;
            let _ = this.update(cx, |this, cx| {
                let prepared = match read {
                    Ok(prepared) => prepared,
                    Err(error) => return log::warn!("a skin of a model: {error:#}"),
                };
                let timing = Timing::Shared(this.options.clock.clone(), cx.entity_id());
                let Some(Stage::Model(model)) = this.kept(item).map(|kept| &mut kept.stage) else { return };
                let mut dressed = Model::new(prepared, model.borrowed, timing);
                dressed.go_on_from(model);
                **model = dressed;
                this.sharpen(cx);
                cx.notify();
            });
        }));
    }

    /// Everything that has no button of its own.
    fn tuning(&self, cx: &mut Context<Self>) -> Menu {
        let Some(model) = self.model() else { return Menu::new() };
        let (speed, repeats) = {
            let clock = self.options.clock.read();
            (clock.speed, clock.repeats)
        };
        let (bones, skins, worn) = (model.has_bones(), model.skins.clone(), model.player().model().skin());
        let (has_time, has_skins, ground) = (model.has_time(), model.skins.len() > 1, self.ground);
        let speeds = view_menu(cx, move |_: &mut Self, _, cx| {
            Menu::new().items(SPEEDS.into_iter().map(|own| {
                MenuItem::choice(speed_label(own), own == speed).on_click(cx.listener(move |this, _, _, cx| {
                    this.options.clock.clone().set_speed(own, cx);
                }))
            }))
        });
        let skins = view_menu(cx, move |_: &mut Self, _, cx| {
            Menu::new().items(skins.iter().enumerate().map(|(at, name)| {
                let own = name.clone();
                MenuItem::choice(name.clone(), worn == Some(at))
                    .on_click(cx.listener(move |this, _, _, cx| this.change_skin(own.clone(), cx)))
            }))
        });
        let grounds = view_menu(cx, move |_: &mut Self, _, cx| {
            Menu::new().items(Ground::ALL.into_iter().map(|own| {
                MenuItem::choice(own.label(), own == ground).on_click(cx.listener(move |this, _, _, cx| {
                    this.ground = own;
                    cx.notify();
                }))
            }))
        });
        let mut menu = Menu::new();
        if has_time {
            let step = |label: &str, icon, frames: f64| {
                let to = cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| this.options.clock.clone().step(frames, cx));
                MenuItem::new(t!(label)).icon(icon).keep_open().on_click(to)
            };
            let (back, forward) =
                (step("desktop.arkPreview.stepBack", Lucide::StepBack, -1.), step("desktop.arkPreview.stepForward", Lucide::StepForward, 1.));
            menu = menu
                .item(MenuItem::new(t!("desktop.arkPreview.speed")).icon(Lucide::Gauge).trailing(speed_label(speed)).submenu(speeds))
                .item(back)
                .item(forward)
                .item(MenuItem::check(t!("desktop.arkPreview.repeat"), repeats).on_click(cx.listener(move |this, _, _, cx| {
                    this.options.clock.clone().set_repeats(!repeats, cx);
                })))
                .separator();
        }
        if has_skins {
            menu = menu.item(MenuItem::new(t!("desktop.arkPreview.skin")).icon(Lucide::Shirt).submenu(skins));
        }
        menu.item(
            MenuItem::new(t!("desktop.arkPreview.ground.title")).icon(Lucide::PaintBucket).trailing(ground.label()).submenu(grounds),
        )
        .item(MenuItem::check(t!("desktop.arkPreview.bones"), bones).on_click(cx.listener(move |this, _, _, cx| {
            if let Some(model) = this.model_mut() {
                model.set_bones(!bones);
            }
            cx.notify();
        })))
        .item(MenuItem::check(t!("desktop.arkPreview.slots"), self.inspecting).on_click(cx.listener(|this, _, _, cx| {
            this.inspecting = !this.inspecting;
            cx.notify();
        })))
    }

    /// Animations above, and below them the time.
    pub(super) fn playback(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let tokens = cx.tokens().clone();
        let playing = self.options.clock.read().playing == Playing::Yes;
        let Some(model) = self.model() else { return div().into_any_element() };
        let names = model.animation_names.clone();
        let (chosen, time, duration, events) = {
            let player = model.player();
            let shown = player.animation();
            let chosen = shown.and_then(|shown| player.animations().iter().position(|other| other.name == shown.name));
            let events: Vec<f64> = shown.iter().flat_map(|shown| shown.events.iter().map(|(time, _)| *time)).collect();
            (chosen, player.time(), player.duration(), events)
        };
        let mut remarks = Vec::new();
        if model.borrowed {
            remarks.push(t!("arknights.preview.borrowed"));
        }
        if model.missing() > 0 {
            remarks.push(t!("arknights.preview.missingRegions", count = model.missing()));
        }
        let remarks = (!remarks.is_empty()).then(|| {
            div()
                .id("remarks")
                .size(px(28.))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .child(icon(Lucide::Info, px(16.), tokens.fg3))
                .tooltip(qaqr_ui::label::tooltip(remarks.join("\n")))
        });
        let (symbol, label) = if playing {
            (Lucide::Pause, t!("arknights.preview.pause"))
        } else {
            (Lucide::Play, t!("arknights.preview.play"))
        };
        let play = IconButton::new("play", symbol, label)
            .small()
            .on_click(cx.listener(|this, _, _, cx| this.options.clock.clone().toggle(cx)));
        let slider = Slider::new("time", time).range(0., duration.max(0.01)).step(0.01).plain().marks(events).on_change(
            cx.listener(|this, seconds: &f64, _, cx| this.options.clock.clone().seek(*seconds, cx)),
        );
        let elapsed = div()
            .flex_none()
            .text_size(text::TINY)
            .font_family(theme::FONT_MONO)
            .text_color(tokens.fg3)
            .child(format!("{} / {}", clock(time), clock(duration)));
        let tuning = IconButton::new("tune", Lucide::SlidersHorizontal, t!("desktop.arkPreview.tune"))
            .small()
            .align_end()
            .menu(view_menu(cx, |this: &mut Self, _, cx| this.tuning(cx)));
        div()
            .size_full()
            .flex()
            .flex_col()
            .justify_end()
            .gap(px(6.))
            .child(
                ChoiceStrip::new("animations", chosen.unwrap_or_default())
                    .label(t!("arknights.preview.animation"))
                    .choices(names.iter().cloned())
                    .on_change(cx.listener(move |this, index: &usize, _, cx| {
                        this.options.clock.clone().choose(names[*index].to_string(), cx);
                    })),
            )
            .child(
                div()
                    .h(px(30.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .when(duration > 0., |bar| {
                        bar.child(play).child(div().flex_1().min_w_0().child(slider)).child(elapsed)
                    })
                    .when(duration <= 0., |bar| bar.justify_end())
                    .children(remarks)
                    .child(tuning),
            )
            .into_any_element()
    }
}
