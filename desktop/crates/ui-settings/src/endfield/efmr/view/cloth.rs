//! How skirts, coats and hair of the squad swing. A rule is for some of them, and the first that fits counts.

use std::collections::HashSet;

use qaqr_core::{
    api::efmr::{self, ClothChange, ClothRule, ClothSettings, ClothValue},
    i18n,
};
use qaqr_ui::prelude::*;

use super::super::state::Efmr;

/// The speed a limit starts with, in metres a second.
const FIRST_LIMIT: f64 = 4.;
/// Further than this is for those who type it.
const USUAL: f64 = 3.;
/// What rules are made for, by the words in the names of their bones.
const KINDS: [(&str, &[&str]); 4] = [("skirt", &["skirt"]), ("coat", &["coat"]), ("hair", &["hair"]), ("all", &[])];

fn text(key: &str) -> String {
    t!(format!("desktop.efmr.cloth.{key}"))
}

/// What a rule is for, in words where its bones have some.
fn title(rule: &ClothRule) -> String {
    if rule.bones.is_empty() {
        return text("kinds.all");
    }
    let names = rule.bones.iter().map(|bone| {
        let known = KINDS.iter().find(|(name, _)| bone.eq_ignore_ascii_case(name));
        known.map_or_else(|| bone.clone(), |(name, _)| text(&format!("kinds.{name}")))
    });
    names.collect::<Vec<_>>().join(&t!("common.listSeparator"))
}

pub struct ClothGroup {
    efmr: Entity<Efmr>,
    /// Rules whose values show.
    open: HashSet<String>,
}

impl ClothGroup {
    pub fn new(efmr: Entity<Efmr>, cx: &mut Context<Self>) -> Self {
        cx.observe(&efmr, |_, _, cx| cx.notify()).detach();
        Self { efmr, open: HashSet::new() }
    }

    fn change(&self, change: ClothChange, cx: &mut Context<Self>) {
        self.efmr.update(cx, |efmr, cx| {
            efmr.write(move || efmr::set_cloth(&change), |status, cloth| status.cloth = Some(cloth), cx);
        });
    }

    fn value(&self, rule: &ClothRule, value: ClothValue, cx: &mut Context<Self>) -> SettingRow {
        let saved = rule.values.get(&value).copied();
        let id = |part: &str| SharedString::from(format!("{}-{}-{part}", rule.name, value.name()));
        let set = |amount: fn(f64) -> Option<f64>| {
            let rule = rule.name.clone();
            cx.listener(move |group, chosen: &f64, _, cx| {
                group.change(ClothChange::Value { rule: rule.clone(), value, amount: amount(*chosen) }, cx);
            })
        };
        let slider = |shown: f64, low: f64, high: f64, step: f64, unit: String| {
            Slider::new(id("slider"), shown).range(low, high).step(step).unit(unit).field()
        };
        let hint = format!("desktop.efmr.cloth.hints.{}", value.name());
        let row = SettingRow::new(id("row"), text(&format!("values.{}", value.name()))).when(i18n::exists(&hint), |row| row.description(t!(hint)));
        let wide = |slider: Slider| div().w(px(260.)).child(slider);
        match value {
            ClothValue::MaxSpeed => {
                let name = rule.name.clone();
                let source = Segmented::new(id("source"), saved.is_some())
                    .small()
                    .option(false, text("game"))
                    .option(true, text("own"))
                    .on_change(cx.listener(move |group, own: &bool, _, cx| {
                        let amount = own.then_some(FIRST_LIMIT);
                        group.change(ClothChange::Value { rule: name.clone(), value, amount }, cx);
                    }));
                let slider = saved.map(|saved| wide(slider(saved, 0.5, value.most(), 0.5, text("speed")).on_commit(set(Some))));
                row.control(div().flex().items_center().gap(px(10.)).children(slider).child(source))
            }
            ClothValue::Weight => {
                let slider = slider(saved.unwrap_or(1.) * 100., 0., 100., 5., "%".into()).marks([100.]);
                row.control(wide(slider.on_commit(set(|percent| (percent < 100.).then_some(percent / 100.)))))
            }
            _ => {
                let shown = saved.unwrap_or(1.);
                let high = if shown > USUAL { value.most() } else { USUAL };
                // Once is what the game does itself.
                let slider = slider(shown, 0., high, 0.05, text("times")).marks([1.]);
                row.control(wide(slider.on_commit(set(|times| ((times - 1.).abs() > 0.001).then_some(times)))))
            }
        }
    }

