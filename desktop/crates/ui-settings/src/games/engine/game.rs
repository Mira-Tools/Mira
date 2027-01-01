//! How Wuthering Waves itself looks: effects of the picture, the weather, what of its interface shows, and the language of
//! the voices. The engine changes objects of the game for it, which the player has to allow once.

use std::{rc::Rc, time::Duration};

use qaqr_core::{
    api::{
        efmr::Heard,
        engine::{self, EngineField, EngineFile, EngineSettings, GameLook, LayerPart, LayerState, Outcome, Widget, WidgetRule},
    },
    prefs, task,
};
use qaqr_ui::{looks, prelude::*};

use super::state::{Engine, Held, text, told};
use crate::{
    registry::{Head, SettingsPart, groups},
    rows::{Rows, Scale},
};

const COMMAND: &str = engine::GAME_FEATURE;
const LOOK: Duration = Duration::from_secs(2);
/// The player was told once what this does and what it can lead to.
const ACCEPTED: &str = "qaqr.engine.gameObjectsAccepted";
/// The voices that were installed the last time the game ran.
const VOICES: &str = "qaqr.engine.installedVoices";
/// Controls of the interface that are listed at once.
const WIDGETS: usize = 12;

/// What a part of the page sets. Who stands beside the player's character is on the page of the movements.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Block {
    Picture,
    Weather,
    Effects,
    Hud,
    Voice,
}

impl Block {
    const ALL: [Self; 5] = [Self::Picture, Self::Weather, Self::Effects, Self::Hud, Self::Voice];

    /// What the engine calls it.
    const fn name(self) -> &'static str {
        match self {
            Self::Picture => "picture",
            Self::Weather => "weather",
            Self::Effects => "effects",
            Self::Hud => "hud",
            Self::Voice => "voice",
        }
    }

    fn fields(self) -> impl Iterator<Item = EngineField> {
        let of_it = move |field: &&EngineField| {
            field.name().split_once('.').is_some_and(|(section, _)| section == self.name())
        };
        EngineField::ALL.iter().filter(of_it).copied()
    }
}

/// The weather as a whole, and the parts of it that are of light and colour.
const LIGHT: [EngineField; 8] = [
    EngineField::Sun,
    EngineField::SunColour,
    EngineField::SunHeight,
    EngineField::SunTurn,
    EngineField::Sky,
    EngineField::Brightness,
    EngineField::Warmth,
    EngineField::Saturation,
];
const AIR: [EngineField; 8] = [
    EngineField::Rain,
    EngineField::Snow,
    EngineField::Wetness,
    EngineField::Fog,
    EngineField::FogColour,
    EngineField::FogStart,
    EngineField::Haze,
    EngineField::Clouds,
];
const SUN_COLOURS: [&str; 5] = ["#ffe2b8", "#ffffff", "#ffb070", "#ff8a80", "#a8c4ff"];
const FOG_COLOURS: [&str; 5] = ["#c9d6e6", "#ffffff", "#e8d8c0", "#9fb4c8", "#b8a8d0"];

pub struct GamePage {
    engine: Entity<Engine>,
    look: Option<GameLook>,
    /// Why the running game does not say how it looks.
    silent: Option<SharedString>,
    /// Installed voices, from the running game or the last one.
    voices: Vec<String>,
    widgets: Option<Rc<Vec<Widget>>>,
    reading: bool,
    query: SharedString,
    shown: bool,
    looking: bool,
    light: bool,
    air: bool,
    controls: bool,
}

type GameRows<'a> = Rows<'a, Engine>;

