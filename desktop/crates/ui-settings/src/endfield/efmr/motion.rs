//! How performances play, and the folder they are in. They are played from the in-game window.

use std::time::Duration;

use qaqr_core::{
    api::efmr::{self, MotionField, MotionSets, MotionSettings, MotionValue, PARTNERS},
    i18n, task,
    view::{
        efmr_keys::value_name,
        works::facts,
    },
};
use qaqr_ui::{label::Key, prelude::*};

use super::{
    keys_button,
    state::{Efmr, unavailable},
};
use crate::{
    games::placeholder_rows,
    registry::{Head, SettingsPart, groups},
    status::handler,
};

const TEXTS: &str = "desktop.efmr.motion";
/// Works that are listed. The in-game window has all of them.
const LISTED: usize = 12;

fn text(key: &str) -> String {
    t!(format!("{TEXTS}.{key}"))
}

pub struct MotionPage {
    efmr: Entity<Efmr>,
    works: Option<MotionSets>,
    /// Every work is listed.
    all: bool,
    /// The settings that are rarely touched show.
    more: bool,
}

impl MotionPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self { efmr: Efmr::of(window, cx), works: None, all: false, more: false }
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let works = task::attempt(|| Ok(efmr::works())).await;
            let _ = this.update(cx, |this, cx| {
                this.works = Some(works.unwrap_or_default());
                cx.notify();
            });
        })
        .detach();
    }

    fn row(field: MotionField) -> SettingRow {
        let hint = format!("{TEXTS}.{}Hint", field.key());
        SettingRow::new(field.key(), text(field.key())).when(i18n::exists(&hint), |row| row.description(t!(hint)))
    }

    fn set<T: 'static, V: Into<MotionValue>>(
        &self,
        field: MotionField,
        value: impl Fn(&T) -> V + 'static,
    ) -> impl Fn(&T, &mut Window, &mut App) + 'static {
        let efmr = self.efmr.downgrade();
        move |chosen, _, cx| {
            let value = value(chosen).into();
            let _ = efmr.update(cx, |efmr, cx| efmr.set_motion(field, Some(value), cx));
        }
    }

    fn switch(&self, field: MotionField, settings: &MotionSettings) -> SettingRow {
        Self::row(field).control(Switch::new(field.key(), settings.is_on(field)).on_change(self.set(field, |on: &bool| *on)))
    }

    /// `factor` shows a part as percent. The mark is EFMR's own value.
    fn slider(
        &self,
        field: MotionField,
        settings: &MotionSettings,
        [low, high, step]: [f64; 3],
        unit: String,
        factor: f64,
    ) -> SettingRow {
        let own = match field.default_value() {
            MotionValue::Number(number) => number,
            _ => low,
        };
        let slider = Slider::new(SharedString::from(format!("{}-value", field.key())), settings.number(field) * factor)
            .range(low * factor, high * factor)
            .step(step * factor)
            .unit(unit)
            .marks([own * factor])
            .field()
            .on_commit(self.set(field, move |value: &f64| *value / factor));
        Self::row(field).control(div().w(px(280.)).child(slider))
    }

    fn works(&self, cx: &mut Context<Self>) -> SettingGroup {
        let folder = self.works.as_ref().map(|works| works.folder.clone());
        let place = PathRow::new("motion-folder", text("folder"), folder.as_deref()).on_open(handler(cx, |_, _, cx| {
            cx.spawn(async move |_, cx| {
                if let Err(error) = task::attempt(efmr::open_motion_folder).await {
                    cx.update(|cx| Toast::error(&error).show(cx));
                }
            })
            .detach();
        }));
        let again = IconButton::new("works-again", Lucide::RefreshCw, text("again")).on_click(cx.listener(|page, _, _, cx| {
            page.efmr.update(cx, |efmr, cx| efmr.hand_over_motion(Duration::ZERO, cx));
            page.read(cx);
        }));
        let group = SettingGroup::new(text("works")).description(text("worksHint")).action(again).child(place);
        let Some(MotionSets { sets: works, .. }) = &self.works else { return group.child(placeholder_rows(2)) };
        if works.is_empty() {
            return group.child(EmptyState::new(Lucide::Music, text("none")).detail(text("noneHint")));
        }
        let shown = if self.all { works.len() } else { works.len().min(LISTED) };
        let rows = works[..shown].iter().enumerate().map(|(place, set)| {
            let facts = facts(set, TEXTS);
            SettingRow::new(("work", place), set.name.clone())
                .when(!facts.is_empty(), |row| row.description(facts))
                .when_some(set.error.clone(), |row, error| row.note(Tone::Warning, error))
        });
        let rest = (shown < works.len()).then(|| {
            Button::new("all-works", t!("desktop.efmr.showAll", count = works.len())).small().ghost().on_click(cx.listener(
                |page, _, _, cx| {
                    page.all = true;
                    cx.notify();
                },
            ))
        });
        group.children(rows.collect::<Vec<_>>()).children(rest)
    }

    fn playback(&self, settings: &MotionSettings, cx: &mut Context<Self>) -> SettingGroup {
        let who = Segmented::new("who", settings.is_on(MotionField::Squad))
            .option(false, text("solo"))
            .option(true, text("all"))
            .on_change(self.set(MotionField::Squad, |all: &bool| *all));
        let keys = MotionField::PLAY_KEYS.into_iter().filter(|field| settings.word(*field) != "off").map(|field| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(text::SMALL)
                .child(text(&format!("keys.{}", field.key())))
                .child(Key::new(value_name(settings.word(field))))
        });
        let keys = SettingRow::new("motion-keys", text("keys.row"))
            .control(div().flex().flex_wrap().items_center().justify_end().gap_x(px(18.)).gap_y(px(8.)).children(keys))
            .control(keys_button("motion"));
        let more = Disclosure::new("more", text("more")).open(self.more).on_toggle(cx.listener(|page, open: &bool, _, cx| {
            page.more = *open;
            cx.notify();
        }));
        let more = more.when(self.more, |more| {
            more.child(self.slider(MotionField::CameraDistance, settings, [0.25, 4., 0.05], text("times"), 1.))
                .child(self.slider(MotionField::CameraHeight, settings, [-2., 2., 0.05], text("metres"), 1.))
                .child(self.slider(MotionField::CameraFov, settings, [-60., 60., 1.], "°".into(), 1.))
                .child(self.slider(MotionField::Fade, settings, [0., 5., 0.1], text("seconds"), 1.))
        });
        SettingGroup::new(text("settings"))
            .child(SettingRow::new("who", text("who")).description(text("whoHint")).control(who))
            .child(self.switch(MotionField::Camera, settings))
            .child(self.switch(MotionField::Face, settings))
            .child(self.switch(MotionField::Music, settings))
            .when(settings.is_on(MotionField::Music), |group| {
                group.child(self.slider(MotionField::Volume, settings, [0., 1., 0.05], "%".into(), 100.))
            })
            .child(self.switch(MotionField::Repeat, settings))
            .child(self.switch(MotionField::StopOnMove, settings))
            .child(self.switch(MotionField::StopInFight, settings))
            .child(keys)
            .child(more)
    }

    /// Who dances beside the character the player moves, and where they stand.
    fn stage(&self, settings: &MotionSettings) -> Option<SettingGroup> {
        if !settings.has(MotionField::PlaceGround) {
            return None;
        }
        let partners = settings.has(MotionField::Partners).then(|| self.partners(settings));
        let stand_ins = settings.has(MotionField::StandIns).then(|| self.switch(MotionField::StandIns, settings));
        Some(
            SettingGroup::new(text("stage"))
                .description(text("stageHint"))
                .children(stand_ins)
                .children(partners)
                .child(self.switch(MotionField::PlaceGround, settings)),
        )
    }

    fn partners(&self, settings: &MotionSettings) -> SettingRow {
        let chosen: Vec<String> = settings.partners().into_iter().map(str::to_owned).collect();
        let efmr = self.efmr.downgrade();
        let write = std::rc::Rc::new(move |names: Vec<String>, cx: &mut App| {
            let value = (!names.is_empty()).then(|| MotionValue::from(names.join(",").as_str()));
            let _ = efmr.update(cx, |efmr, cx| efmr.set_motion(MotionField::Partners, value, cx));
        });
        // The first is always the character the player moves.
        let people = chosen.iter().enumerate().map(|(place, name)| {
            let (write, chosen) = (write.clone(), chosen.clone());
            let label = format!("{} · {}", place + 2, efmr::character_name(name).unwrap_or(name));
            Chip::new(("partner", place), label).on_remove(move |_, _, cx| {
                let mut names = chosen.clone();
                names.remove(place);
                write(names, cx);
            })
        });
        let people: Vec<_> = people.collect();
        let add = (chosen.len() < PARTNERS).then(|| {
            let (write, chosen) = (write.clone(), chosen.clone());
            let add = Combobox::new("add-partner", None::<&'static str>).placeholder(text("addPartner")).width(px(150.));
            add.options(efmr::characters()).on_change(move |name: &&'static str, _, cx| {
                write(chosen.iter().cloned().chain([(*name).to_owned()]).collect(), cx);
            })
        });
        let people = div().flex().flex_wrap().items_center().justify_end().gap(px(6.)).max_w(px(460.)).children(people).children(add);
        Self::row(MotionField::Partners).control(people)
    }

    fn skirts(&self, settings: &MotionSettings) -> Option<SettingGroup> {
        if !settings.has(MotionField::Skirt) {
            return None;
        }
        let group = SettingGroup::new(text("skirts")).child(self.switch(MotionField::Skirt, settings));
        if !settings.is_on(MotionField::Skirt) {
            return Some(group);
        }
        let bones = settings.word(MotionField::SkirtBones);
        let bones = TextField::new("skirt-bones", if bones == "auto" { String::new() } else { bones.to_owned() })
            .placeholder(text("auto"))
            .width(px(280.))
            .on_commit(self.set(MotionField::SkirtBones, |names: &SharedString| {
                let names: Vec<_> = names.split([',', '，']).map(str::trim).filter(|name| !name.is_empty()).collect();
                MotionValue::from(if names.is_empty() { "auto".to_owned() } else { names.join(",") }.as_str())
            }));
        Some(
            group
                .child(self.slider(MotionField::SkirtRadius, settings, [0., 2., 0.05], text("times"), 1.))
                .child(self.slider(MotionField::SkirtFollow, settings, [0., 2., 0.01], text("times"), 1.))
                .child(self.slider(MotionField::SkirtGravity, settings, [0., 1., 0.05], "%".into(), 100.))
                .child(self.slider(MotionField::SkirtSmoothing, settings, [0., 0.95, 0.05], "%".into(), 100.))
                .child(Self::row(MotionField::SkirtBones).control(bones)),
        )
    }
}

impl SettingsPart for MotionPage {
    fn head(&mut self, head: Head, _: &mut Window, cx: &mut Context<Self>) -> Head {
        Efmr::head(&self.efmr, head.description(text("summary")), cx)
    }

    fn shown(&mut self, shown: bool, _: Option<SharedString>, _: &mut Window, cx: &mut Context<Self>) {
        self.efmr.update(cx, |efmr, cx| efmr.show(shown, cx));
        if shown {
            self.read(cx);
        }
    }
}

impl Render for MotionPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(instead) = unavailable(&self.efmr, |status| status.motion.is_some(), cx) {
            return groups().child(instead);
        }
        let Some(settings) = self.efmr.read(cx).read(cx).and_then(|status| status.motion.clone()) else { return groups() };
        if let Some(fault) = settings.fault {
            return groups().child(Efmr::broken(fault, cx)).child(self.works(cx));
        }
        let on = settings.is_on(MotionField::Enabled);
        groups()
            .child(SettingGroup::new("").child(self.switch(MotionField::Enabled, &settings)))
            .child(self.works(cx))
            .children(on.then(|| self.playback(&settings, cx)))
            .children(self.stage(&settings).filter(|_| on))
            .children(self.skirts(&settings).filter(|_| on))
    }
}
