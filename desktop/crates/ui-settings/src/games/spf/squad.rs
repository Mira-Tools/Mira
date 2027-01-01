//! How the player's own team is drawn: its outline, light and water on it, and the effects of its skills.

use qaqr_core::api::spf::{SpfField, SpfFile, SpfSettings, SquadState};
use qaqr_ui::{
    prelude::*,
    theme::{parse_hex, to_hex},
};

use super::{
    keys::keys_button,
    state::{Asks, Spf, text},
};
use crate::{
    endfield::efmr::view::squad::{Outline, Squad},
    registry::{Head, SettingsPart, groups},
    rows::Rows,
};

/// The width of an outline of 1 in the picture of the squad.
const WIDTH: f64 = 0.06;
/// Where the water starts when it is first set by hand.
const WET: f64 = 0.6;

pub struct SquadPage {
    spf: Entity<Spf>,
    /// The width under the slider while it moves, for the picture.
    width: Option<f64>,
}

/// Says what did not work in this run.
fn supported(row: SettingRow, works: Option<bool>) -> SettingRow {
    if works == Some(false) { row.note(Tone::Warning, text("looks.unsupported")) } else { row }
}

impl SquadPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self { spf: Spf::of(window, cx), width: None }
    }

    fn color(&self, field: SpfField, settings: &SpfSettings) -> SettingRow {
        let color = parse_hex(&format!("#{}", settings.word(field)));
        let locked = settings.protected(SpfFile::Squad).is_some();
        let spf = self.spf.downgrade();
        SettingRow::new(field.name(), text(&format!("squad.{}", field.name()))).control(
            ColorField::new(field.name(), color).disabled(locked).on_commit(move |color: &Hsla, _, cx| {
                let color = to_hex(*color).trim_start_matches('#').to_owned();
                let _ = spf.update(cx, |spf, cx| spf.set(field, color.as_str(), cx));
            }),
        )
    }

    fn outline(&self, rows: &Rows<Spf>, settings: &SpfSettings, works: &SquadState, cx: &mut Context<Self>) -> SettingGroup {
        let on = settings.is_on(SpfField::Outline);
        let group = SettingGroup::new(text("squad.outlineTitle"))
            .child(supported(rows.switch(SpfField::Outline), works.outline));
        let color = parse_hex(&format!("#{}", settings.word(SpfField::OutlineColor)));
        let Some(color) = color.filter(|_| on) else { return group };
        let width = settings.number(SpfField::OutlineWidth).unwrap_or(1.);
        let outline = Outline { color, width: self.width.unwrap_or(width) * WIDTH, own: false };
        let slider = Slider::new("outline-width", width)
            .range(0.5, 4.)
            .step(0.1)
            .marks([1.])
            .unit(text("squad.times"))
            .field()
            .disabled(settings.protected(SpfFile::Squad).is_some())
            .on_change(cx.listener(|page, width: &f64, _, cx| {
                page.width = Some(*width);
                cx.notify();
            }))
            .on_commit(cx.listener(|page, width: &f64, _, cx| {
                page.width = None;
                page.spf.update(cx, |spf, cx| spf.set(SpfField::OutlineWidth, *width, cx));
            }));
        group
            .child(div().py(px(10.)).child(Squad::new([Some(outline); 4])))
            .child(self.color(SpfField::OutlineColor, settings))
            .child(
                SettingRow::new("outline_width", text("squad.outline_width"))
                    .description(text("squad.outline_widthHint"))
                    .control(div().w(px(280.)).child(slider)),
            )
    }

    fn light(&self, rows: &Rows<Spf>, settings: &SpfSettings, works: &SquadState) -> SettingGroup {
        let on = settings.is_on(SpfField::Light);
        let (locked, amount) = (settings.protected(SpfFile::Squad).is_some(), settings.number(SpfField::Wet));
        let word = if amount.is_some() { "own".to_owned() } else { settings.word(SpfField::Wet) };
        let spf = self.spf.downgrade();
        let wet = ["game", "dry", "own"]
            .into_iter()
            .fold(Segmented::new("wet", word), |wet, word| {
                wet.option(word.to_owned(), text(&format!("squad.wets.{word}"))).disabled(locked)
            })
            .on_change(move |word: &String, _, cx| {
                let _ = spf.update(cx, |spf, cx| match word.as_str() {
                    "own" => spf.set(SpfField::Wet, WET, cx),
                    word => spf.set(SpfField::Wet, word, cx),
                });
            });
        SettingGroup::new(text("squad.lightTitle"))
            .child(supported(rows.switch(SpfField::Light), works.light))
            .when(on, |group| {
                group
                    .child(self.color(SpfField::LightColor, settings))
                    .child(rows.slider(SpfField::LightStrength, [0., 4., 0.1], text("squad.times")))
            })
            .child(supported(SettingRow::new("wet", text("squad.wet")).control(wet), works.wet))
            .children(amount.map(|amount| {
                let spf = self.spf.downgrade();
                let slider = Slider::new("wetness", amount * 100.).range(0., 100.).step(5.).unit("%").field().disabled(locked);
                let slider = slider.on_commit(move |percent: &f64, _, cx| {
                    let _ = spf.update(cx, |spf, cx| spf.set(SpfField::Wet, *percent / 100., cx));
                });
                SettingRow::new("wetness", text("squad.wetness")).control(div().w(px(280.)).child(slider))
            }))
    }

    fn effects(rows: &Rows<Spf>, works: &SquadState) -> SettingGroup {
        SettingGroup::new(text("squad.effectsTitle"))
            .child(supported(rows.percent(SpfField::Effects, [0., 1., 0.05]), works.effects))
            .child(supported(rows.effect(SpfField::RadialBlur), works.radial_blur))
    }
}

impl SettingsPart for SquadPage {
    fn head(&mut self, head: Head, _: &mut Window, cx: &mut Context<Self>) -> Head {
        Spf::bar(&self.spf, head, "squad", cx)
    }

    fn shown(&mut self, shown: bool, _: Option<SharedString>, _: &mut Window, cx: &mut Context<Self>) {
        self.width = None;
        self.spf.update(cx, |spf, cx| spf.show_and_ask(shown, Asks::Squad, cx));
    }
}

impl Render for SquadPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(instead) = Spf::instead(&self.spf, cx) {
            return groups().child(instead);
        }
        let spf = self.spf.read(cx);
        let works = spf.live().and_then(|live| live.squad).unwrap_or_default();
        let Some(settings) = spf.held(cx).map(|held| held.settings.clone()) else { return groups() };
        let rows = Rows::new(&self.spf, &settings, "squad");
        let on = settings.is_on(SpfField::Squad);
        let keys = on.then(|| SettingRow::new("squad-keys", text("squad.keys")).control(keys_button("looks")));
        let master = Spf::master(&self.spf, SpfField::Squad, None, cx);
        let page = groups()
            .children(Spf::notes(&self.spf, &[SpfFile::Squad], cx))
            .child(SettingGroup::new("").children(master).children(keys));
        if !on {
            return page;
        }
        page.child(self.outline(&rows, &settings, &works, cx))
            .child(self.light(&rows, &settings, &works))
            .child(Self::effects(&rows, &works))
    }
}
