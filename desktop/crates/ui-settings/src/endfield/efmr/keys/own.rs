//! The player's own keys for animations, buttons and sliders of Mods, and the sheet that gives one.

use std::sync::Arc;

use qaqr_core::{
    api::{
        efmr::{self, Bind, BindAction, BindChange, BindGroup, BindKind, BindTarget, recorded_bind},
        endfield::{KeySubject, Modifiers},
    },
    support::js,
    task,
    view::efmr_keys::{KeyList, bind_action_name, chord_name},
};
use qaqr_ui::{label::Key, prelude::*};

use super::{KeysPage, super::state::Efmr};
use crate::status::handler;

fn text(key: &str) -> String {
    t!(format!("desktop.efmr.binds.{key}"))
}

fn keys_of(chord: &Chord) -> Option<String> {
    recorded_bind(chord.code, Modifiers { ctrl: chord.ctrl, alt: chord.alt, shift: chord.shift, meta: chord.win })
}

fn change(efmr: &Entity<Efmr>, change: BindChange, cx: &mut App) {
    efmr.update(cx, |efmr, cx| efmr.write(move || efmr::set_bind(&change), |status, binds| status.binds = Some(binds), cx));
}

/// Whether the keys have something else of the player's, which the file cannot hold.
fn is_taken(efmr: &Entity<Efmr>, keys: &str, cx: &App) -> bool {
    let binds = efmr.read(cx).read(cx).and_then(|status| status.binds.as_ref());
    binds.is_some_and(|binds| binds.binds.iter().any(|bind| bind.chord == keys))
}

impl KeysPage {
    /// The keys of the player. Nothing for an EFMR without them.
    pub(super) fn own(&self, list: &Arc<KeyList>, rows: &[usize], cx: &mut Context<Self>) -> Option<SettingGroup> {
        let settings = self.efmr.read(cx).read(cx).and_then(|status| status.binds.clone())?;
        let group = SettingGroup::new(text("title")).description(text("summary"));
        if let Some(fault) = settings.fault {
            return Some(group.child(Efmr::broken(fault, cx)));
        }
        let efmr = self.efmr.clone();
        let group = group.action(
            Button::new("add-bind", text("add")).small().icon(Lucide::Plus).on_click(move |_, window, cx| open(efmr.clone(), window, cx)),
        );
        if rows.is_empty() {
            return Some(group.child(div().py(px(12.)).text_color(cx.tokens().fg3).child(text("none"))));
        }
        Some(group.children(rows.iter().map(|index| self.row(list, *index, cx)).collect::<Vec<_>>()))
    }

    /// Takes other keys for the same, or none any more.
    pub(super) fn bind_editor(&self, subject: &KeySubject, cx: &mut Context<Self>) -> Option<AnyElement> {
        let KeySubject::Bind { place, bind, .. } = subject else { return None };
        let (own, from, removed) = (bind.chord.clone(), bind.chord.clone(), bind.chord.clone());
        let efmr = self.efmr.clone();
        let taken: Vec<String> = self.efmr.read(cx).read(cx).and_then(|status| status.binds.as_ref()).into_iter().flat_map(|binds| &binds.binds)
            .map(|bind| bind.chord.clone()).filter(|chord| *chord != own).collect();
        let capture = KeyCapture::new(("bind", *place), chord_name(&bind.chord))
            .accept(move |chord: &Chord| match keys_of(chord) {
                None => Err(text("invalid").into()),
                Some(keys) if taken.contains(&keys) => Err(text("taken").into()),
                Some(_) => Ok(()),
            })
            .on_change(move |chord: &Chord, _, cx| {
                if let Some(to) = keys_of(chord) {
                    change(&efmr, BindChange::Rekey { chord: from.clone(), to }, cx);
                }
            })
            .on_clear(handler(cx, move |page: &mut Self, _, cx| {
                change(&page.efmr, BindChange::Remove(removed.clone()), cx);
            }));
        Some(capture.into_any_element())
    }
}

/// Lists what the loaded Mods offer, to give one of it a key.
fn open(efmr: Entity<Efmr>, window: &mut Window, cx: &mut App) {
    let picker = cx.new(|cx| Picker::new(efmr, cx));
    Sheet::new(text("add")).subtitle(text("addHint")).body(picker).open(window, cx);
}

