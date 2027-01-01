//! Rows for the entries of files a runtime reads, named by a group of texts and the entry.

use qaqr_core::i18n;
use qaqr_ui::{
    prelude::*,
    theme::{parse_hex, to_hex},
};

const GAME: &str = "game";
const OFF: &str = "off";

/// Where the strength of something in the game comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Strength {
    Game,
    Off,
    Own,
}

/// A number under a slider: what it begins with, its range with the step, its unit, and by what it is multiplied there.
#[derive(Clone, Debug)]
pub struct Scale {
    pub first: f64,
    pub range: [f64; 3],
    pub unit: SharedString,
    pub factor: f64,
}

impl Scale {
    pub fn new(first: f64, range: [f64; 3], unit: impl Into<SharedString>) -> Self {
        Self { first, range, unit: unit.into(), factor: 1. }
    }

    /// Of a share between 0 and 1, or a little more.
    pub fn percent(first: f64, range: [f64; 3]) -> Self {
        Self { first, range, unit: "%".into(), factor: 100. }
    }
}

/// The state the pages of a runtime share, which can change entries of its files.
pub trait FieldHost: Sized + 'static {
    type Field: Copy + 'static;
    type Value: From<bool> + From<f64> + for<'a> From<&'a str> + 'static;
    type Settings;
    /// The group of its texts.
    const TEXTS: &'static str;

    /// The name in the file, and of its text.
    fn key(field: Self::Field) -> &'static str;
    fn is_on(settings: &Self::Settings, field: Self::Field) -> bool;
    /// Nothing while the game decides.
    fn number(settings: &Self::Settings, field: Self::Field) -> Option<f64>;
    fn word(settings: &Self::Settings, field: Self::Field) -> String;
    /// Its file cannot be changed.
    fn is_locked(settings: &Self::Settings, field: Self::Field) -> bool;
    fn set_field(&mut self, field: Self::Field, value: Self::Value, cx: &mut Context<Self>);
}

pub struct Rows<'a, H: FieldHost> {
    host: &'a Entity<H>,
    settings: &'a H::Settings,
    /// Below the group of the host.
    texts: &'static str,
    /// What does nothing now and cannot be set.
    lacks: Option<&'a dyn Fn(H::Field) -> bool>,
}

impl<'a, H: FieldHost> Rows<'a, H> {
    pub fn new(host: &'a Entity<H>, settings: &'a H::Settings, texts: &'static str) -> Self {
        Self { host, settings, texts, lacks: None }
    }

    /// Dims the settings `lacks` names.
    pub fn lacking(self, lacks: &'a dyn Fn(H::Field) -> bool) -> Self {
        Self { lacks: Some(lacks), ..self }
    }

    fn text(&self, key: &str) -> String {
        t!(format!("{}.{}.{key}", H::TEXTS, self.texts))
    }

    fn locked(&self, field: H::Field) -> bool {
        H::is_locked(self.settings, field) || self.lacks.is_some_and(|lacks| lacks(field))
    }

    fn row(&self, field: H::Field) -> SettingRow {
        let key = H::key(field);
        let hint = format!("{}.{}.{key}Hint", H::TEXTS, self.texts);
        SettingRow::new(key, self.text(key))
            .when(i18n::exists(&hint), |row| row.description(t!(hint)))
            .disabled(self.locked(field))
    }

