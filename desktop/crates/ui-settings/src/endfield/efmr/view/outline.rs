//! The outline of the squad: one for all four, or an own one for a place.

use qaqr_core::api::endfield::{NativeOptions, OptionField};
use qaqr_ui::{
    prelude::*,
    theme::{parse_hex, to_hex},
};

use super::{
    super::{keys_button, state::Efmr, switch_row},
    squad::{Outline, Squad},
};

const COLOR: OptionField = OptionField::OutlineColor;
const WIDTH: OptionField = OptionField::OutlineWidth;
const OPACITY: OptionField = OptionField::OutlineOpacity;
const INTENSITY: OptionField = OptionField::OutlineIntensity;

/// How a number of the outline is set: its range, the step, what the game does itself, and the factor it shows by.
struct Scale {
    field: OptionField,
    low: f64,
    high: f64,
    step: f64,
    game: f64,
    factor: f64,
}

const SCALES: [Scale; 3] = [
    Scale { field: WIDTH, low: 0.001, high: 1., step: 0.001, game: 0.06, factor: 1. },
    Scale { field: OPACITY, low: 0.05, high: 1., step: 0.05, game: 1., factor: 100. },
    Scale { field: INTENSITY, low: 0.1, high: 20., step: 0.1, game: 1., factor: 1. },
];

fn text(key: &str) -> String {
    t!(format!("settings.efmr.options.{key}"))
}

/// The group with the picture. It keeps which place is being set.
pub struct OutlineGroup {
    efmr: Entity<Efmr>,
    /// A place from 1 to 4, or nothing for the whole squad.
    slot: Option<usize>,
    /// The value under a slider while it moves, for the picture.
    moving: Option<(OptionField, f64)>,
}

impl OutlineGroup {
    pub fn new(efmr: Entity<Efmr>, cx: &mut Context<Self>) -> Self {
        cx.observe(&efmr, |_, _, cx| cx.notify()).detach();
        Self { efmr, slot: None, moving: None }
    }

    fn set(&mut self, field: OptionField, value: String, cx: &mut Context<Self>) {
        self.moving = None;
        self.efmr.update(cx, |efmr, cx| efmr.set_option(field, value, cx));
        cx.notify();
    }

    /// The field of the place being set, or the one of the squad.
    fn field(&self, base: OptionField) -> OptionField {
        self.slot.and_then(|slot| OptionField::outline_slot(base, slot)).unwrap_or(base)
    }

    fn outline(&self, options: &NativeOptions, slot: usize) -> Option<Outline> {
        let own = |base| {
            OptionField::outline_slot(base, slot)
                .and_then(|field| options.get(field))
                .filter(|value| *value != "inherit")
        };
        let color = own(COLOR).or_else(|| options.get(COLOR))?;
        let number = |base: OptionField| -> Option<f64> {
            let saved = own(base).or_else(|| options.get(base))?.parse().ok()?;
            // The slider moves the figures it is about.
            let moved = match self.slot {
                Some(current) => current == slot,
                None => own(base).is_none(),
            };
            Some(self.moving.filter(|(field, _)| moved && *field == base).map_or(saved, |(_, value)| value))
        };
        Some(Outline {
            color: parse_hex(&format!("#{color}"))?.opacity(number(OPACITY).unwrap_or(1.) as f32),
            width: number(WIDTH)?,
            own: [COLOR, WIDTH, OPACITY, INTENSITY].into_iter().any(|base| own(base).is_some()),
        })
    }

    /// Whether a place takes the squad's value or one of its own.
    fn source(&self, base: OptionField, options: &NativeOptions, cx: &mut Context<Self>) -> Option<Segmented<bool>> {
        self.slot?;
        let field = self.field(base);
        let own = options.get(field).is_some_and(|value| value != "inherit");
        let shared = options.get(base).unwrap_or_default().to_owned();
        let choose = move |group: &mut Self, own: &bool, _: &mut Window, cx: &mut Context<Self>| {
            group.set(field, if *own { shared.clone() } else { "inherit".into() }, cx);
        };
        Some(
            Segmented::new(SharedString::from(format!("{}-source", field.name())), own)
                .small()
                .option(false, text("inherit"))
                .option(true, text("slotCustom"))
                .on_change(cx.listener(choose)),
        )
    }

