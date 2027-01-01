//! How the comparison looks: the two versions above, the pictures, what they show below.

use qaqr_core::{
    api::arknights_preview::{ComparedItem, FileDifference, Plate, Role},
    games::arknights::view::spine::facts::{ModelDifference, PictureDifference, PictureFacts},
};
use qaqr_ui::{
    choice_strip::ChoiceStrip,
    gpu::versus::{Versus, VersusMode, versus_view},
    label::tooltip,
    prelude::*,
    viewer::FullWindow,
};

use super::{Compare, Details, load};
use crate::preview::Playing;

fn item_title(item: &ComparedItem) -> String {
    match (item.plate, item.role) {
        (Some(Plate::Main), _) => format!("{} · {}", t!("arknights.visual.mainPlate"), item.name),
        (Some(Plate::Companion), _) => format!("{} · {}", t!("arknights.visual.companion"), item.name),
        (_, Some(role @ (Role::Front | Role::Back | Role::Build))) => {
            t!(&format!("arknights.parts.diffRole.{}", role.as_str()))
        }
        _ => item.name.clone(),
    }
}

/// 「A」 or 「B」, in the colour of its side.
fn letter(side: usize, tokens: &Tokens) -> Div {
    let color = if side == 0 { tokens.accent_text } else { tokens.info };
    div()
        .size(px(24.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(radius::CHIP)
        .bg(color.opacity(0.14))
        .text_color(color)
        .font_weight(FontWeight::SEMIBOLD)
        .child(if side == 0 { "A" } else { "B" })
}

impl Compare {
    /// The version of a side, to choose another one.
    fn version(&self, side: usize, cx: &mut Context<Self>) -> AnyElement {
        let tokens = cx.tokens().clone();
        let Some(comparison) = &self.comparison else { return div().flex_1().into_any_element() };
        let info = comparison.info();
        let titles: Vec<SharedString> = info.titles.iter().map(|title| title.clone().into()).collect();
        let chosen = self.versions[side];
        let title = titles.get(chosen).cloned().unwrap_or_default();
        let line = div().flex_1().min_w_0().flex().items_center().gap(px(8.)).child(letter(side, &tokens));
        if let Some(sizes) = &info.review {
            let which = t!(if side == 0 { "arknights.visual.existing" } else { "arknights.visual.incoming" });
            let sizes: Vec<_> = sizes.iter().map(|pair| format!("{}×{}", pair[side][0], pair[side][1])).collect();
            let name = div().truncate().font_weight(FontWeight::SEMIBOLD).child(format!("{which} · {title}"));
            let sizes = div().truncate().text_size(text::SMALL).text_color(tokens.fg3).child(sizes.join(" + "));
            return line.child(div().min_w_0().child(name).child(sizes)).into_any_element();
        }
        if info.quality {
            // Side by side each picture has its name above it.
            let beside = self.mode == VersusMode::SideBySide;
            let name = div().truncate().font_weight(FontWeight::SEMIBOLD).child(title);
            return if beside { div().flex_1().into_any_element() } else { line.child(name).into_any_element() };
        }
        let menu = view_menu(cx, move |_, _, cx| {
            Menu::new().items(titles.iter().enumerate().map(|(index, title)| {
                MenuItem::choice(title.clone(), index == chosen)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_version(side, index, cx)))
            }))
        });
        line.child(Button::new(("version", side), title).menu(menu)).into_any_element()
    }

    fn header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let tokens = cx.tokens().clone();
        let info = self.comparison.as_ref().map(|comparison| comparison.info());
        let beside = self.mode == VersusMode::SideBySide;
        let can_swap = info.is_some_and(|info| !(info.quality && beside) && info.review.is_none());
        let title = div()
            .max_w(px(300.))
            .flex_none()
            .truncate()
            .pr(px(8.))
            .font_family(theme::FONT_DISPLAY)
            .text_size(text::LARGE)
            .font_weight(FontWeight::SEMIBOLD)
            .child(self.title.clone());
        let swap = can_swap.then(|| {
            IconButton::new("swap", Lucide::ArrowLeftRight, t!("arknights.visual.swap"))
                .on_click(cx.listener(|this, _, _, cx| this.swap(cx)))
        });
        div()
            .h(px(60.))
            .flex_none()
            .px(px(16.))
            .flex()
            .items_center()
            .gap(px(12.))
            .border_b_1()
            .border_color(tokens.line)
            .child(title)
            .child(self.version(0, cx))
            .children(swap)
            .child(self.version(1, cx))
            .child(
                IconButton::new("close", Lucide::X, t!("common.actions.close"))
                    .on_click(|_, window, cx| window.defer(cx, |window, cx| FullWindow::close(window, cx))),
            )
    }

    /// The slider of the mode: how much of the second side, or how sensitive.
    fn slider(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tokens = cx.tokens().clone();
        let line = div().flex().items_center().gap(px(8.)).text_color(tokens.fg3);
        let slider = |slider: Slider| div().w(px(190.)).child(slider);
        Some(match self.mode {
            VersusMode::SideBySide => return None,
            VersusMode::Mixed | VersusMode::Divided => {
                let amount = Slider::new("amount", f64::from(self.amount)).range(0., 1.).step(0.005).plain().on_change(
                    cx.listener(|this, amount: &f64, _, cx| {
                        this.amount = *amount as f32;
                        cx.notify();
                    }),
                );
                line.child("A").child(slider(amount)).child("B").into_any_element()
            }
            VersusMode::Difference => {
                let gain = Slider::new("gain", f64::from(self.gain))
                    .range(1., 32.)
                    .step(1.)
                    .format(|gain| format!("{gain:.0}×"))
                    .on_change(cx.listener(|this, gain: &f64, _, cx| {
                        this.gain = *gain as f32;
                        cx.notify();
                    }));
                line.child(t!("arknights.visual.sensitivity")).child(slider(gain)).into_any_element()
            }
        })
    }

    fn tools(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let modes = Segmented::new("mode", self.mode)
            .option(VersusMode::SideBySide, t!("arknights.visual.side"))
            .option(VersusMode::Mixed, t!("arknights.visual.overlay"))
            .option(VersusMode::Divided, t!("arknights.visual.wipe"))
            .option(VersusMode::Difference, t!("arknights.visual.difference"))
            .on_change(cx.listener(|this, mode: &VersusMode, _, cx| {
                this.mode = *mode;
                cx.notify();
            }));
        let files = (self.has_files() || self.models.is_some()).then(|| {
            Button::new("files", t!("arknights.visual.files"))
                .ghost()
                .icon(Lucide::FileSearch)
                .selected(self.details.is_some())
                .on_click(cx.listener(|this, _, _, cx| this.inspect(cx)))
        });
        let place = self.numbers.as_ref().and_then(|numbers| numbers.differences.first().copied().flatten()?.place);
        let place = place.filter(|_| self.models.is_none()).map(|_| {
            Button::new("largest", t!("desktop.arkPreview.compare.largest"))
                .ghost()
                .icon(Lucide::Crosshair)
                .on_click(cx.listener(|this, _, _, cx| this.go_to_difference(cx)))
        });
        let paper = (self.mode != VersusMode::Difference).then(|| {
            IconButton::new("paper", Lucide::Contrast, t!("arknights.visual.paper")).active(self.other_paper).on_click(
                cx.listener(|this, _, _, cx| {
                    this.other_paper = !this.other_paper;
                    cx.notify();
                }),
            )
        });
        div()
            .h(px(54.))
            .flex_none()
            .px(px(16.))
            .flex()
            .items_center()
            .gap(px(10.))
            .child(modes)
            .children(self.slider(cx))
            .child(div().flex_1())
            .children(place)
            .children(files)
            .children(paper)
            .child(
                Button::new("reset", format!("{:.0} %", self.zoom * 100.))
                    .ghost()
                    .icon(Lucide::Scan)
                    .tooltip(t!("arknights.visual.reset"))
                    .on_click(cx.listener(|this, _, _, cx| this.reset(cx))),
            )
    }

    fn stage(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let tokens = cx.tokens().clone();
        self.tick(cx);
        let ground = div().size_full().relative().overflow_hidden().bg(tokens.sunken);
        let Some(sides) = &self.sides else {
            let waiting = || {
                let line = div().size_full().flex().items_center().justify_center().gap(px(10.)).text_color(tokens.fg3);
                line.child(Spinner::new()).child(t!("arknights.visual.loading")).into_any_element()
            };
            let failed = self.error.clone().map(|error| EmptyState::new(Lucide::ImageOff, error).into_any_element());
            return ground.child(failed.unwrap_or_else(waiting)).into_any_element();
        };
        // Dark edges show on light paper, light ones on dark paper.
        let light = self.other_paper == tokens.dark;
        let paper = if light { gpui_kit::hsla(0.7, 0.12, 0.93, 1.) } else { gpui_kit::hsla(0.67, 0.13, 0.14, 1.) };
        let (shown, moving, view) = (self.pair(), self.is_playing(), cx.entity_id());
        let sides: Vec<&load::Side> = shown.iter().filter_map(|at| sides.get(*at)).collect();
        let mut all_there = true;
        for side in &sides {
            side.refresh();
            all_there &= side.sprites().wait(view);
        }
        let versus = Versus {
            sides: sides.iter().map(|side| side.sprites()).collect(),
            views: sides.iter().map(|side| side.view(self.zoom, self.offset, moving)).collect(),
            mode: self.mode,
            amount: self.amount,
            gain: self.gain,
            paper,
        };
        let line = match self.mode {
            VersusMode::SideBySide => vec![dividing_line(0.5, false, &tokens).into_any_element()],
            VersusMode::Divided => vec![dividing_line(self.amount, true, &tokens).into_any_element()],
            _ => Vec::new(),
        };
        let names = self.captions(shown, cx);
        let measured = cx.weak_entity();
        let measure = canvas(
            move |bounds, _, cx| {
                let _ = measured.update(cx, |this, _| this.area = bounds);
            },
            |_, (), _, _| {},
        );
        ground
            .id("stage")
            .cursor(if self.drag.is_some() { CursorStyle::ClosedHand } else { CursorStyle::OpenHand })
            .child(versus_view(versus))
            .child(measure.absolute().inset_0())
            .children(line)
            .children(names)
            .children((!all_there).then(|| {
                div().absolute().inset_0().flex().items_center().justify_center().child(Spinner::new())
            }))
            .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                let way = f32::from(event.delta.pixel_delta(px(33.)).y);
                this.zoom_at((way * 0.0022).exp(), event.position, cx);
                cx.stop_propagation();
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_mouse_move(cx.listener(Self::drag))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, cx| this.release(cx)))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, cx| this.release(cx)))
            .children(self.differences(cx))
            .into_any_element()
    }

    /// What each side is and what it takes in the game, over its own column or in the corners.
    fn captions(&self, shown: [usize; 2], cx: &mut Context<Self>) -> Vec<AnyElement> {
        let tokens = cx.tokens().clone();
        let (Some(comparison), Some(sides)) = (&self.comparison, &self.sides) else { return Vec::new() };
        if !comparison.info().quality {
            return Vec::new();
        }
        let is_beside = self.mode == VersusMode::SideBySide;
        let caption = |(place, at): (usize, usize)| {
            let side = sides.get(at)?;
            let title = comparison.info().titles.get(side.version)?.clone();
            let facts = self.numbers.as_ref().and_then(|numbers| numbers.facts.get(at)).map(|facts| facts_line(facts));
            let loss = self.numbers.as_ref().and_then(|numbers| *numbers.losses.get(at)?);
            let loss = loss.filter(|loss| loss.is_finite()).map(|loss| t!("desktop.arkPreview.compare.psnr", value = format!("{loss:.1}")));
            let waiting = (side.waiting > 0).then(|| {
                div().flex().items_center().gap(px(6.)).child(Spinner::new()).child(t!("desktop.arkPreview.sharpening"))
            });
            let lines = div()
                .px(px(12.))
                .py(px(8.))
                .max_w_full()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(2.))
                .glass(&tokens, radius::CONTROL)
                .text_size(text::SMALL)
                .text_color(tokens.fg2)
                .child(div().text_color(tokens.fg).font_weight(FontWeight::SEMIBOLD).child(title))
                .children(facts.map(|facts| div().truncate().child(facts)))
                .children(loss)
                .children(waiting);
            let area = div().absolute().top(px(12.)).px(px(12.)).flex().child(lines);
            Some(if is_beside {
                area.left(relative(place as f32 / 2.)).w(relative(0.5)).justify_center()
            } else if place == 0 {
                area.left_0()
            } else {
                area.right_0()
            }.into_any_element())
        };
        shown.into_iter().enumerate().filter_map(caption).collect()
    }

    fn press(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.click_count == 2 {
            return self.reset(cx);
        }
        let line = self.area.left() + self.area.size.width * self.amount;
        let on_line = self.mode == VersusMode::Divided && (event.position.x - line).abs() < px(14.);
        self.drag = Some((event.position, on_line));
        cx.notify();
    }

    fn drag(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some((from, on_line)) = self.drag else { return };
        if on_line {
            self.amount = ((event.position.x - self.area.left()) / self.area.size.width).clamp(0., 1.);
        } else {
            self.offset += event.position - from;
        }
        self.drag = Some((event.position, on_line));
        cx.notify();
    }

    fn release(&mut self, cx: &mut Context<Self>) {
        if self.drag.take().is_some() {
            cx.notify();
        }
    }

    /// How the files of both versions differ, over the picture.
    fn differences(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tokens = cx.tokens().clone();
        let content = match self.details.as_ref()? {
            Details::Models => div().into_any_element(),
            Details::Reading => {
                div().flex().gap(px(8.)).child(Spinner::new()).child(t!("arknights.visual.loading")).into_any_element()
            }
            Details::Failed(error) => div().text_color(tokens.danger).child(error.clone()).into_any_element(),
            Details::Ready(found) => {
                let summary = if found.different > 0 {
                    t!("arknights.parts.changedFiles", total = found.files, changed = found.different)
                } else {
                    t!("arknights.parts.identicalPart")
                };
                let same =
                    found.same_plate.then(|| div().text_color(tokens.fg3).child(t!("arknights.parts.samePlate")));
                let changes = found.changes.iter().map(|change| difference(change, &tokens));
                div().flex().flex_col().gap(px(10.)).child(summary).children(same).children(changes).into_any_element()
            }
        };
        let head = div()
            .p(px(14.))
            .pb(px(8.))
            .flex()
            .items_center()
            .child(div().flex_1().font_weight(FontWeight::SEMIBOLD).child(t!("arknights.visual.files")))
            .child(
                IconButton::new("put away", Lucide::X, t!("common.actions.close"))
                    .small()
                    .on_click(cx.listener(|this, _, _, cx| this.inspect(cx))),
            );
        let models = self.models.as_ref().map(|found| model_lines(found, &tokens));
        let list = div().id("differences").min_h_0().overflow_y_scroll().px(px(14.)).pb(px(14.)).children(models).child(content);
        let plate = div().occlude().max_h_full().flex().flex_col().glass(&tokens, radius::CARD).child(head).child(list);
        Some(div().absolute().top(px(14.)).right(px(14.)).bottom(px(14.)).w(px(360.)).child(plate).into_any_element())
    }

    /// What each side shows, and the animation both play.
    fn footer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tokens = cx.tokens().clone();
        let (sides, lists) = (self.sides.as_ref()?, self.lists.as_ref()?);
        let mut pickers = Vec::new();
        // Every way of enlarging shows the same picture.
        let choosing = if self.is_quality() { 0..1 } else { 0..2 };
        for side in choosing.filter(|side| lists[*side].len() > 1) {
            let strip = ChoiceStrip::new(("item", side), self.items[side])
                .choices(lists[side].iter().map(item_title))
                .on_change(cx.listener(move |this, item: &usize, _, cx| this.pick(side, *item, cx)));
            let line = div().flex_1().min_w_0().flex().items_center().gap(px(8.)).child(letter(side, &tokens));
            pickers.push(line.child(div().min_w_0().child(strip)));
        }
        let names = load::common_animations(sides);
        let animations = (!names.is_empty()).then(|| {
            let chosen = names.iter().position(|name| *name == self.animation).unwrap_or(0);
            let strip = ChoiceStrip::new("animation", chosen).choices(names.clone());
            div().flex().child(strip.on_change(cx.listener(move |this, index: &usize, _, cx| {
                this.animation = names[*index].clone();
                this.animate(cx);
            })))
        });
        let faces = self.faces(cx);
        let numbers = self.numbers.as_ref().filter(|_| !self.is_quality());
        let sizes = numbers.map(|numbers| {
            let facts = numbers.facts.iter().zip(["A", "B"]).map(|(facts, name)| format!("{name} {}", facts_line(facts)));
            facts.chain(difference_line(&numbers.differences)).collect::<Vec<_>>().join("  ·  ")
        });
        let is_map = self.mode == VersusMode::Difference;
        let hint = t!(if is_map { "arknights.visual.heatHint" } else { "arknights.visual.hint" });
        let remarks = div()
            .flex()
            .justify_between()
            .text_size(text::SMALL)
            .text_color(tokens.fg3)
            .child(sizes.unwrap_or_default())
            .child(hint);
        Some(
            div()
                .flex_none()
                .px(px(16.))
                .py(px(10.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .when(!pickers.is_empty(), |bar| bar.child(div().flex().gap(px(16.)).children(pickers)))
                .children(faces)
                .children(animations)
                .children(self.time_bar(cx))
                .child(remarks)
                .into_any_element(),
        )
    }

    /// The figures and faces of a portrait, shown on both sides.
    fn faces(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let portraits: Vec<_> = self.sides.iter().flatten().filter_map(load::Side::portrait).collect();
        let first = portraits.first()?;
        let figures = portraits.iter().map(|portrait| portrait.figures.len()).min()?;
        let mut numbers: Vec<u32> = first.faces().iter().map(|face| face.number).collect();
        numbers.retain(|number| portraits.iter().all(|own| own.faces().iter().any(|face| face.number == *number)));
        if figures < 2 && numbers.is_empty() {
            return None;
        }
        let choices: Vec<Option<u32>> = std::iter::once(None).chain(numbers.into_iter().map(Some)).collect();
        let chosen = choices.iter().position(|face| *face == self.face).unwrap_or(0);
        let labels: Vec<String> =
            choices.iter().map(|face| face.map_or_else(|| t!("arknights.preview.noFace"), |number| number.to_string())).collect();
        let strip = ChoiceStrip::new("faces", chosen).label(t!("arknights.preview.faces")).choices(labels).on_change(
            cx.listener(move |this, index: &usize, _, cx| {
                let (variant, face) = (this.variant, choices.get(*index).copied().flatten());
                this.show_face(variant, face, cx);
            }),
        );
        let variants = (figures > 1).then(|| {
            ChoiceStrip::new("variants", self.variant)
                .label(t!("arknights.preview.variant"))
                .choices((1..=figures).map(|number| number.to_string()))
                .on_change(cx.listener(|this, index: &usize, _, cx| this.show_face(*index, None, cx)))
        });
        let variants = variants.map(|strip| div().flex_none().child(strip));
        Some(div().flex().gap(px(8.)).children(variants).child(div().min_w_0().child(strip)).into_any_element())
    }

    fn time_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tokens = cx.tokens().clone();
        let (phase, duration, playing) = (self.phase.borrow().at, self.phase.borrow().length, self.is_playing());
        if duration <= 0. {
            return None;
        }
        let (symbol, label) = if playing {
            (Lucide::Pause, t!("arknights.visual.pause"))
        } else {
            (Lucide::Play, t!("arknights.visual.play"))
        };
        let slider = Slider::new("phase", phase).range(0., 1.).step(0.001).plain().on_change(cx.listener(
            |this, phase: &f64, _, cx| {
                let mut own = this.phase.borrow_mut();
                (own.playing, own.at) = (Playing::No, *phase);
                drop(own);
                cx.notify();
            },
        ));
        let clock = div()
            .text_size(text::SMALL)
            .font_family(theme::FONT_MONO)
            .text_color(tokens.fg3)
            .child(format!("{:.2} / {duration:.2} s", phase * duration));
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(IconButton::new("play", symbol, label).on_click(cx.listener(|this, _, _, cx| {
                    this.phase.borrow_mut().toggle();
                    cx.notify();
                })))
                .child(div().flex_1().child(slider))
                .child(clock)
                .into_any_element(),
        )
    }

    /// The question of an import: keep the version or leave it out.
    fn question(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.comparison.as_ref()?.info().review.as_ref()?;
        let tokens = cx.tokens().clone();
        let waiting = self.answer.is_some();
        let skip = Button::new("skip", t!("arknights.visual.skip")).disabled(!waiting);
        let keep = Button::new("keep", t!("arknights.visual.keep")).primary().disabled(!waiting);
        Some(
            div()
                .flex_none()
                .px(px(16.))
                .py(px(12.))
                .flex()
                .items_center()
                .gap(px(10.))
                .border_t_1()
                .border_color(tokens.line)
                .child(div().flex_1().text_color(tokens.fg2).child(t!("arknights.visual.reviewHint")))
                .child(skip.on_click(cx.listener(|this, _, window, cx| this.decide(false, window, cx))))
                .child(keep.on_click(cx.listener(|this, _, window, cx| this.decide(true, window, cx))))
                .into_any_element(),
        )
    }
}

