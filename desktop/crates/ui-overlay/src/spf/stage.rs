//! What one changes for a picture: the weather and the time of day, the outfit of a character, and who stands beside
//! the player.

use std::sync::Arc;

use qaqr_core::{
    api::spf::{
        self, Arrival, Guest, Performer, Roster, SpfField, SpfFile, SpfSettings, SpfValue, StageCommand, StageState,
    },
    view::works::Placed,
};
use qaqr_ui::{
    check::chips,
    looks,
    placing::{PlaceCommands, PlaceEvent, PlacePanel, Standing},
    prelude::*,
};

use super::{Spf, placeholder, text};
use crate::{
    chrome::{self, BUTTON},
    say,
    state::OverlayState,
};

const TIMES: [&str; 7] = ["game", "dawn", "noon", "dusk", "evening", "night", "midnight"];
const WEATHERS: [&str; 5] = ["game", "sunny", "rainy", "after_rain", "foggy"];

pub struct StagePage {
    state: Entity<OverlayState>,
    spf: Entity<Spf>,
    /// Whose outfits are shown. Nothing for the one the player moves.
    dressed: Option<i64>,
    /// Who is called next, and in which outfit.
    next: Option<(i64, Option<i64>)>,
    /// The guest whose place and pose are shown.
    chosen: Option<u32>,
    place: Entity<PlacePanel>,
}

fn placed(state: &StageState) -> Vec<Placed> {
    state.guests.iter().map(|guest| Placed { dancer: guest.id, spot: guest.spot() }).collect()
}

fn name_of(roster: Option<&Roster>, pawn: i64) -> String {
    roster.and_then(|roster| roster.find(pawn)).map_or_else(|| text("stage.unknown"), |performer| performer.name.clone())
}

