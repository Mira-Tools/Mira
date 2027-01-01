//! The weather, the time of day and the voices of the characters.

use qaqr_core::{
    api::spf::{self, SpfField, SpfFile, SpfSettings, VoiceState, language_name},
    i18n, task,
};
use qaqr_ui::prelude::*;

use super::{
    keys::keys_button,
    state::{Asks, Spf, text},
};
use crate::{
    registry::{Head, SettingsPart, groups},
    rows::Rows,
};

const GAME: &str = "game";
const TIMES: [&str; 7] = [GAME, "dawn", "noon", "dusk", "evening", "night", "midnight"];
const WEATHERS: [&str; 5] = [GAME, "sunny", "rainy", "after_rain", "foggy"];

pub struct WorldPage {
    spf: Entity<Spf>,
    /// The voices that were installed the last time the game ran.
    languages: Vec<String>,
}

impl WorldPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self { spf: Spf::of(window, cx), languages: Vec::new() }
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let Ok(known) = task::attempt(|| Ok(spf::known())).await else { return };
            let _ = this.update(cx, |this, cx| {
                this.languages = known.languages;
                cx.notify();
            });
        })
        .detach();
    }

    fn sky(&self, rows: &Rows<Spf>, settings: &SpfSettings, cx: &App) -> SettingGroup {
        let live = self.spf.read(cx).live().and_then(|live| live.world.as_ref());
        let on = settings.is_on(SpfField::World);
        let blocked = live.and_then(|world| world.blocked.as_deref());
        let problem = live.filter(|world| on && world.blocked.is_none()).and_then(|world| world.problem.as_deref());
        let named = |kind: &str, words: &[&'static str]| -> Vec<(&'static str, String)> {
            words.iter().map(|word| (*word, text(&format!("world.{kind}.{word}")))).collect()
        };
        let master = Spf::master(&self.spf, SpfField::World, blocked, cx).map(|row| match problem {
            Some(problem) => row.note(Tone::Warning, spf::said::looks(problem)),
            None => row,
        });
        let group = SettingGroup::new(text("world.title")).children(master);
        if !on {
            return group;
        }
        let now = live.map(|world| [("times", &world.time), ("weathers", &world.weather)]).into_iter().flatten();
        let now = now.filter_map(|(kind, word)| Some(format!("desktop.spf.world.{kind}.{}", word.as_deref()?)));
        let now: Vec<String> = now.filter(|key| i18n::exists(key)).map(|key| t!(key)).collect();
        group
            .action(keys_button("looks"))
            .child(rows.choice(SpfField::WorldTime, &named("times", &TIMES)))
            .child(rows.choice(SpfField::WorldWeather, &named("weathers", &WEATHERS)))
            .when(!now.is_empty(), |group| group.child(InfoRow::new(text("world.now"), now.join(" · "))))
    }

    /// The installed languages, and the chosen one when it is not among them.
    fn languages(&self, live: Option<&VoiceState>, settings: &SpfSettings) -> (Vec<String>, String) {
        let found = live.map(|voice| &voice.languages).filter(|languages| !languages.is_empty());
        let mut languages = found.unwrap_or(&self.languages).clone();
        let hint = match languages.as_slice() {
            // SPF still looks for them on the disk.
            [] if live.is_some_and(|voice| voice.problem.is_none()) => text("voice.reading"),
            [] => text("voice.noLanguages"),
            [only] => t!("desktop.spf.voice.oneLanguage", language = language_name(only)),
            _ => text("voice.languageHint"),
        };
        let chosen = settings.word(SpfField::VoiceLanguage);
        if chosen != GAME && !languages.iter().any(|language| language.eq_ignore_ascii_case(&chosen)) {
            languages.push(chosen);
        }
        (languages, hint)
    }

    fn voice(&self, settings: &SpfSettings, cx: &App) -> SettingGroup {
        let live = self.spf.read(cx).live().and_then(|live| live.voice.as_ref());
        let on = settings.is_on(SpfField::Voice);
        let problem = live.filter(|_| on).and_then(|voice| voice.problem.as_deref());
        let master = Spf::master(&self.spf, SpfField::Voice, None, cx).map(|row| match problem {
            Some(problem) => row.note(Tone::Warning, spf::said::looks(problem)),
            None => row,
        });
        let group = SettingGroup::new(text("voice.title")).children(master);
        if !on {
            return group;
        }
        let (languages, hint) = self.languages(live, settings);
        let chosen = settings.word(SpfField::VoiceLanguage);
        let chosen = languages.iter().find(|language| language.eq_ignore_ascii_case(&chosen)).cloned().unwrap_or(chosen);
        let spf = self.spf.downgrade();
        let all = Select::new("language", chosen)
            .width(px(220.))
            .disabled(settings.protected(SpfFile::Voice).is_some())
            .option(GAME.to_owned(), text("voice.game"));
        let all = languages.iter().fold(all, |all, language| all.option(language.clone(), language_name(language)));
        let all = all.on_change(move |language: &String, _, cx| {
            let _ = spf.update(cx, |spf, cx| spf.set(SpfField::VoiceLanguage, language.as_str(), cx));
        });
        let speaks = live.and_then(|voice| voice.language.as_deref()).filter(|language| !language.is_empty());
        group
            .action(keys_button("looks"))
            .child(SettingRow::new("language", text("voice.language")).description(hint).control(all))
            .children(speaks.map(|language| InfoRow::new(text("voice.now"), language_name(language))))
    }
}

impl SettingsPart for WorldPage {
    fn head(&mut self, head: Head, _: &mut Window, cx: &mut Context<Self>) -> Head {
        Spf::bar(&self.spf, head, "world", cx)
    }

    fn shown(&mut self, shown: bool, _: Option<SharedString>, _: &mut Window, cx: &mut Context<Self>) {
        self.spf.update(cx, |spf, cx| spf.show_and_ask(shown, Asks::World, cx));
        if shown {
            self.read(cx);
        }
    }
}

impl Render for WorldPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(instead) = Spf::instead(&self.spf, cx) {
            return groups().child(instead);
        }
        let Some(settings) = self.spf.read(cx).held(cx).map(|held| held.settings.clone()) else { return groups() };
        let rows = Rows::new(&self.spf, &settings, "world");
        groups()
            .children(Spf::notes(&self.spf, &[SpfFile::World, SpfFile::Voice], cx))
            .child(self.sky(&rows, &settings, cx))
            .child(self.voice(&settings, cx))
    }
}
