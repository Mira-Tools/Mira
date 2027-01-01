//! Rows for the settings of SPF, named by a group of texts and the entry in the file.

use qaqr_core::{
    api::spf::{SpfField, SpfSettings, SpfValue},
    i18n,
};
use qaqr_ui::prelude::*;

use super::state::Spf;

const GAME: &str = "game";

pub struct Rows<'a> {
    spf: &'a Entity<Spf>,
    settings: &'a SpfSettings,
    /// Below `desktop.spf`.
    texts: &'static str,
}

impl<'a> Rows<'a> {
    pub fn new(spf: &'a Entity<Spf>, settings: &'a SpfSettings, texts: &'static str) -> Self {
        Self { spf, settings, texts }
    }

    fn text(&self, key: &str) -> String {
        t!(format!("desktop.spf.{}.{key}", self.texts))
    }

    fn locked(&self, field: SpfField) -> bool {
        self.settings.protected(field.file()).is_some()
    }

    fn row(&self, field: SpfField) -> SettingRow {
        let hint = format!("desktop.spf.{}.{}Hint", self.texts, field.key());
        SettingRow::new(field.key(), self.text(field.key()))
            .when(i18n::exists(&hint), |row| row.description(t!(hint)))
            .disabled(self.locked(field))
    }

    fn set<T: 'static, V: Into<SpfValue>>(
        &self,
        field: SpfField,
        value: impl Fn(&T) -> V + 'static,
    ) -> impl Fn(&T, &mut Window, &mut App) + 'static {
        let spf = self.spf.downgrade();
        move |chosen, _, cx| {
            let value = value(chosen);
            let _ = spf.update(cx, |spf, cx| spf.set(field, value, cx));
        }
    }

    pub fn switch(&self, field: SpfField) -> SettingRow {
        self.row(field).control(
            Switch::new(field.key(), self.settings.is_on(field))
                .disabled(self.locked(field))
                .on_change(self.set(field, |on: &bool| *on)),
        )
    }

    /// One of a few words, each with its name.
    pub fn choice(&self, field: SpfField, options: &[(&'static str, String)]) -> SettingRow {
        let locked = self.locked(field);
        let choices = Segmented::new(field.key(), self.settings.word(field));
        let choices = options.iter().fold(choices, |choices, (word, label)| {
            choices.option((*word).to_owned(), label.clone()).disabled(locked)
        });
        self.row(field).control(choices.on_change(self.set(field, |word: &String| SpfValue::from(word.as_str()))))
    }

    /// The game's own, or none of it.
    pub fn effect(&self, field: SpfField) -> SettingRow {
        self.choice(field, &[(GAME, self.text(GAME)), ("off", self.text("off"))])
    }

    fn slide(
        &self,
        field: SpfField,
        value: f64,
        [min, max, step]: [f64; 3],
        unit: impl Into<SharedString>,
        factor: f64,
    ) -> Div {
        div().w(px(280.)).child(
            Slider::new(SharedString::from(format!("{}-value", field.key())), value * factor)
                .range(min * factor, max * factor)
                .step(step * factor)
                .unit(unit)
                .field()
                .disabled(self.locked(field))
                .on_commit(self.set(field, move |value: &f64| *value / factor)),
        )
    }

    pub fn slider(&self, field: SpfField, range: [f64; 3], unit: impl Into<SharedString>) -> SettingRow {
        let value = self.settings.number(field).unwrap_or_default();
        self.row(field).control(self.slide(field, value, range, unit, 1.))
    }

    pub fn percent(&self, field: SpfField, range: [f64; 3]) -> SettingRow {
        let value = self.settings.number(field).unwrap_or_default();
        self.row(field).control(self.slide(field, value, range, "%", 100.))
    }

    /// The game's own, or a number that starts at `first`.
    pub fn own(&self, field: SpfField, first: f64, range: [f64; 3], unit: impl Into<SharedString>) -> SettingRow {
        let (value, locked) = (self.settings.number(field), self.locked(field));
        let source = Segmented::new(SharedString::from(format!("{}-source", field.key())), value.is_some())
            .option(false, self.text(GAME))
            .disabled(locked)
            .option(true, self.text("own"))
            .disabled(locked)
            .on_change(self.set(field, move |own: &bool| if *own { first.into() } else { SpfValue::from(GAME) }));
        self.row(field).control(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(px(10.))
                .children(value.map(|value| self.slide(field, value, range, unit, 1.)))
                .child(source),
        )
    }
}