    fn color_row(&self, options: &NativeOptions, cx: &mut Context<Self>) -> Option<SettingRow> {
        let field = self.field(COLOR);
        let shared = options.get(COLOR)?;
        let value = options.get(field).filter(|value| *value != "inherit");
        let color = parse_hex(&format!("#{}", value.unwrap_or(shared)))?;
        let editable = self.slot.is_none() || value.is_some();
        let commit = move |group: &mut Self, color: &Hsla, _: &mut Window, cx: &mut Context<Self>| {
            group.set(field, to_hex(*color).trim_start_matches('#').to_uppercase(), cx);
        };
        Some(
            SettingRow::new(field.name(), text(COLOR.name())).control(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .children(self.source(COLOR, options, cx))
                    .child(ColorField::new(field.name(), color).disabled(!editable).on_commit(cx.listener(commit))),
            ),
        )
    }

    fn number_row(&self, scale: &Scale, options: &NativeOptions, cx: &mut Context<Self>) -> Option<SettingRow> {
        let (base, factor) = (scale.field, scale.factor);
        let field = self.field(base);
        let shared: f64 = options.get(base)?.parse().ok()?;
        let value = options.get(field).and_then(|value| value.parse().ok());
        let editable = self.slot.is_none() || value.is_some();
        let slider = Slider::new(field.name(), value.unwrap_or(shared) * factor)
            .range(scale.low * factor, scale.high * factor)
            .step(scale.step * factor)
            .marks([scale.game * factor])
            .when(factor == 100., |slider| slider.unit("%"))
            .field()
            .disabled(!editable)
            .on_change(cx.listener(move |group, value: &f64, _, cx| {
                group.moving = Some((base, *value / factor));
                cx.notify();
            }))
            .on_commit(cx.listener(move |group, value: &f64, _, cx| {
                group.set(field, qaqr_core::support::js::number((*value / factor * 1000.).round() / 1000.), cx);
            }));
        Some(
            SettingRow::new(field.name(), text(base.name())).description(text(&format!("hints.{}", base.name()))).control(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .children(self.source(base, options, cx))
                    .child(div().w(px(260.)).child(slider)),
            ),
        )
    }
}

impl Render for OutlineGroup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let options = self.efmr.read(cx).read(cx).and_then(|status| status.options.clone()).unwrap_or_default();
        let on = options.is_on(OptionField::Outline);
        let slots = options.has(OptionField::OutlineColor1);
        let outlines = [1, 2, 3, 4].map(|slot| self.outline(&options, slot).filter(|_| on));
        let mut group = SettingGroup::new(text("groups.outline"));
        if options.has(OptionField::Shortcut(qaqr_core::api::endfield::Shortcut::OutlineKey)) {
            group = group.action(keys_button("framework"));
        }
        let mut squad = Squad::new(outlines).selected(self.slot.filter(|_| on && slots));
        if on && slots {
            let view = cx.weak_entity();
            squad = squad.on_pick(move |slot, _, cx| {
                let _ = view.update(cx, |group, cx| {
                    group.moving = None;
                    // A second click goes back to the whole squad.
                    group.slot = (group.slot != Some(slot)).then_some(slot);
                    cx.notify();
                });
            });
        }
        let places = (on && slots).then(|| {
            let squad = Segmented::new("outline-slot", self.slot).option(None, t!("desktop.efmr.wholeSquad"));
            (1..=4)
                .fold(squad, |places, slot| {
                    let own = outlines[slot - 1].is_some_and(|outline| outline.own);
                    places.option(Some(slot), if own { format!("{} •", text_slot(slot)) } else { text_slot(slot) })
                })
                .on_change(cx.listener(|group, slot: &Option<usize>, _, cx| {
                    group.moving = None;
                    group.slot = *slot;
                    cx.notify();
                }))
        });
        group
            .child(switch_row(&self.efmr, OptionField::Outline, &options, cx))
            .child(div().py(px(10.)).child(squad))
            .children(places.map(|places| {
                SettingRow::new("outline-slot", text("slotPosition")).description(text("slotHint")).control(places)
            }))
            .children(on.then(|| self.color_row(&options, cx)).flatten())
            .children(SCALES.iter().filter(|_| on).filter_map(|scale| self.number_row(scale, &options, cx)).collect::<Vec<_>>())
    }
}

fn text_slot(slot: usize) -> String {
    t!("settings.efmr.options.slot", slot = slot)
}
