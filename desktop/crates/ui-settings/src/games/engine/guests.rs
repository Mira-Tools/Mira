//! Who stands beside the player's character for dances of two to four: doubles of it, or others by the names the game has
//! for them. The engine puts them there through the objects of the game, which the page for what the game shows allows.

use std::{rc::Rc, time::Duration};

use qaqr_core::{
    api::{
        efmr::Heard,
        engine::{self, EngineField, EngineFile, EngineSettings, GameLook, Guest, GuestState, LayerState, Person, PersonSource},
    },
    task,
};
use qaqr_ui::prelude::*;

use super::{
    game::trouble,
    state::{Engine, text},
};
use crate::rows::Rows;

const LOOK: Duration = Duration::from_secs(2);
const MOST: usize = EngineField::GUESTS.len();

pub struct GuestsPart {
    engine: Entity<Engine>,
    look: Option<GameLook>,
    /// Who can come, once the game was asked.
    people: Option<Rc<Vec<Person>>>,
    reading: bool,
    shown: bool,
    looking: bool,
}

fn source_name(source: PersonSource) -> String {
    text(match source {
        PersonSource::Player | PersonSource::Team => "motion.guests.sources.team",
        PersonSource::Scene => "motion.guests.sources.scene",
        PersonSource::Loaded => "motion.guests.sources.loaded",
        PersonSource::Files => "motion.guests.sources.files",
    })
}

/// What somebody is called who was asked for by an id, or by the path of a mesh.
fn name_of(id: &str, guest: Option<&Guest>, people: &[Person]) -> String {
    // While somebody new is on her way the name is that of who was there before.
    let is_her = |guest: &&Guest| guest.state != GuestState::Waiting && guest.who.as_ref().is_some_and(|who| who.eq_ignore_ascii_case(id));
    let in_game = guest.filter(is_her).and_then(|guest| guest.name.clone());
    let listed = || people.iter().find(|person| person.id == id).map(|person| person.name.clone());
    let file = || id.rsplit('/').next().and_then(|file| file.split('.').next()).unwrap_or(id).to_owned();
    in_game.or_else(listed).unwrap_or_else(file)
}

/// Leads to the page that allows all of this.
fn open_button(label: &str) -> Button {
    Button::new("open-game", text(label))
        .small()
        .on_click(|_, _, cx| session::open(Route::GameSettings(Some("engine-game".into())), cx))
}

impl GuestsPart {
    pub fn new(engine: Entity<Engine>, cx: &mut Context<Self>) -> Self {
        cx.observe(&engine, |part: &mut Self, engine, cx| {
            if engine.read(cx).can(engine::GAME_FEATURE) {
                part.look_at_game(cx);
            } else {
                (part.look, part.people) = (None, None);
            }
            cx.notify();
        })
        .detach();
        Self { engine, look: None, people: None, reading: false, shown: false, looking: false }
    }

    pub fn show(&mut self, shown: bool) {
        self.shown = shown;
    }

    /// The build for the next start can do it, or the running one.
    pub fn is_offered(&self, cx: &App) -> bool {
        let installed = self.engine.read(cx).held(cx).is_some_and(|held| held.status.support.guests);
        installed || self.look.as_ref().is_some_and(|look| look.part(engine::GUESTS).is_some())
    }