/// The strength an effect of the picture is offered with. Numbers above 1 are those of the engine of the game.
fn scale_of(field: EngineField) -> Scale {
    let times = || text("game.times");
    match field {
        EngineField::MotionBlur | EngineField::RadialBlur => Scale::percent(0.5, [0., 1., 0.05]),
        EngineField::Vignette | EngineField::FilmGrain => Scale::percent(0.3, [0., 1., 0.05]),
        EngineField::Aberration => Scale::new(0.5, [0., 5., 0.1], ""),
        EngineField::LensFlare => Scale::new(1., [0., 8., 0.1], ""),
        EngineField::Bloom => Scale::new(0.6, [0., 8., 0.1], ""),
        EngineField::Sun | EngineField::Sky => Scale::new(1., [0., 10., 0.1], times()),
        EngineField::Fog => Scale::new(1., [0., 50., 0.5], times()),
        EngineField::Haze => Scale::new(1., [0., 20., 0.5], times()),
        EngineField::Saturation => Scale::percent(1.1, [0., 2., 0.05]),
        EngineField::Rain | EngineField::Snow | EngineField::Wetness => Scale::percent(0.6, [0., 1., 0.05]),
        _ => Scale::new(50., [0., 100., 5.], "%"),
    }
}

impl GamePage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let engine = Engine::of(window, cx);
        cx.observe(&engine, |page: &mut Self, engine, cx| {
            if !engine.read(cx).can(COMMAND) {
                (page.look, page.silent, page.widgets) = (None, None, None);
            } else {
                page.look_at_game(cx);
            }
            cx.notify();
        })
        .detach();
        Self {
            engine,
            look: None,
            silent: None,
            voices: prefs::get(VOICES).map(|known| known.split(',').map(str::to_owned).collect()).unwrap_or_default(),
            widgets: None,
            reading: false,
            query: SharedString::default(),
            shown: false,
            looking: false,
            light: false,
            air: false,
            controls: false,
        }
    }

    fn look_at_game(&mut self, cx: &mut Context<Self>) {
        if !self.shown || std::mem::replace(&mut self.looking, true) {
            return;
        }
        let game_id = self.engine.read(cx).game_id.clone();
        cx.spawn(async move |this, cx| {
            loop {
                let id = game_id.clone();
                let answer = task::attempt(move || Ok(engine::game_look(&id))).await;
                let go_on = this.update(cx, |page, cx| {
                    match answer {
                        Ok(Heard::Said(look)) => {
                            if let Some(voices) = look.languages.as_ref().filter(|voices| !voices.is_empty() && **voices != page.voices) {
                                prefs::set(VOICES, &voices.join(","));
                                page.voices.clone_from(voices);
                            }
                            (page.look, page.silent) = (Some(look), None);
                        }
                        Ok(Heard::Silent(reason)) => page.silent = Some(reason.into()),
                        Ok(Heard::Busy) | Err(_) => {}
                        Ok(Heard::Absent | Heard::Old) => page.look = None,
                    }
                    page.looking = page.shown && page.engine.read(cx).can(COMMAND);
                    cx.notify();
                    page.looking
                });
                if !go_on.unwrap_or(false) {
                    break;
                }
                cx.background_executor().timer(LOOK).await;
            }
        })
        .detach();
    }

    fn allow(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let engine = self.engine.downgrade();
        let set = move |on: bool, cx: &mut App| {
            let _ = engine.update(cx, |engine, cx| engine.set(EngineField::GameObjects, on, cx));
        };
        if !on || prefs::get(ACCEPTED).is_some() {
            return set(on, cx);
        }
        looks::ask_about(text("game.risk"), window, cx, move |_, cx| {
            prefs::set(ACCEPTED, "1");
            set(true, cx);
        });
        // The switch goes back until the question is answered.
        cx.notify();
    }

    fn retry(&mut self, cx: &mut Context<Self>) {
        self.engine.update(cx, |engine, cx| engine.run(engine::retry_game, |applied, _| Some(told(&applied)), cx));
    }

    /// The switch for all of it, with how far the running game is.
    fn master(&self, settings: &EngineSettings, cx: &mut Context<Self>) -> SettingGroup {
        let on = settings.is_on(EngineField::GameObjects);
        let locked = settings.protected(EngineField::GameObjects).is_some();
        let row = SettingRow::new("objects", text("game.objects"))
            .description(text("game.objectsHint"))
            .disabled(locked)
            .control(
                Switch::new("objects", on)
                    .disabled(locked)
                    .on_change(cx.listener(|page, on: &bool, window, cx| page.allow(*on, window, cx))),
            );
        let layer = self.look.as_ref().map(|look| &look.layer).filter(|_| on);
        let Some((layer, words)) = layer.and_then(|layer| Some((layer, engine::explain_layer(layer)?))) else {
            return SettingGroup::new("").child(row);
        };
        let notice = match layer.state {
            LayerState::Stopped => Notice::new(Tone::Warning, words)
                .action(Button::new("retry", text("game.retry")).small().on_click(cx.listener(|page, _, _, cx| page.retry(cx)))),
            LayerState::Failed | LayerState::Limited => Notice::new(Tone::Warning, words),
            _ => Notice::new(Tone::Info, words),
        };
        SettingGroup::new("").child(div().child(row).child(notice))
    }

    /// What came of a setting in the running game, where that is not simply what was asked for.
    fn outcome(&self, row: SettingRow, field: EngineField) -> SettingRow {
        let Some(outcome) = self.look.as_ref().and_then(|look| look.outcomes.get(&field)) else { return row };
        match outcome {
            Outcome::Waiting => row.note(Tone::Neutral, text("game.outcomes.waiting")),
            Outcome::Contested => row.note(Tone::Warning, text("game.outcomes.contested")),
            Outcome::Unsupported => row.note(Tone::Neutral, text("game.outcomes.unsupported")),
            Outcome::MissingPack => row.note(Tone::Warning, text("game.outcomes.missingPack")),
            Outcome::Game | Outcome::Held | Outcome::Unknown => row,
        }
    }

    fn strength(&self, rows: &GameRows, field: EngineField) -> SettingRow {
        self.outcome(rows.strength(field, scale_of(field)), field)
    }

    /// A part with the way back to the game's own. Nothing where the running build does not have it.
    fn block(&self, block: Block, settings: &EngineSettings, cx: &mut Context<Self>) -> Option<SettingGroup> {
        let layer = self.look.as_ref().map(|look| &look.layer).filter(|layer| !layer.features.is_empty());
        let part = layer.map(|layer| layer.features.iter().find(|part| part.name == block.name()));
        if part == Some(None) {
            return None;
        }
        let name = block.name();
        let hint = format!("desktop.engine.game.{name}.hint");
        let mut group = SettingGroup::new(text(&format!("game.{name}.title")));
        if qaqr_core::i18n::exists(&hint) {
            group = group.description(t!(hint));
        }
        let is_set = block.fields().any(|field| settings.saved(field).is_some()) || block == Block::Hud && !settings.widgets.is_empty();
        if is_set {
            let reset = Button::new(SharedString::from(format!("reset-{name}")), text("game.reset")).small().ghost().icon(Lucide::Undo2);
            group = group.action(reset.on_click(cx.listener(move |page, _, _, cx| page.reset(block, cx))));
        }
        Some(group.children(part.flatten().and_then(trouble).map(|words| div().py(px(12.)).child(Notice::new(Tone::Warning, words)))))
    }

    fn reset(&mut self, block: Block, cx: &mut Context<Self>) {
        let widgets: Vec<String> = match (block, self.engine.read(cx).held(cx)) {
            (Block::Hud, Some(held)) => held.settings.widgets.keys().cloned().collect(),
            _ => Vec::new(),
        };
        self.engine.update(cx, |engine, cx| {
            let work = move |game_id: &str| {
                let changes: Vec<_> = block.fields().map(|field| (field, None)).collect();
                if !widgets.is_empty() {
                    engine::set_widgets(game_id, &widgets.into_iter().map(|id| (id, None)).collect::<Vec<_>>())?;
                }
                Ok(engine::set(game_id, &changes)?.applied)
            };
            engine.run(work, |applied, _| Some(told(&applied)), cx);
        });
    }

    fn picture(&self, group: SettingGroup, rows: &GameRows, settings: &EngineSettings) -> SettingGroup {
        let strengths = [
            EngineField::MotionBlur,
            EngineField::RadialBlur,
            EngineField::Bloom,
            EngineField::LensFlare,
            EngineField::Vignette,
            EngineField::Aberration,
            EngineField::FilmGrain,
        ];
        let engine = self.engine.downgrade();
        let by = Switch::new("picture-by", settings.word(EngineField::PictureBy) == "console").on_change(move |on: &bool, _, cx| {
            let word = if *on { "console" } else { "game" };
            let _ = engine.update(cx, |engine, cx| engine.set(EngineField::PictureBy, word, cx));
        });
        let by = SettingRow::new("picture-by-row", text("game.picture.by")).description(text("game.picture.byHint")).control(by);
        group
            .children(strengths.map(|field| self.strength(rows, field)))
            .children([EngineField::DepthOfField, EngineField::AllFog].map(|field| self.outcome(rows.effect(field), field)))
            .child(by)
    }

    fn of_weather(&self, rows: &GameRows, field: EngineField) -> SettingRow {
        let row = match field {
            EngineField::SunColour => rows.colour(field, &SUN_COLOURS),
            EngineField::FogColour => rows.colour(field, &FOG_COLOURS),
            EngineField::SunHeight => rows.own(field, 45., [-10., 90., 1.], "°"),
            EngineField::SunTurn => rows.own(field, 0., [-360., 360., 5.], "°"),
            EngineField::FogStart => rows.own(field, 20., [0., 5000., 10.], text("game.metres")),
            EngineField::Brightness => rows.own(field, 0.5, [-4., 4., 0.1], text("game.stops")),
            EngineField::Warmth => rows.own(field, 7500., [1500., 15_000., 100.], "K"),
            EngineField::Clouds => rows.effect(field),
            field => return self.strength(rows, field),
        };
        self.outcome(row, field)
    }

    fn weather(&self, group: SettingGroup, rows: &GameRows, settings: &EngineSettings, cx: &mut Context<Self>) -> SettingGroup {
        let looks = ["game", "clear", "dusk", "night", "overcast", "mist"];
        let looks = looks.map(|word| (word, text(&format!("game.weather.looks.{word}"))));
        let look = self.outcome(rows.choice(EngineField::WeatherLook, &looks), EngineField::WeatherLook);
        let has_look = settings.saved(EngineField::WeatherLook).is_some();
        let toggle_light = cx.listener(|page, open: &bool, _, cx| {
            page.light = *open;
            cx.notify();
        });
        let toggle_air = cx.listener(|page, open: &bool, _, cx| {
            page.air = *open;
            cx.notify();
        });
        let part = |id: &'static str, open: bool, fields: [EngineField; 8]| {
            let count = fields.iter().filter(|field| settings.saved(**field).is_some()).count();
            let entry = Disclosure::new(id, text(&format!("game.weather.{id}"))).open(open);
            let entry = if count > 0 { entry.detail(t!("desktop.engine.game.changed", count = count)) } else { entry };
            entry.children(open.then(|| fields.map(|field| self.of_weather(rows, field))).into_iter().flatten())
        };
        group
            .child(look)
            .when(has_look, |group| group.child(rows.percent(EngineField::WeatherAmount, [0., 1., 0.05])))
            .child(rows.slider(EngineField::WeatherBlend, [0., 30., 0.5], text("motion.seconds")))
            .child(part("air", self.air, AIR).on_toggle(toggle_air))
            .child(part("light", self.light, LIGHT).on_toggle(toggle_light))
    }

    fn voice(&self, group: SettingGroup, rows: &GameRows, settings: &EngineSettings, cx: &mut Context<Self>) -> SettingGroup {
        let chosen = settings.word(EngineField::VoiceLanguage);
        let name = |word: &str| text(&format!("game.voice.languages.{word}"));
        // The chosen one shows also when it is no longer installed.
        let offered = EngineField::VoiceLanguage.words(settings.backend).into_iter();
        let offered = offered.filter(|word| *word == "game" || *word == chosen || self.voices.iter().any(|own| own == word));
        let offered: Vec<_> = offered.map(|word| (word, name(word))).collect();
        let row = self.outcome(rows.select(EngineField::VoiceLanguage, &offered), EngineField::VoiceLanguage);
        let row = match self.voices.as_slice() {
            [] => row.description(text("game.voice.noLanguages")),
            [only] => row.description(t!("desktop.engine.game.voice.oneLanguage", language = name(only))),
            _ => row,
        };
        let speaks = self.look.as_ref().and_then(|look| look.language.as_deref());
        let speaks = speaks.map(|language| InfoRow::new(text("game.voice.now"), name(language)));
        let can_test = self.look.as_ref().is_some_and(|look| look.layer.state == LayerState::Ready);
        let test = Button::new("test-voice", text("game.voice.test")).small().icon(Lucide::Volume2).disabled(!can_test).on_click(
            cx.listener(|page, _, _, cx| {
                page.engine.update(cx, |engine, cx| {
                    let said = |played: bool, _: &mut App| (!played).then(|| Toast::new(text("game.voice.nothing")).info());
                    engine.run(engine::test_voice, said, cx);
                });
            }),
        );
        group.child(row).children(speaks).child(rows.switch(EngineField::VoiceConfirm).control(test))
    }

    fn read_widgets(&mut self, cx: &mut Context<Self>) {
        self.reading = true;
        let game_id = self.engine.read(cx).game_id.clone();
        cx.spawn(async move |this, cx| {
            let answer = task::attempt(move || engine::widgets(&game_id)).await;
            let _ = this.update(cx, |page, cx| {
                page.reading = false;
                match answer {
                    Ok(widgets) => page.widgets = Some(Rc::new(widgets)),
                    Err(error) => Toast::error(&error).key("engine-widgets").show(cx),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn rule(&mut self, id: String, rule: Option<WidgetRule>, cx: &mut Context<Self>) {
        self.engine.update(cx, |engine, cx| {
            let work = move |game_id: &str| Ok(engine::set_widgets(game_id, &[(id, rule)])?.applied);
            engine.run(work, |applied, _| applied.note.is_some().then(|| told(&applied)), cx);
        });
    }

    fn widget(&self, index: usize, widget: &Widget, rule: Option<WidgetRule>, locked: bool, cx: &mut Context<Self>) -> SettingRow {
        let row = SettingRow::new(("widget", index), engine::widget_label(widget));
        let row = if widget.class.is_empty() || widget.class == widget.name { row } else { row.description(widget.class.clone()) };
        if widget.combat {
            return row.disabled(true).control(Badge::new(text("game.widgets.combat")));
        }
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum Shows {
            Group,
            Always,
            Never,
        }
        let shows = match rule {
            None => Shows::Group,
            Some(WidgetRule::Show) => Shows::Always,
            Some(WidgetRule::Opacity(_)) => Shows::Never,
        };
        let id = widget.id.clone();
        let choices = Segmented::new(("widget-rule", index), shows)
            .option(Shows::Group, text("game.widgets.group"))
            .disabled(locked)
            .option(Shows::Always, text("game.widgets.show"))
            .disabled(locked)
            .option(Shows::Never, text("game.widgets.hide"))
            .disabled(locked)
            .on_change(cx.listener(move |page, shows: &Shows, _, cx| {
                let rule = match shows {
                    Shows::Group => None,
                    Shows::Always => Some(WidgetRule::Show),
                    Shows::Never => Some(WidgetRule::Opacity(0.)),
                };
                page.rule(id.clone(), rule, cx);
            }));
        row.control(choices)
    }

    /// Every control on the screen, for what the groups get wrong. Those with a rule come first, also while they are not
    /// there.
    fn widgets(&self, settings: &EngineSettings, cx: &mut Context<Self>) -> Disclosure {
        let locked = settings.protected_file(EngineFile::Game).is_some();
        let toggle = cx.listener(|page, open: &bool, _, cx| {
            page.controls = *open;
            cx.notify();
        });
        let entry = Disclosure::new("widgets", text("game.widgets.title")).open(self.controls).on_toggle(toggle);
        let entry = match settings.widgets.len() {
            0 => entry.detail(text("game.widgets.hint")),
            count => entry.detail(t!("desktop.engine.game.changed", count = count)),
        };
        if !self.controls {
            return entry;
        }
        let ready = self.look.as_ref().is_some_and(|look| look.layer.state == LayerState::Ready);
        let read = Button::new("read-widgets", text(if self.widgets.is_some() { "game.widgets.again" } else { "game.widgets.read" }))
            .small()
            .icon(Lucide::RefreshCw)
            .loading(self.reading)
            .disabled(!ready)
            .on_click(cx.listener(|page, _, _, cx| page.read_widgets(cx)));
        let search = SearchField::new("widget-search", self.query.clone()).placeholder(text("game.widgets.search")).on_change(
            cx.listener(|page, query: &SharedString, _, cx| {
                page.query = query.clone();
                cx.notify();
            }),
        );
        let (shown, rest) = visible(self.widgets.as_deref().map(Vec::as_slice).unwrap_or_default(), settings, &self.query);
        let empty = match (&self.widgets, ready) {
            _ if !shown.is_empty() => None,
            (Some(_), _) => Some(text("game.widgets.nothing")),
            (None, true) => Some(text("game.widgets.unread")),
            (None, false) => Some(text("game.widgets.notReady")),
        };
        let more = (rest > 0).then(|| t!("desktop.engine.game.widgets.more", count = rest));
        let quiet = |words: String, cx: &App| div().py(px(10.)).text_size(text::SMALL).text_color(cx.tokens().fg3).child(words);
        let notes: Vec<_> = empty.into_iter().chain(more).map(|words| quiet(words, cx)).collect();
        let rows: Vec<_> = shown
            .iter()
            .enumerate()
            .map(|(index, widget)| self.widget(index, widget, settings.widgets.get(&widget.id).copied(), locked, cx))
            .collect();
        entry
            .child(div().py(px(8.)).flex().items_center().gap(px(10.)).child(div().flex_1().child(search)).child(read))
            .children(rows)
            .children(notes)
    }

    fn hud(&self, group: SettingGroup, rows: &GameRows, settings: &EngineSettings, cx: &mut Context<Self>) -> SettingGroup {
        let fields = [
            EngineField::HudAll,
            EngineField::Minimap,
            EngineField::Quests,
            EngineField::Chat,
            EngineField::Team,
            EngineField::Hints,
            EngineField::Damage,
        ];
        group.children(fields.map(|field| self.strength(rows, field))).child(self.widgets(settings, cx))
    }
}

/// Why the running game does nothing of what a part sets.
pub(super) fn trouble(part: &LayerPart) -> Option<String> {
    match (&part.problem, part.failed) {
        (_, true) => Some(text("game.partFailed")),
        (Some(problem), _) => Some(t!("desktop.engine.game.partRefused", problem = problem)),
        _ => None,
    }
}

/// The controls a search leaves, those with a rule first and those of a fight last, and how many more there are.
fn visible(widgets: &[Widget], settings: &EngineSettings, query: &str) -> (Vec<Widget>, usize) {
    let query = query.trim().to_lowercase();
    let absent = settings.widgets.keys().filter(|id| widgets.iter().all(|widget| widget.id != **id)).map(|id| {
        let name = id.rsplit('|').next().unwrap_or(id).to_owned();
        Widget { id: id.clone(), name, ..Default::default() }
    });
    let mut all: Vec<Widget> = absent.chain(widgets.iter().cloned()).collect();
    all.retain(|widget| {
        let words = [widget.name.as_str(), &widget.class, &widget.id, &engine::widget_label(widget)].map(str::to_lowercase);
        query.is_empty() || words.iter().any(|words| words.contains(&query))
    });
    // Everything a group covers is more likely to be looked for than what the engine could not place.
    all.sort_by_key(|widget| (widget.combat, !settings.widgets.contains_key(&widget.id), widget.group.is_none(), widget.depth));
    let rest = all.len().saturating_sub(WIDGETS);
    all.truncate(WIDGETS);
    (all, rest)
}

impl SettingsPart for GamePage {
    fn head(&mut self, head: Head, _: &mut Window, cx: &mut Context<Self>) -> Head {
        Engine::bar(&self.engine, head, "game", cx)
    }

    fn shown(&mut self, shown: bool, _: Option<SharedString>, _: &mut Window, cx: &mut Context<Self>) {
        self.shown = shown;
        self.engine.update(cx, |engine, cx| engine.show(shown, cx));
    }
}

impl Render for GamePage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(instead) = Engine::instead(&self.engine, |status| status.support.game, COMMAND, cx) {
            return groups().child(instead);
        }
        let Some(Held { settings, .. }) = self.engine.read(cx).held(cx).cloned() else { return groups() };
        let page = groups().children(Engine::notes(&self.engine, &[EngineFile::Game], COMMAND, cx));
        if !settings.is_on(EngineField::GameObjects) {
            return page.child(self.master(&settings, cx));
        }
        // What does nothing in this game can still be taken back.
        let lacks = |field: EngineField| {
            settings.saved(field).is_none() && self.look.as_ref().is_some_and(|look| look.lacks(field))
        };
        let engine = self.engine.clone();
        let rows = Rows::new(&engine, &settings, "game").lacking(&lacks);
        let blocks: Vec<_> = Block::ALL
            .into_iter()
            .filter_map(|block| {
                let group = self.block(block, &settings, cx)?;
                Some(match block {
                    Block::Picture => self.picture(group, &rows, &settings),
                    Block::Weather => self.weather(group, &rows, &settings, cx),
                    Block::Effects => {
                        group.children([EngineField::OwnEffects, EngineField::SceneryEffects].map(|field| self.strength(&rows, field)))
                    }
                    Block::Hud => self.hud(group, &rows, &settings, cx),
                    Block::Voice => self.voice(group, &rows, &settings, cx),
                })
            })
            .collect();
        page.children(self.silent.clone().map(|reason| Notice::new(Tone::Info, reason)))
            .child(self.master(&settings, cx))
            .children(blocks)
    }
}

#[cfg(test)]
mod tests {
    use qaqr_core::api::engine::{EngineField, EngineSettings, Widget, WidgetRule};

    use super::{Block, WIDGETS, visible};

    #[test]
    fn controls_with_a_rule_come_first_and_those_of_a_fight_last() {
        let widget = |id: &str, name: &str, group: Option<&str>, combat| Widget {
            id: id.into(),
            name: name.into(),
            group: group.map(Into::into),
            combat,
            ..Default::default()
        };
        let widgets = [
            widget("a|hp", "Hp", None, true),
            widget("a|x", "Clock", None, false),
            widget("a|map", "MiniMap", Some("minimap"), false),
        ];
        let mut settings = EngineSettings::default();
        settings.widgets.insert("a|x".into(), WidgetRule::Show);
        settings.widgets.insert("b|gone".into(), WidgetRule::Opacity(0.));
        let ids = |query: &str| visible(&widgets, &settings, query).0.into_iter().map(|widget| widget.id).collect::<Vec<_>>();
        assert_eq!(ids(""), ["b|gone", "a|x", "a|map", "a|hp"]);
        assert_eq!(ids(" minimap"), ["a|map"]);
        let many: Vec<_> = (0..WIDGETS + 5).map(|index| widget(&format!("w{index}"), "w", None, false)).collect();
        assert_eq!(visible(&many, &EngineSettings::default(), "").1, 5);
    }

    #[test]
    fn every_setting_of_the_game_is_in_one_block() {
        let count: usize = Block::ALL.iter().map(|block| block.fields().count()).sum();
        let of_game = EngineField::ALL.iter().filter(|field| field.name().contains('.')).count();
        let of_guests = EngineField::ALL.iter().filter(|field| field.name().starts_with("guests.")).count();
        // The switch for all of it stands above them, the camera has what keeps characters whole, and the movements have
        // the guests.
        assert_eq!(count + 2 + of_guests, of_game);
    }
}