    fn set<T: 'static, V: Into<H::Value>>(
        &self,
        field: H::Field,
        value: impl Fn(&T) -> V + 'static,
    ) -> impl Fn(&T, &mut Window, &mut App) + 'static {
        let host = self.host.downgrade();
        move |chosen, _, cx| {
            let value = value(chosen).into();
            let _ = host.update(cx, |host, cx| host.set_field(field, value, cx));
        }
    }

    pub fn switch(&self, field: H::Field) -> SettingRow {
        self.row(field).control(
            Switch::new(H::key(field), H::is_on(self.settings, field))
                .disabled(self.locked(field))
                .on_change(self.set(field, |on: &bool| *on)),
        )
    }

    /// One of a few words, each with its name.
    pub fn choice(&self, field: H::Field, options: &[(&'static str, String)]) -> SettingRow {
        let locked = self.locked(field);
        let choices = Segmented::new(H::key(field), H::word(self.settings, field));
        let choices = options.iter().fold(choices, |choices, (word, label)| {
            choices.option((*word).to_owned(), label.clone()).disabled(locked)
        });
        self.row(field).control(choices.on_change(self.set(field, |word: &String| H::Value::from(word.as_str()))))
    }

    /// The game's own, or none of it.
    pub fn effect(&self, field: H::Field) -> SettingRow {
        self.choice(field, &[(GAME, self.text(GAME)), ("off", self.text("off"))])
    }

    /// One of many.
    pub fn select(&self, field: H::Field, options: &[(&'static str, String)]) -> SettingRow {
        let choices = Select::new(H::key(field), H::word(self.settings, field)).width(px(220.)).disabled(self.locked(field));
        let choices = options.iter().fold(choices, |choices, (word, label)| choices.option((*word).to_owned(), label.clone()));
        self.row(field).control(choices.on_change(self.set(field, |word: &String| H::Value::from(word.as_str()))))
    }

    fn slide(
        &self,
        field: H::Field,
        value: f64,
        [min, max, step]: [f64; 3],
        unit: impl Into<SharedString>,
        factor: f64,
    ) -> Div {
        div().w(px(280.)).child(
            Slider::new(SharedString::from(format!("{}-value", H::key(field))), value * factor)
                .range(min * factor, max * factor)
                .step(step * factor)
                .unit(unit)
                .field()
                .disabled(self.locked(field))
                .on_commit(self.set(field, move |value: &f64| *value / factor)),
        )
    }

    pub fn slider(&self, field: H::Field, range: [f64; 3], unit: impl Into<SharedString>) -> SettingRow {
        let value = H::number(self.settings, field).unwrap_or_default();
        self.row(field).control(self.slide(field, value, range, unit, 1.))
    }

    pub fn percent(&self, field: H::Field, range: [f64; 3]) -> SettingRow {
        let value = H::number(self.settings, field).unwrap_or_default();
        self.row(field).control(self.slide(field, value, range, "%", 100.))
    }

    /// The game's own, or a number that starts at `first`.
    pub fn own(&self, field: H::Field, first: f64, range: [f64; 3], unit: impl Into<SharedString>) -> SettingRow {
        self.or_word(field, GAME, [GAME, "own"], first, range, unit)
    }

    /// The game's own, none of it, or a strength of the player's.
    pub fn strength(&self, field: H::Field, scale: Scale) -> SettingRow {
        let (value, locked) = (H::number(self.settings, field), self.locked(field));
        let source = match value {
            Some(_) => Strength::Own,
            None if H::word(self.settings, field) == OFF => Strength::Off,
            None => Strength::Game,
        };
        let first = scale.first;
        let sources = Segmented::new(SharedString::from(format!("{}-source", H::key(field))), source)
            .option(Strength::Game, self.text(GAME))
            .disabled(locked)
            .option(Strength::Off, self.text(OFF))
            .disabled(locked)
            .option(Strength::Own, self.text("own"))
            .disabled(locked)
            .on_change(self.set(field, move |source: &Strength| match source {
                Strength::Game => H::Value::from(GAME),
                Strength::Off => H::Value::from(OFF),
                Strength::Own => H::Value::from(first),
            }));
        let slider = value.map(|value| self.slide(field, value, scale.range, scale.unit, scale.factor));
        self.row(field).control(beside(slider, sources))
    }

    /// The game's own, or a colour that is the first of these at first.
    pub fn colour(&self, field: H::Field, swatches: &[&'static str]) -> SettingRow {
        let (chosen, locked) = (parse_hex(&H::word(self.settings, field)), self.locked(field));
        let first = swatches.first().copied().unwrap_or("#ffffff");
        let source = Segmented::new(SharedString::from(format!("{}-source", H::key(field))), chosen.is_some())
            .option(false, self.text(GAME))
            .disabled(locked)
            .option(true, self.text("own"))
            .disabled(locked)
            .on_change(self.set(field, move |own: &bool| H::Value::from(if *own { first } else { GAME })));
        let picker = chosen.map(|colour| {
            let picker = ColorField::new(H::key(field), colour)
                .swatches(swatches.iter().filter_map(|colour| parse_hex(colour)))
                .disabled(locked)
                .on_commit(self.set(field, |colour: &Hsla| H::Value::from(to_hex(*colour).as_str())));
            div().child(picker)
        });
        self.row(field).control(beside(picker, source))
    }

    /// No limit, or a number that starts at `first`.
    pub fn limit(&self, field: H::Field, first: f64, range: [f64; 3], unit: impl Into<SharedString>) -> SettingRow {
        self.or_word(field, "off", ["unlimited", "limited"], first, range, unit)
    }

    /// A word, or a number that starts at `first`. `names` are those of the two choices.
    fn or_word(
        &self,
        field: H::Field,
        word: &'static str,
        names: [&str; 2],
        first: f64,
        range: [f64; 3],
        unit: impl Into<SharedString>,
    ) -> SettingRow {
        let (value, locked) = (H::number(self.settings, field), self.locked(field));
        let source = Segmented::new(SharedString::from(format!("{}-source", H::key(field))), value.is_some())
            .option(false, self.text(names[0]))
            .disabled(locked)
            .option(true, self.text(names[1]))
            .disabled(locked)
            .on_change(self.set(field, move |own: &bool| if *own { H::Value::from(first) } else { H::Value::from(word) }));
        self.row(field).control(beside(value.map(|value| self.slide(field, value, range, unit, 1.)), source))
    }
}

/// A value and where it comes from.
fn beside(value: Option<Div>, source: impl IntoElement) -> Div {
    div().flex().flex_wrap().items_center().justify_end().gap(px(10.)).children(value).child(source)
}