    fn look_at_game(&mut self, cx: &mut Context<Self>) {
        if !self.shown || std::mem::replace(&mut self.looking, true) {
            return;
        }
        let game_id = self.engine.read(cx).game_id.clone();
        cx.spawn(async move |this, cx| {
            loop {
                let id = game_id.clone();
                let answer = task::attempt(move || Ok(engine::company(&id))).await;
                let go_on = this.update(cx, |part, cx| {
                    match answer {
                        Ok(Heard::Said(look)) => part.look = Some(look),
                        Ok(Heard::Busy) | Err(_) => {}
                        Ok(Heard::Silent(_) | Heard::Absent | Heard::Old) => part.look = None,
                    }
                    part.looking = part.shown && part.engine.read(cx).can(engine::GAME_FEATURE);
                    cx.notify();
                    part.looking
                });
                if !go_on.unwrap_or(false) {
                    break;
                }
                cx.background_executor().timer(LOOK).await;
            }
        })
        .detach();
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        self.reading = true;
        let game_id = self.engine.read(cx).game_id.clone();
        cx.spawn(async move |this, cx| {
            let answer = task::attempt(move || engine::people(&game_id)).await;
            let _ = this.update(cx, |part, cx| {
                part.reading = false;
                match answer {
                    Ok(people) => part.people = Some(Rc::new(people)),
                    Err(error) => Toast::error(&error).key("engine-guests").show(cx),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Everybody goes for now, or comes back.
    fn send_off(&mut self, away: bool, cx: &mut Context<Self>) {
        let game_id = self.engine.read(cx).game_id.clone();
        cx.spawn(async move |this, cx| {
            let answer = task::attempt(move || engine::send_guests_off(&game_id, away)).await;
            let _ = this.update(cx, |part, cx| {
                match (answer, part.look.as_mut().and_then(|look| look.company.as_mut())) {
                    (Ok(()), Some(company)) => company.hidden = away,
                    (Ok(()), None) => {}
                    (Err(error), _) => Toast::error(&error).key("engine-guests").show(cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Puts somebody in a place, or nobody.
    fn seat(&self, place: EngineField, name: Option<String>, cx: &mut App) {
        self.engine.update(cx, |engine, cx| match name {
            Some(name) => engine.set(place, name.as_str(), cx),
            None => engine.unset(place, cx),
        });
    }

    fn is_ready(&self) -> bool {
        self.look.as_ref().is_some_and(|look| look.layer.state == LayerState::Ready)
    }

    fn guests(&self) -> &[Guest] {
        let company = self.look.as_ref().and_then(|look| look.company.as_ref());
        company.map(|company| company.guests.as_slice()).unwrap_or_default()
    }

    /// How many doubles there are, and how each of them is in the running game.
    fn doubles(&self, settings: &EngineSettings, locked: bool, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let free = MOST - settings.guests().count();
        let counts = (0..=MOST).fold(Segmented::new("guest-count", settings.doubles()), |counts, count| {
            let label = if count == 0 { text("motion.guests.none") } else { count.to_string() };
            counts.option(count, label).disabled(locked || count > free)
        });
        let counts = counts.on_change(cx.listener(|part, count: &usize, _, cx| {
            let count = *count;
            part.engine.update(cx, |engine, cx| match count {
                0 => engine.unset(EngineField::GuestCount, cx),
                count => engine.set(EngineField::GuestCount, count as f64, cx),
            });
        }));
        let row = SettingRow::new("guest-count-row", text("motion.guests.count"))
            .description(text("motion.guests.countHint"))
            .disabled(locked)
            .control(counts);
        let there = self.guests().iter().filter(|guest| guest.double).enumerate().filter_map(|(index, guest)| {
            let name = t!("desktop.engine.motion.guests.double", number = index + 1);
            Some(InfoRow::new(name, engine::guest_words(guest)?).into_any_element())
        });
        std::iter::once(row.into_any_element()).chain(there).collect()
    }

    /// Everybody who was asked for by name.
    fn named(&self, settings: &EngineSettings, locked: bool, cx: &mut Context<Self>) -> Vec<SettingRow> {
        let people = self.people.as_deref().map(Vec::as_slice).unwrap_or_default();
        let rows = settings.guests().map(|(place, id)| {
            let slot = EngineField::GUESTS.iter().position(|own| *own == place).unwrap_or_default();
            let guest = self.guests().iter().find(|guest| guest.slot == slot + 1);
            let row = SettingRow::new(("guest", slot), name_of(&id, guest, people)).disabled(locked);
            let row = match guest.and_then(|guest| Some((guest.state, engine::guest_words(guest)?))) {
                Some((GuestState::NotFound | GuestState::NotAPerson | GuestState::Failed, words)) => row.note(Tone::Warning, words),
                Some((_, words)) => row.description(words),
                None => row,
            };
            row.control(
                IconButton::new(("remove-guest", slot), Lucide::Trash, text("motion.guests.remove"))
                    .disabled(locked)
                    .align_end()
                    .on_click(cx.listener(move |part, _, _, cx| part.seat(place, None, cx))),
            )
        });
        rows.collect()
    }

    /// Asks somebody else to come. The game has the names, so it has to run for it.
    fn others(&self, settings: &EngineSettings, locked: bool, cx: &mut Context<Self>) -> SettingRow {
        let asked: Vec<_> = settings.guests().collect();
        let free = EngineField::GUESTS.into_iter().find(|place| asked.iter().all(|(taken, _)| taken != place));
        let ready = self.is_ready();
        let hint = match (&self.people, ready) {
            _ if free.is_none() => "motion.guests.full",
            _ if self.reading => "motion.guests.reading",
            (Some(people), _) if people.is_empty() => "motion.guests.nobody",
            (None, false) => "motion.guests.othersLater",
            _ => "motion.guests.othersHint",
        };
        let row = SettingRow::new("other-guests", text("motion.guests.others")).description(text(hint)).disabled(locked);
        let Some(people) = self.people.clone() else {
            return row.control(
                Button::new("read-people", text("motion.guests.read"))
                    .small()
                    .icon(Lucide::Users)
                    .loading(self.reading)
                    .disabled(locked || !ready || free.is_none())
                    .on_click(cx.listener(|part, _, _, cx| part.read(cx))),
            );
        };
        let open = people.iter().filter(|person| asked.iter().all(|(_, id)| *id != person.id));
        let choices = Combobox::new("add-guest", None::<String>)
            .placeholder(text("motion.guests.add"))
            .disabled(locked || free.is_none() || people.is_empty())
            .on_change(cx.listener(move |part, id: &String, _, cx| {
                if let Some(free) = free {
                    part.seat(free, Some(id.clone()), cx);
                }
            }));
        let choices = open.fold(choices, |choices, person| {
            let name = if person.name.is_empty() { &person.id } else { &person.name };
            choices.option(person.id.clone(), name.clone()).detail(source_name(person.source))
        });
        let again = IconButton::new("read-people", Lucide::RefreshCw, text("motion.guests.again"))
            .disabled(self.reading || !ready)
            .on_click(cx.listener(|part, _, _, cx| part.read(cx)));
        row.control(again).control(choices)
    }
}

impl Render for GuestsPart {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let group = SettingGroup::new(text("motion.guests.title")).description(text("motion.guests.hint"));
        let engine = self.engine.clone();
        let Some(settings) = engine.read(cx).held(cx).map(|held| held.settings.clone()) else { return group };
        if !settings.is_on(EngineField::GameObjects) {
            return group.child(SettingRow::new("needs-game", text("motion.guests.needsGame")).control(open_button("motion.guests.open")));
        }
        let locked = settings.protected_file(EngineFile::Game).is_some();
        let look = self.look.as_ref();
        let layer = look.and_then(|look| {
            let words = engine::explain_layer(&look.layer)?;
            // What can be done about these is on that page.
            let stuck = matches!(look.layer.state, LayerState::Stopped | LayerState::Limited | LayerState::Failed);
            Some(match stuck {
                true => Notice::new(Tone::Warning, words).action(open_button("motion.guests.see")),
                false => Notice::new(Tone::Info, words),
            })
        });
        let trouble = look.and_then(|look| trouble(look.part(engine::GUESTS)?)).map(|words| Notice::new(Tone::Warning, words));
        let notices = layer.into_iter().chain(trouble).map(|notice| div().py(px(12.)).child(notice));
        let anybody = settings.doubles() > 0 || settings.guests().next().is_some();
        let group = group.children(notices.collect::<Vec<_>>());
        let group = match look.and_then(|look| look.company.as_ref()).filter(|_| anybody) {
            Some(company) => {
                let away = company.hidden;
                let (label, icon) = if away { ("show", Lucide::Undo2) } else { ("hide", Lucide::EyeOff) };
                let button = Button::new("send-guests-off", text(&format!("motion.guests.{label}"))).small().icon(icon);
                group.action(button.on_click(cx.listener(move |part, _, _, cx| part.send_off(!away, cx))))
            }
            None => group,
        };
        let rows = Rows::new(&engine, &settings, "motion");
        let formations = EngineField::Formation.words(settings.backend).into_iter();
        let formations: Vec<_> = formations.map(|word| (word, text(&format!("motion.guests.formations.{word}")))).collect();
        group
            .children(self.doubles(&settings, locked, cx))
            .children(self.named(&settings, locked, cx))
            .child(self.others(&settings, locked, cx))
            .when(anybody, |group| {
                group
                    .child(rows.choice(EngineField::Formation, &formations))
                    .child(rows.slider(EngineField::GuestDistance, [0.6, 5., 0.1], text("motion.metres")))
            })
    }
}

#[cfg(test)]
mod tests {
    use qaqr_core::api::engine::{Guest, GuestState, Person};

    use super::name_of;

    #[test]
    fn somebody_is_called_what_the_game_says_and_else_what_she_was_asked_for_by() {
        let guest = Guest { slot: 1, who: Some("SK_anna".into()), name: Some("SK_Anna".into()), state: GuestState::Here, ..Default::default() };
        let people = [Person { id: "sk_anna".into(), name: "Anna".into(), ..Default::default() }];
        assert_eq!(name_of("sk_anna", Some(&guest), &people), "SK_Anna");
        assert_eq!(name_of("sk_anna", Some(&Guest { state: GuestState::Waiting, ..guest }), &people), "Anna");
        assert_eq!(name_of("/Game/Character/Role/Anna/Model/Anna.Anna", None, &[]), "Anna");
    }
}