/// Size, format and memory of a picture in the game, or of all pages of a model.
fn facts_line(facts: &[PictureFacts]) -> String {
    let kilobytes = facts.iter().map(|own| own.bytes).sum::<u64>() as f64 / 1024.;
    let memory = if kilobytes < 1000. { format!("{kilobytes:.0} KB") } else { format!("{:.1} MB", kilobytes / 1024.) };
    let Some(first) = facts.first() else { return String::new() };
    let pages = if facts.len() > 1 { format!(" × {}", facts.len()) } else { String::new() };
    format!("{}×{}{pages} · {} · {memory}", first.size[0], first.size[1], first.format)
}

/// How much the pictures of two versions differ.
fn difference_line(found: &[Option<PictureDifference>]) -> Option<String> {
    let found: Vec<_> = found.iter().flatten().collect();
    let (changed, total) = (found.iter().map(|own| own.changed).sum::<u64>(), found.iter().map(|own| own.total).sum::<u64>());
    if total == 0 {
        return None;
    }
    if changed == 0 {
        return Some(t!("desktop.arkPreview.compare.same"));
    }
    let share = changed as f64 / total as f64 * 100.;
    let worst = found.iter().map(|own| own.psnr).fold(f64::INFINITY, f64::min);
    let share = if share < 0.1 { "< 0.1".to_owned() } else { format!("{share:.1}") };
    Some(t!("desktop.arkPreview.compare.changed", share = share, value = format!("{worst:.1}")))
}