impl StagePage {
    pub fn new(state: Entity<OverlayState>, spf: Entity<Spf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&spf, |page, _, cx| page.follow(cx)).detach();
        let commands = PlaceCommands {
            put: Arc::new(|guest, spot| Ok(placed(&spf::stage(&StageCommand::Place { guest, spot })?))),
            reset: Arc::new(|_| Ok(Vec::new())),
        };
        let place = cx.new(|_| PlacePanel::new(commands).single());
        cx.subscribe_in(&place, window, |page, _, event: &PlaceEvent, window, cx| {
            page.spf.update(cx, |spf, _| spf.placed(event));
            if let PlaceEvent::Failed(error) = event {
                say::failed(error, window, cx);
            }
        })
        .detach();
        Self { state, spf, dressed: None, next: None, chosen: None, place }
    }

    /// Takes over who is there now.
    fn follow(&mut self, cx: &mut Context<Self>) {
        let spf = self.spf.read(cx);
        let guests = spf.stage.as_ref().map(|stage| (stage.called, placed(stage)));
        if let Some((called, places)) = guests {
            self.chosen = called.or(self.chosen).filter(|id| places.iter().any(|placed| placed.dancer == *id));
            let first = places.first().map(|placed| placed.dancer);
            let dancers = self.chosen.or(first).map(|id| (id, String::new())).into_iter().collect();
            self.place.update(cx, |panel, cx| panel.show(Standing { dancers, places, live: true }, cx));
        }
        cx.notify();
    }

    /// The switch of a part of the looks. The first one that goes on asks the player.
    fn master(&self, field: SpfField, settings: &SpfSettings, blocked: Option<&str>, cx: &App) -> SettingRow {
        let (on, accepted) = (settings.is_on(field), self.spf.read(cx).looks_accepted);
        let locked = settings.protected(field.file()).is_some();
        let spf = self.spf.clone();
        let switch = Switch::new(field.name(), on).disabled(locked).on_change(move |on: &bool, window, cx| {
            if accepted || !*on {
                return spf.update(cx, |spf, cx| spf.set(field, *on, window, cx));
            }
            let spf = spf.clone();
            looks::ask(window, cx, move |window, cx| spf.update(cx, |spf, cx| spf.accept(field, window, cx)));
        });
        let name = field.name();
        let row = SettingRow::new(name, text(&format!("{name}.{name}"))).disabled(locked).control(switch);
        match blocked.filter(|_| on) {
            Some(reason) => row.note(Tone::Info, spf::blocked(reason)),
            None => row,
        }
    }

    fn words(&self, field: SpfField, group: &str, words: &[&'static str], settings: &SpfSettings) -> SettingRow {
        let (chosen, locked) = (settings.word(field), settings.protected(field.file()).is_some());
        let choices = words.iter().map(|word| {
            let (spf, word) = (self.spf.clone(), *word);
            Chip::new(word, text(&format!("world.{group}.{word}"))).selected(chosen == word).disabled(locked).on_click(
                move |_, window, cx| spf.update(cx, |spf, cx| spf.set(field, SpfValue::from(word), window, cx)),
            )
        });
        SettingRow::new(field.name(), text(&format!("world.{}", field.name()))).stacked().control(chips().children(choices))
    }

    fn world(&self, settings: &SpfSettings, cx: &App) -> SettingGroup {
        let on = settings.is_on(SpfField::World);
        let world = self.spf.read(cx).world.as_ref();
        let blocked = world.and_then(|world| world.blocked.as_deref());
        let row = self.master(SpfField::World, settings, blocked, cx);
        let problem = world.filter(|world| on && world.blocked.is_none()).and_then(|world| world.problem.as_deref());
        let group = SettingGroup::new("").child(match problem {
            Some(problem) => row.note(Tone::Warning, spf::said::looks(problem)),
            None => row,
        });
        if !on {
            return group;
        }
        group
            .child(self.words(SpfField::WorldTime, "times", &TIMES, settings))
            .child(self.words(SpfField::WorldWeather, "weathers", &WEATHERS, settings))
    }

    fn outfits(&self, settings: &SpfSettings, roster: Option<&Roster>, tokens: &Tokens, cx: &mut Context<Self>) -> SettingGroup {
        let group = SettingGroup::new("").child(self.master(SpfField::Skins, settings, None, cx).description(text("skins.skinsHint")));
        if !settings.is_on(SpfField::Skins) {
            return group;
        }
        let Some(roster) = roster else { return group.child(Skeleton::new().height(px(58.)).corner(radius::CARD)) };
        let player = self.spf.read(cx).player.as_deref().and_then(|code| roster.called(code));
        let choosing = || roster.performers.iter().filter(|one| one.has_choice());
        let own = self.dressed.and_then(|pawn| roster.find(pawn));
        let Some(performer) = own.or(player).or_else(|| choosing().next()) else {
            let words = if roster.scanning { "skins.scanning" } else { "skins.emptyHint" };
            return group.child(div().py(px(10.)).text_color(tokens.fg2).child(text(words)));
        };
        let listed = choosing().chain((!performer.has_choice()).then_some(performer));
        let who = people("dressed", Some(performer.pawn), listed).on_change(cx.listener(|page, pawn: &i64, _, cx| {
            page.dressed = Some(*pawn);
            cx.notify();
        }));
        let (spf, pawn) = (self.spf.clone(), performer.pawn);
        let pick = move |skin: Option<i64>, window: &mut Window, cx: &mut App| {
            spf.update(cx, |spf, cx| spf.wear((pawn.to_string(), skin), window, cx));
        };
        let locked = settings.protected(SpfFile::Stage).is_some();
        let choices = match performer.has_choice() {
            true => looks::outfits(performer, settings.wear.get(&pawn).copied(), locked, pick),
            false => div().text_color(tokens.fg3).child(t!("desktop.spf.stage.onlyOwn", name = performer.name)),
        };
        group.child(
            div()
                .py(px(10.))
                .flex()
                .flex_col()
                .gap(px(10.))
                .child(who)
                .child(choices),
        )
    }

    /// Chooses somebody and calls them.
    fn call(&self, stage: Option<&StageState>, roster: &Roster, cx: &mut Context<Self>) -> Div {
        let next = self.next.and_then(|(pawn, skin)| Some((roster.find(pawn)?, skin)));
        let who = people("next", next.map(|(one, _)| one.pawn), roster.performers.iter())
            .placeholder(text("stage.who"))
            .on_change(cx.listener(|page, pawn: &i64, _, cx| {
                page.next = Some((*pawn, None));
                cx.notify();
            }));
        let is_full = stage.is_some_and(|stage| {
            // Those who did not come leave with the next call.
            let there = stage.guests.iter().filter(|guest| guest.state != Some(Arrival::Failed)).count();
            stage.most.is_some_and(|most| there >= most)
        });
        let ready = stage.is_some_and(|stage| stage.available != Some(false) && stage.blocked.is_none()) && !is_full;
        let outfit = next.filter(|(performer, _)| performer.has_choice()).map(|(performer, skin)| {
            let pawn = performer.pawn;
            let choices = Select::new("next-outfit", skin.or(performer.outfits.first().map(|outfit| outfit.id))).width(px(132.));
            performer
                .outfits
                .iter()
                .fold(choices, |choices, outfit| choices.option(outfit.id, outfit.name.clone()))
                .on_change(cx.listener(move |page, skin: &i64, _, cx| {
                    page.next = Some((pawn, Some(*skin)));
                    cx.notify();
                }))
        });
        let spf = self.spf.clone();
        let command = next.map(|(performer, skin)| StageCommand::Call { pawn: performer.pawn, skin });
        let call = Button::new("call", text("stage.call"))
            .primary()
            .icon(Lucide::UserPlus)
            .disabled(!ready || command.is_none())
            .when(is_full, |call| call.tooltip(text("stage.full")))
            .on_click(move |_, window, cx| {
                if let Some(command) = command.clone() {
                    spf.update(cx, |spf, cx| spf.command_stage(command, window, cx));
                }
            });
        div()
            .py(px(10.))
            .flex()
            .flex_wrap()
            .gap(px(8.))
            .child(div().flex_1().min_w(px(120.)).child(who))
            .children(outfit)
            .child(call)
    }

    fn command(&self, command: StageCommand) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let spf = self.spf.clone();
        move |_, window, cx| {
            cx.stop_propagation();
            spf.update(cx, |spf, cx| spf.command_stage(command.clone(), window, cx));
        }
    }

    fn guest(&self, guest: &Guest, chosen: bool, roster: Option<&Roster>, tokens: &Tokens, cx: &mut Context<Self>) -> ThumbRow {
        let performer = roster.and_then(|roster| roster.find(guest.pawn));
        let outfit = performer.zip(guest.skin).and_then(|(performer, skin)| performer.outfit(skin));
        let note = match guest.state {
            Some(Arrival::Failed) => {
                let reason = guest.problem.as_deref().map(spf::said::looks).unwrap_or_default();
                Some(t!("desktop.spf.stage.failed", reason = reason))
            }
            Some(Arrival::Pending) => Some(text("stage.pending")),
            _ => outfit.map(|outfit| outfit.name.clone()),
        };
        let (symbol, label) = match guest.hidden {
            true => (Lucide::EyeOff, "stage.show"),
            false => (Lucide::Eye, "stage.hide"),
        };
        let hide = IconButton::new("hide", symbol, text(label))
            .size(BUTTON)
            .active(guest.hidden)
            .disabled(!guest.is_there())
            .on_click(self.command(StageCommand::Hide { guest: guest.id, hidden: !guest.hidden }));
        let dismiss = IconButton::new("dismiss", Lucide::X, text("stage.dismiss"))
            .size(BUTTON)
            .on_click(self.command(StageCommand::Dismiss(Some(guest.id))));
        let id = guest.id;
        let buttons = div()
            .id(("guest-buttons", id as usize))
            .flex()
            .items_center()
            .when(guest.state == Some(Arrival::Pending), |buttons| buttons.child(Spinner::new().color(tokens.accent_text)))
            .child(hide)
            .child(dismiss);
        let row = ThumbRow::new(("guest", id as usize), name_of(roster, guest.pawn))
            .selected(chosen)
            .trailing(buttons)
            .on_click(cx.listener(move |page, _, _, cx| {
                page.chosen = Some(id);
                page.follow(cx);
            }));
        let row = match performer.and_then(|performer| performer.cover.as_ref()) {
            Some(cover) => row.picture(Picture::source(cover).focus(0.5, 0.1)),
            None => row.icon(Lucide::UsersRound),
        };
        match note {
            Some(note) => row.note(note),
            None => row,
        }
    }

    /// The pose, the face and the place of the chosen guest.
    fn arrangement(&self, guest: &Guest, tokens: &Tokens) -> Vec<AnyElement> {
        let id = guest.id;
        let steps = |name: &'static str, numbers: &[i64], now: Option<i64>, command: fn(u32, Option<i64>) -> StageCommand| {
            let spf = self.spf.clone();
            let steps = Stepper::new(name, now).option(None, text("stage.none"));
            let steps = numbers.iter().enumerate().fold(steps, |steps, (place, number)| {
                steps.option(Some(*number), t!("desktop.spf.stage.number", number = place + 1))
            });
            let steps = steps.on_change(move |number: &Option<i64>, window, cx| {
                spf.update(cx, |spf, cx| spf.command_stage(command(id, *number), window, cx));
            });
            (!numbers.is_empty()).then(|| SettingRow::new(name, text(&format!("stage.{name}"))).control(steps))
        };
        let pose = steps("pose", &guest.poses, guest.pose, |guest, pose| StageCommand::Pose { guest, pose });
        let emotion = steps("emotion", &guest.emotions, guest.emotion, |guest, emotion| StageCommand::Emotion { guest, emotion });
        // A body without poses does not turn its eyes either.
        let look = pose.is_some().then(|| {
            let spf = self.spf.clone();
            SettingRow::new("look", text("stage.look")).control(Switch::new("look", guest.looks).on_change(move |on: &bool, window, cx| {
                let command = StageCommand::Look { guest: id, on: *on };
                spf.update(cx, |spf, cx| spf.command_stage(command, window, cx));
            }))
        });
        // Without the game's photo mode a guest is a plain body.
        let plain = (pose.is_none() && guest.is_there())
            .then(|| div().py(px(10.)).text_size(text::SMALL).text_color(tokens.fg3).child(text("stage.plain")).into_any_element());
        let place = div().py(px(8.)).child(self.place.clone()).into_any_element();
        let plain = plain.into_iter().chain([place]);
        pose.into_iter().chain(emotion).chain(look).map(IntoElement::into_any_element).chain(plain).collect()
    }

    fn guests(&self, settings: &SpfSettings, roster: Option<&Roster>, tokens: &Tokens, cx: &mut Context<Self>) -> SettingGroup {
        let stage = self.spf.read(cx).stage.clone();
        let blocked = stage.as_ref().and_then(|stage| stage.blocked.as_deref());
        let group = SettingGroup::new("").child(self.master(SpfField::Stage, settings, blocked, cx));
        if !settings.is_on(SpfField::Stage) {
            return group;
        }
        let empty = Roster::default();
        let group = group.child(self.call(stage.as_ref(), roster.unwrap_or(&empty), cx));
        let Some(stage) = stage.filter(|stage| !stage.guests.is_empty()) else { return group };
        let chosen = self.chosen.and_then(|id| stage.guests.iter().find(|guest| guest.id == id)).unwrap_or(&stage.guests[0]);
        let rows = stage.guests.iter().map(|guest| {
            div().h(px(54.)).child(self.guest(guest, guest.id == chosen.id, roster, tokens, cx))
        });
        let rows = div().py(px(6.)).flex().flex_col().gap(px(2.)).children(rows.collect::<Vec<_>>());
        let ready = chosen.state != Some(Arrival::Failed);
        let all = (stage.guests.len() > 1).then(|| {
            div().py(px(8.)).flex().justify_end().child(
                Button::new("dismiss-all", text("stage.dismissAll"))
                    .small()
                    .ghost()
                    .icon(Lucide::UsersRound)
                    .on_click(self.command(StageCommand::Dismiss(None))),
            )
        });
        group.child(rows).children(ready.then(|| self.arrangement(chosen, tokens)).into_iter().flatten()).children(all)
    }
}

/// A list of characters with their faces.
fn people<'a>(id: &'static str, chosen: Option<i64>, all: impl Iterator<Item = &'a Performer>) -> Combobox<i64> {
    all.fold(Combobox::new(id, chosen).wide(), |people, performer| {
        let people = people.option(performer.pawn, performer.name.clone());
        match performer.cover.clone() {
            Some(cover) => people.picture(move || Picture::source(&cover).rounded(px(6.)).focus(0.5, 0.1)),
            None => people,
        }
    })
}

impl Render for StagePage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = cx.tokens().clone();
        let spf = self.spf.read(cx);
        let notice = spf.notice("world").or_else(|| spf.notice("stage"));
        let (settings, roster) = (spf.settings.clone(), spf.roster.clone());
        let body = match settings {
            None => placeholder(),
            Some(settings) => div()
                .flex()
                .flex_col()
                .gap(px(18.))
                .children(notice)
                .child(self.world(&settings, cx))
                .child(self.outfits(&settings, roster.as_deref(), &tokens, cx))
                .child(self.guests(&settings, roster.as_deref(), &tokens, cx))
                .into_any_element(),
        };
        chrome::page("spf-stage", Lucide::Theater, text("stage.title"), body, &self.state, cx)
    }
}