struct Picker {
    efmr: Entity<Efmr>,
    groups: Option<Result<Vec<BindGroup>, SharedString>>,
    query: SharedString,
    /// The Mod and the target that gets a key.
    chosen: Option<(usize, usize)>,
    action: BindAction,
}

/// A step a slider has about twenty of.
fn step(min: f64, max: f64) -> f64 {
    let rough = (max - min).abs() / 20.;
    let steps = [0.01, 0.02, 0.05, 0.1, 0.2, 0.5, 1., 2., 5., 10.];
    steps.into_iter().rev().find(|step| *step <= rough * 1.01).unwrap_or(steps[0])
}

impl Picker {
    fn new(efmr: Entity<Efmr>, cx: &mut Context<Self>) -> Self {
        cx.observe(&efmr, |_, _, cx| cx.notify()).detach();
        let mut this = Self { efmr, groups: None, query: SharedString::default(), chosen: None, action: BindAction::Toggle };
        this.read(cx);
        this
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        self.groups = None;
        self.chosen = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let groups = task::attempt(efmr::bind_targets).await;
            let _ = this.update(cx, |this, cx| {
                this.groups = Some(groups.map_err(|error| error.to_string().into()));
                cx.notify();
            });
        })
        .detach();
    }

    fn choose(&mut self, place: (usize, usize), target: &BindTarget, cx: &mut Context<Self>) {
        self.chosen = (self.chosen != Some(place)).then_some(place);
        self.action = match target.kind {
            BindKind::Animation => BindAction::Toggle,
            BindKind::Button { id, primary, .. } => BindAction::Button { id, secondary: !primary },
            BindKind::Slider { id, min, max } => BindAction::Slider { id, step: step(min, max) },
        };
        cx.notify();
    }

    /// What the key is going to do, and the key.
    fn editor(&self, target: &BindTarget, cx: &mut Context<Self>) -> Div {
        let set = |picker: &mut Self, action: &BindAction, _: &mut Window, cx: &mut Context<Self>| {
            picker.action = *action;
            cx.notify();
        };
        let choices = |actions: Vec<BindAction>, cx: &mut Context<Self>| {
            let first = Segmented::new("bind-action", self.action);
            actions.into_iter().fold(first, |choices, action| choices.option(action, bind_action_name(action))).on_change(cx.listener(set))
        };
        let how = match (target.kind, self.action) {
            (BindKind::Animation, _) => Some(choices(vec![BindAction::Toggle, BindAction::Play, BindAction::Stop], cx).into_any_element()),
            (BindKind::Button { id, primary: true, secondary: true }, _) => {
                let both = [false, true].map(|secondary| BindAction::Button { id, secondary });
                Some(choices(both.to_vec(), cx).into_any_element())
            }
            (BindKind::Slider { id, .. }, BindAction::Slider { step, .. }) => {
                let size = step.abs();
                let direction = Segmented::new("bind-direction", step > 0.)
                    .option(true, text("more"))
                    .option(false, text("less"))
                    .on_change(cx.listener(move |picker, more: &bool, _, cx| {
                        picker.action = BindAction::Slider { id, step: if *more { size } else { -size } };
                        cx.notify();
                    }));
                let amount = NumberField::new("bind-step", size).range(0.001, 1000.).step(size).on_commit(cx.listener(
                    move |picker, amount: &f64, _, cx| {
                        picker.action = BindAction::Slider { id, step: amount.copysign(step) };
                        cx.notify();
                    },
                ));
                Some(div().flex().items_center().gap(px(8.)).child(direction).child(amount).into_any_element())
            }
            _ => None,
        };
        let bind = Bind { chord: String::new(), source: target.source.clone(), section: target.section.clone(), action: self.action };
        let (efmr, checked) = (self.efmr.clone(), self.efmr.clone());
        let taken: Vec<String> = checked.read(cx).read(cx).and_then(|status| status.binds.as_ref()).into_iter().flat_map(|binds| &binds.binds)
            .map(|bind| bind.chord.clone()).collect();
        let picker = cx.weak_entity();
        let capture = KeyCapture::new("bind-keys", "")
            .placeholder(text("press"))
            .accept(move |chord: &Chord| match keys_of(chord) {
                None => Err(text("invalid").into()),
                Some(keys) if taken.contains(&keys) => Err(text("taken").into()),
                Some(_) => Ok(()),
            })
            .on_change(move |chord: &Chord, _, cx| {
                let Some(keys) = keys_of(chord).filter(|keys| !is_taken(&efmr, keys, cx)) else { return };
                change(&efmr, BindChange::Add(Bind { chord: keys, ..bind.clone() }), cx);
                let _ = picker.update(cx, |picker, cx| {
                    picker.chosen = None;
                    cx.notify();
                });
            });
        div().pb(px(12.)).pl(px(12.)).flex().flex_wrap().items_center().gap(px(10.)).children(how).child(capture)
    }

    fn target(&self, place: (usize, usize), target: &BindTarget, cx: &mut Context<Self>) -> Div {
        let tokens = cx.tokens().clone();
        let is_chosen = self.chosen == Some(place);
        let binds = self.efmr.read(cx).read(cx).and_then(|status| status.binds.as_ref());
        let own: Vec<_> = binds.into_iter().flat_map(|binds| &binds.binds).filter(|bind| target.is_of(bind)).map(|bind| chord_name(&bind.chord)).collect();
        let kind = match target.kind {
            BindKind::Animation => text("animation"),
            BindKind::Button { .. } => text("button"),
            BindKind::Slider { min, max, .. } => t!("desktop.efmr.binds.slider", min = js::number(min), max = js::number(max)),
        };
        let chosen = target.clone();
        div()
            .rounded(radius::CARD)
            .when(is_chosen, |row| row.bg(tokens.accent_soft2))
            .child(
                div()
                    .id(ElementId::Name(format!("target-{}-{}", place.0, place.1).into()))
                    .min_h(px(48.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(radius::CARD)
                    .cursor_pointer()
                    .when(!is_chosen, |row| row.hover(|style| style.bg(tokens.control_hover)))
                    .on_click(cx.listener(move |picker, _, _, cx| picker.choose(place, &chosen, cx)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().child(target.label.clone()))
                            .child(div().truncate().text_size(text::SMALL).text_color(tokens.fg3).child(kind)),
                    )
                    .children(own.into_iter().map(Key::new)),
            )
            .when(is_chosen, |row| row.child(self.editor(target, cx)))
    }
}

impl Render for Picker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = div().flex().flex_col().gap(px(14.));
        let groups = match &self.groups {
            None => return page.children((0..8).map(|_| Skeleton::new().height(px(44.)).corner(radius::CARD))),
            Some(Err(reason)) => {
                let again = Button::new("again", t!("common.actions.retry")).on_click(cx.listener(|picker, _, _, cx| picker.read(cx)));
                return page.child(EmptyState::new(Lucide::Gamepad2, reason.clone()).detail(text("needsGame")).action(again));
            }
            Some(Ok(groups)) => groups.clone(),
        };
        if groups.is_empty() {
            return page.child(EmptyState::new(Lucide::SlidersHorizontal, text("nothing")));
        }
        let query = self.query.trim().to_lowercase();
        let search = SearchField::new("bind-search", self.query.clone()).placeholder(text("search")).on_change(cx.listener(
            |picker, query: &SharedString, _, cx| {
                picker.query = query.clone();
                picker.chosen = None;
                cx.notify();
            },
        ));
        let mut found = Vec::new();
        for (place, group) in groups.iter().enumerate() {
            let whole = group.title.to_lowercase().contains(&query);
            let targets = group.targets.iter().enumerate().filter(|(_, target)| whole || target.label.to_lowercase().contains(&query));
            let rows: Vec<_> = targets.map(|(index, target)| self.target((place, index), target, cx)).collect();
            if !rows.is_empty() {
                let title = div().truncate().text_size(text::LARGE).font_weight(FontWeight::SEMIBOLD).child(group.title.clone());
                found.push(div().flex().flex_col().gap(px(4.)).child(title).children(rows));
            }
        }
        page.child(search)
            .when(found.is_empty(), |page| page.child(EmptyState::new(Lucide::SearchX, t!("common.status.noResults"))))
            .children(found)
    }
}