    fn rule(&self, rule: &ClothRule, cx: &mut Context<Self>) -> Disclosure {
        let is_open = self.open.contains(&rule.name);
        let (turned, removed, named) = (rule.name.clone(), rule.name.clone(), rule.name.clone());
        let detail = match rule.values.len() {
            0 => text("unchanged"),
            count => t!("desktop.efmr.cloth.changed", count = count),
        };
        let remove = IconButton::new(SharedString::from(format!("{removed}-remove")), Lucide::Trash, text("remove")).small().on_click(
            cx.listener(move |group, _, _, cx| {
                cx.stop_propagation();
                group.change(ClothChange::Remove(removed.clone()), cx);
            }),
        );
        let entry = Disclosure::new(SharedString::from(format!("cloth-{}", rule.name)), title(rule))
            .detail(detail)
            .trailing(remove)
            .open(is_open)
            .on_toggle(cx.listener(move |group, open: &bool, _, cx| {
                if *open {
                    group.open.insert(turned.clone());
                } else {
                    group.open.remove(&turned);
                }
                cx.notify();
            }));
        if !is_open {
            return entry;
        }
        let bones = TextField::new(SharedString::from(format!("{named}-bones")), rule.bones.join(", "))
            .placeholder(text("kinds.all"))
            .width(px(260.))
            .on_commit(cx.listener(move |group, names: &SharedString, _, cx| {
                let bones = names.split([',', '，']).map(|name| name.trim().to_owned()).filter(|name| !name.is_empty()).collect();
                group.change(ClothChange::Bones { rule: named.clone(), bones }, cx);
            }));
        let values: Vec<_> = ClothValue::ALL.map(|value| self.value(rule, value, cx)).into();
        entry
            .child(SettingRow::new(SharedString::from(format!("{}-of", rule.name)), text("bones")).description(text("bonesHint")).control(bones))
            .children(values)
    }

    fn add(&self, settings: &ClothSettings, cx: &mut Context<Self>) -> Button {
        let group = cx.weak_entity();
        // A second rule for every cloth would never count.
        let has_all = settings.rules.iter().any(|rule| rule.bones.is_empty());
        Button::new("add-cloth", text("add")).small().icon(Lucide::Plus).menu(move |_, _| {
            let item = |(name, bones): (&'static str, &'static [&'static str])| {
                let group = group.clone();
                MenuItem::new(text(&format!("kinds.{name}"))).disabled(bones.is_empty() && has_all).on_click(move |_, _, cx| {
                    let bones: Vec<String> = bones.iter().map(|bone| (*bone).to_owned()).collect();
                    let _ = group.update(cx, |group, cx| {
                        group.open.insert(name.to_owned());
                        group.change(ClothChange::Add(bones), cx);
                    });
                })
            };
            Menu::new().items(KINDS.map(item))
        })
    }
}

impl Render for ClothGroup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(settings) = self.efmr.read(cx).read(cx).and_then(|status| status.cloth.clone()) else {
            return SettingGroup::new("");
        };
        let group = SettingGroup::new(text("title")).description(text("summary"));
        if let Some(fault) = settings.fault {
            return group.child(Efmr::broken(fault, cx));
        }
        let group = group.action(self.add(&settings, cx));
        if settings.rules.is_empty() {
            return group.child(EmptyState::new(Lucide::Wind, text("none")).detail(text("noneHint")));
        }
        let enabled = Switch::new("cloth-enabled", settings.enabled)
            .on_change(cx.listener(|group, on: &bool, _, cx| group.change(ClothChange::Enabled(*on), cx)));
        let when = Segmented::new("cloth-when", settings.motion_only)
            .option(false, text("always"))
            .option(true, text("motionOnly"))
            .on_change(cx.listener(|group, only: &bool, _, cx| group.change(ClothChange::MotionOnly(*only), cx)));
        let rules: Vec<_> = settings.rules.iter().map(|rule| self.rule(rule, cx)).collect();
        group
            .child(SettingRow::new("cloth-enabled", text("enabled")).control(enabled))
            .when(settings.enabled, |group| {
                group.child(SettingRow::new("cloth-when", text("when")).control(when)).children(rules)
            })
    }
}