/// What the second model lacks and has beside the first.
fn model_lines(found: &ModelDifference, tokens: &Tokens) -> impl IntoElement + use<> {
    let list = |names: &[String]| {
        const SHOWN: usize = 12;
        let mut names: Vec<String> = names.to_vec();
        let rest = names.len().saturating_sub(SHOWN);
        names.truncate(SHOWN);
        let text = names.join(&t!("common.listSeparator"));
        if rest > 0 { t!("desktop.arkPreview.compare.andMore", names = text, count = rest) } else { text }
    };
    let line = |label: &str, text: String, color: Hsla| {
        div()
            .pt(px(8.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .text_size(text::SMALL)
            .child(div().text_color(color).child(t!(label)))
            .child(div().text_color(tokens.fg2).child(text))
    };
    let mut lines = Vec::new();
    if !found.missing.is_empty() {
        lines.push(line("desktop.arkPreview.compare.missingAnimations", list(&found.missing), tokens.warning));
    }
    if !found.silent.is_empty() {
        let names: Vec<String> = found.silent.iter().map(|(animation, event)| format!("{animation}: {event}")).collect();
        lines.push(line("desktop.arkPreview.compare.missingEvents", list(&names), tokens.warning));
    }
    if !found.lengths.is_empty() {
        let names: Vec<String> = found.lengths.iter().map(|(name, a, b)| format!("{name} {a:.2} → {b:.2} s")).collect();
        lines.push(line("desktop.arkPreview.compare.lengths", list(&names), tokens.fg));
    }
    if !found.added.is_empty() {
        lines.push(line("desktop.arkPreview.compare.addedAnimations", list(&found.added), tokens.fg));
    }
    if !found.missing_bones.is_empty() {
        lines.push(line("desktop.arkPreview.compare.missingBones", list(&found.missing_bones), tokens.fg));
    }
    let counts = t!("desktop.arkPreview.compare.counts", bones = format!("{} → {}", found.bones[0], found.bones[1]), slots = format!("{} → {}", found.slots[0], found.slots[1]));
    let same = found.is_empty().then(|| t!("desktop.arkPreview.compare.sameModel"));
    div()
        .pb(px(12.))
        .flex()
        .flex_col()
        .child(div().text_size(text::SMALL).text_color(tokens.fg3).child(counts))
        .children(same.map(|same| div().pt(px(6.)).child(same)))
        .children(lines)
}

/// The line between both sides. One that can be dragged has a handle.
fn dividing_line(at: f32, held: bool, tokens: &Tokens) -> impl IntoElement + use<> {
    let handle = held.then(|| {
        div()
            .absolute()
            .top(relative(0.5))
            .left(px(-15.))
            .mt(px(-16.))
            .size(px(32.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(tokens.accent)
            .shadow(tokens.shadow_card())
            .cursor(CursorStyle::ResizeLeftRight)
            .child(icon(Lucide::ChevronsLeftRight, px(16.), tokens.accent_fg))
    });
    div()
        .absolute()
        .top_0()
        .bottom_0()
        .left(relative(at))
        .w(px(2.))
        .ml(px(-1.))
        .bg(if held { tokens.accent } else { tokens.line_strong })
        .children(handle)
}

fn difference(change: &FileDifference, tokens: &Tokens) -> impl IntoElement + use<> {
    let sizes = change.sizes.map(|[before, after]| format!("{}×{} → {}×{}", before[0], before[1], after[0], after[1]));
    let changed =
        (change.changed > 0).then(|| t!("arknights.parts.changedPixels", count = change.changed, peak = change.peak));
    let place = change.at.map(|[x, y]| t!("arknights.parts.localEdit", x = x, y = y));
    let noise = change.noise.then(|| t!("arknights.parts.scattered"));
    let only = change
        .only
        .as_ref()
        .map(|side| format!("{} · {}", if side == "base" { "A" } else { "B" }, t!("arknights.visual.exclusive")));
    let name = SharedString::from(change.name.clone());
    div()
        .pt(px(10.))
        .border_t_1()
        .border_color(tokens.line)
        .flex()
        .flex_col()
        .gap(px(3.))
        .text_size(text::SMALL)
        .text_color(tokens.fg2)
        .child(div().id(name.clone()).truncate().text_color(tokens.fg).child(name.clone()).tooltip(tooltip(name)))
        .children([sizes, changed, place, noise, only].into_iter().flatten())
}

impl Render for Compare {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = cx.tokens().clone();
        let table = self.sound_table(window, cx);
        let is_heard = table.is_some();
        let stage = table.unwrap_or_else(|| self.stage(cx));
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(tokens.bg)
            .text_color(tokens.fg)
            .child(self.header(cx))
            .when(!is_heard, |page| page.child(self.tools(cx)))
            .child(div().flex_1().min_h_0().child(stage))
            .children(self.footer(cx))
            .children(self.question(cx))
    }
}
