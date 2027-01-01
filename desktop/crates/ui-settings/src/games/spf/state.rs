//! SPF as every page of it shows it: what is saved, what the running game says, and one way to change it.

use std::{collections::HashMap, time::Duration};

use qaqr_core::{
    api::{
        endfield::{CameraField, CameraSettings, CameraValue},
        games,
        install::ComponentSource,
        spf::{self, Applied, ControlStatus, Features, Saved, SpfField, SpfFile, SpfMode, SpfSettings, SpfStatus, SpfValue},
        spf::{SquadState, StageCommand, StageState, ViewCommand, ViewState, VoiceState, WearChange, WorldState},
    },
    error::Result,
    task,
};
use qaqr_ui::{label::Badge, looks, prelude::*};

use super::super::open_path;
use crate::{
    camera::CameraHost,
    outbox::{Delivery, Outbox, Sends, send},
    registry::{Head, groups},
    rows::FieldHost,
    status::Status,
};

/// How often the running game is asked while a page shows.
const LOOK: Duration = Duration::from_secs(2);
/// One message for a row of changes.
const SAVED: &str = "spf-saved";

pub fn text(key: &str) -> String {
    t!(format!("desktop.spf.{key}"))
}

/// What is on the disk.
#[derive(Clone, Debug)]
pub struct Held {
    pub status: SpfStatus,
    pub settings: SpfSettings,
    pub camera: CameraSettings,
    pub follows_language: bool,
    pub light_panel: bool,
    /// Nothing without the game.
    pub auto_hdr: Option<bool>,
    /// The player knows what the looks can mean for the account.
    pub looks_accepted: bool,
}

impl Held {
    fn read() -> Result<Self> {
        Ok(Self {
            status: games::spf_status(),
            settings: spf::settings(),
            camera: spf::camera(),
            follows_language: spf::follows_language(),
            light_panel: spf::light_panel(),
            auto_hdr: spf::auto_hdr().unwrap_or_default(),
            looks_accepted: spf::looks_accepted(),
        })
    }
}

/// SPF in the running game.
#[derive(Clone, Debug)]
pub struct Live {
    pub status: ControlStatus,
    pub features: Features,
    /// Nothing where the running SPF has no camera, or the game draws nothing yet.
    pub view: Option<ViewState>,
    /// The rest is asked for its own page alone.
    pub world: Option<WorldState>,
    pub voice: Option<VoiceState>,
    pub squad: Option<SquadState>,
    pub stage: Option<StageState>,
    /// Why characters do not show the outfits that were chosen, by their numbers.
    pub outfit_problems: HashMap<i64, String>,
}

/// A page with something of its own to ask the game for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Asks {
    #[default]
    Nothing,
    World,
    Squad,
    Stage,
}

/// Nothing without the game. The text says why a running one does not answer.
fn ask(page: Asks) -> Option<std::result::Result<Live, String>> {
    if !spf::is_running() {
        return None;
    }
    Some(match spf::live() {
        Ok((status, features)) => {
            let has = |of: Asks, word: &str| page == of && features.has(word);
            let problems = || {
                let errors = spf::errors().unwrap_or_default().errors;
                errors.iter().filter_map(|error| spf::said::outfit(&error.text)).collect()
            };
            Ok(Live {
                view: features.has("view").then(|| spf::view(&ViewCommand::State).ok()).flatten(),
                world: has(Asks::World, "world").then(|| spf::world().ok()).flatten(),
                voice: has(Asks::World, "voice").then(|| spf::voice().ok()).flatten(),
                squad: has(Asks::Squad, "squad").then(|| spf::squad().ok()).flatten(),
                stage: has(Asks::Stage, "stage").then(|| spf::stage(&StageCommand::State).ok()).flatten(),
                outfit_problems: has(Asks::Stage, "stage").then(problems).unwrap_or_default(),
                status,
                features,
            })
        }
        Err(error) => Err(error.to_string()),
    })
}

pub struct Spf {
    status: Entity<Status<Held>>,
    fields: Outbox<SpfField, Option<SpfValue>>,
    wear: Outbox<String, Option<i64>>,
    /// Raised by every change, so that a look at the files from before one does not turn it back.
    revision: u64,
    camera: Outbox<CameraField, CameraValue>,
    live: Option<std::result::Result<Live, String>>,
    shown: bool,
    asks: Asks,
    _look: Option<Task<()>>,
}

struct Shared(WeakEntity<Spf>);

impl Global for Shared {}

impl Spf {
    /// The state all pages share, for a page that is drawn again when it changes.
    pub fn of<P: 'static>(window: &mut Window, cx: &mut Context<P>) -> Entity<Self> {
        let kept = cx.try_global::<Shared>().and_then(|shared| shared.0.upgrade());
        let spf = kept.unwrap_or_else(|| {
            let spf = cx.new(|cx| Self {
                status: Status::new(&[ComponentSource::Spf], Held::read, window, cx),
                fields: Outbox::default(),
                wear: Outbox::default(),
                revision: 0,
                camera: Outbox::default(),
                live: None,
                shown: false,
                asks: Asks::Nothing,
                _look: None,
            });
            cx.set_global(Shared(spf.downgrade()));
            spf
        });
        cx.observe(&spf, |_, _, cx| cx.notify()).detach();
        spf
    }

    pub fn show(&mut self, shown: bool, cx: &mut Context<Self>) {
        self.show_and_ask(shown, Asks::Nothing, cx);
    }

    pub fn show_and_ask(&mut self, shown: bool, asks: Asks, cx: &mut Context<Self>) {
        (self.shown, self.asks) = (shown, asks);
        self.status.update(cx, |status, cx| status.show(shown, cx));
        if shown {
            self.look(cx);
        }
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.status.update(cx, |status, cx| status.refresh(cx));
    }

    /// Asks the game for the page that shows now, at once and then again and again.
    fn look(&mut self, cx: &mut Context<Self>) {
        let asks = self.asks;
        self._look = Some(cx.spawn(async move |this, cx| {
            while let Ok(revision) = this.read_with(cx, |this, _| this.revision) {
                // Keys in the game change the files of these pages, too.
                let read = move || {
                    let live = ask(asks);
                    let follows = live.is_some() && asks != Asks::Nothing;
                    Ok((live, follows.then(spf::settings)))
                };
                let (live, settings) = task::attempt(read).await.unwrap_or_default();
                let go_on = this.update(cx, |this, cx| {
                    this.live = live;
                    if let Some(settings) = settings {
                        this.follow(settings, revision, cx);
                    }
                    cx.notify();
                    this.shown
                });
                if !go_on.unwrap_or(false) {
                    break;
                }
                cx.background_executor().timer(LOOK).await;
            }
        }));
    }

    pub fn held<'a>(&self, cx: &'a App) -> Option<&'a Held> {
        self.status.read(cx).value()
    }

    pub fn live(&self) -> Option<&Live> {
        self.live.as_ref()?.as_ref().ok()
    }

    /// The running game has a command.
    pub fn can(&self, word: &str) -> bool {
        self.live().is_some_and(|live| live.features.has(word))
    }

    pub fn is_running(&self) -> bool {
        self.live.is_some()
    }

    /// Why the running game does not answer.
    pub fn silence(&self) -> Option<&str> {
        self.live.as_ref()?.as_ref().err().map(String::as_str)
    }

    /// Takes over what the game wrote into the files.
    fn follow(&mut self, settings: SpfSettings, revision: u64, cx: &mut Context<Self>) {
        let is_sending = self.fields.is_sending() || self.wear.is_sending();
        if revision == self.revision && !is_sending && self.held(cx).is_some_and(|held| held.settings != settings) {
            self.change(cx, |held| held.settings = settings);
        }
    }

    fn change(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Held)) {
        self.status.update(cx, |status, cx| {
            if let Some(mut held) = status.value().cloned() {
                change(&mut held);
                status.publish(held, cx);
            }
        });
    }

    pub fn set(&mut self, field: SpfField, value: impl Into<SpfValue>, cx: &mut Context<Self>) {
        send(self, [(field, Some(value.into()))], cx);
    }

    pub fn set_all(&mut self, changes: Vec<(SpfField, Option<SpfValue>)>, cx: &mut Context<Self>) {
        send(self, changes, cx);
    }

    /// Dresses characters. `None` gives one its own outfit back.
    pub fn wear(&mut self, changes: Vec<WearChange>, cx: &mut Context<Self>) {
        send(self, changes, cx);
    }

    /// The switch of a part of the looks, which says what keeps it from its work in the running game. The first one
    /// that is switched on asks the player.
    pub fn master(this: &Entity<Self>, field: SpfField, blocked: Option<&str>, cx: &App) -> Option<SettingRow> {
        let held = this.read(cx).held(cx)?;
        let (on, accepted) = (held.settings.is_on(field), held.looks_accepted);
        let locked = held.settings.protected(field.file()).is_some();
        let spf = this.downgrade();
        let switch = Switch::new(field.name(), on).disabled(locked).on_change(move |on: &bool, window, cx| {
            if accepted || !*on {
                let _ = spf.update(cx, |spf, cx| spf.set(field, *on, cx));
                return;
            }
            let spf = spf.clone();
            looks::ask(window, cx, move |_, cx| {
                let _ = spf.update(cx, |spf, cx| {
                    spf.change(cx, |held| held.looks_accepted = true);
                    let work = move || spf::accept_looks().and_then(|()| spf::set(&[(field, Some(true.into()))]));
                    spf.run(work, |saved| Some(Self::told(&saved.applied)), cx);
                });
            });
        });
        let name = field.name();
        let row = SettingRow::new(name, text(&format!("{name}.{name}"))).disabled(locked).control(switch);
        let hint = format!("desktop.spf.{name}.{name}Hint");
        let row = row.when(qaqr_core::i18n::exists(&hint), |row| row.description(t!(hint)));
        Some(match blocked.filter(|_| on) {
            Some(reason) => {
                let tone = if matches!(reason, "unsupported" | "failed") { Tone::Warning } else { Tone::Info };
                row.note(tone, spf::blocked(reason))
            }
            None => row,
        })
    }

    /// Runs what is no plain setting, says how it went and reads everything again.
    pub fn run<T: Send + 'static>(
        &mut self,
        work: impl FnOnce() -> Result<T> + Send + 'static,
        said: impl FnOnce(T) -> Option<Toast> + 'static,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let answer = task::attempt(work).await;
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok(answer) => {
                        if let Some(toast) = said(answer) {
                            toast.key(SAVED).show(cx);
                        }
                    }
                    Err(error) => Toast::error(&error).key(SAVED).show(cx),
                }
                this.refresh(cx);
            });
        })
        .detach();
    }

    /// Says how a change went. A running game has it at once.
    pub fn told(applied: &Applied) -> Toast {
        if let Some(problem) = applied.errors.first() {
            let words = t!("desktop.spf.notes.refused", file = problem.file, text = problem.text);
            return Toast::new(words).warning();
        }
        match (&applied.note, applied.applied) {
            (Some(note), _) => Toast::new(note.clone()).info(),
            (None, true) => Toast::new(text("applied")).success(),
            (None, false) => Toast::new(text("saved")).success(),
        }
    }

    fn delivered_with<T>(&mut self, answer: Result<Saved<T>>, cx: &mut Context<Self>, keep: impl FnOnce(&mut Held, T)) {
        self.revision += 1;
        match answer {
            Ok(saved) => {
                Self::told(&saved.applied).key(SAVED).show(cx);
                self.change(cx, |held| keep(held, saved.settings));
            }
            Err(error) => {
                Toast::error(&error).key(SAVED).show(cx);
                // The controls go back to what is saved.
                self.refresh(cx);
            }
        }
        cx.notify();
    }

    /// The bar of a page, which says when changes go to a running game.
    pub fn bar(this: &Entity<Self>, head: Head, page: &str, cx: &App) -> Head {
        let head = head.description(text(&format!("pages.{page}Summary")));
        match this.read(cx).live() {
            Some(_) => head.action(Badge::new(text("connected")).tone(Tone::Success)),
            None => head,
        }
    }

    /// What keeps the settings of these files from the game, with what helps.
    pub fn notes(this: &Entity<Self>, files: &[SpfFile], cx: &App) -> Option<AnyElement> {
        let spf = this.read(cx);
        let Held { status, settings, .. } = spf.held(cx)?;
        let mut notes = Vec::new();
        let mode = |id: &'static str, label: String, mode: SpfMode| {
            let spf = this.downgrade();
            Button::new(id, label).small().on_click(move |_, _, cx| {
                let done = |()| Some(Toast::new(text("mode.saved")).success());
                let _ = spf.update(cx, |spf, cx| spf.run(move || games::spf_set_mode(mode), done, cx));
            })
        };
        // What is switched on here brings SPF along by itself.
        let looks: Vec<&str> = files.iter().filter_map(|file| file.looks()).collect();
        let is_idle = looks.is_empty() && !(status.needed || status.controller || status.features || status.running);
        match status.mode {
            SpfMode::Off if !spf.is_running() => notes.push(
                Notice::new(Tone::Warning, text("notes.off")).action(mode("turn-on", text("notes.turnOn"), SpfMode::Auto)),
            ),
            SpfMode::Auto if is_idle => notes.push(
                Notice::new(Tone::Info, text("notes.idle")).action(mode("always", text("notes.always"), SpfMode::Always)),
            ),
            _ => {}
        }
        if status.old || status.old_looks && !looks.is_empty() {
            let update = Button::new("update", text("notes.update"))
                .small()
                .on_click(|_, _, cx| session::open(Route::GameSettings(Some("pak".into())), cx));
            notes.push(Notice::new(Tone::Info, text("notes.old")).action(update));
        } else if spf.live().is_some_and(|live| live.features.is_old() || looks.iter().any(|word| !live.features.has(word))) {
            notes.push(Notice::new(Tone::Info, text("notes.oldInGame")));
        }
        if let Some(silence) = spf.silence() {
            notes.push(Notice::new(Tone::Warning, silence.to_owned()));
        }
        for file in files {
            if let Some(reason) = settings.protected(*file) {
                let folder = status.folder.clone();
                let open = Button::new(SharedString::from(file.name()), text("notes.openFolder"))
                    .small()
                    .on_click(move |_, _, cx| open_path(&folder, cx));
                notes.push(Notice::new(Tone::Warning, reason.to_owned()).action(open));
            }
        }
        for problem in settings.problems.iter().filter(|problem| files.iter().any(|file| file.name() == problem.file)) {
            let line = problem.line.unwrap_or_default();
            // SPF reads the rest of its own file, but refuses one of a feature as a whole.
            let key = if problem.file == SpfFile::Main.name() { "problem" } else { "refusedFile" };
            let key = format!("desktop.spf.notes.{key}");
            let words = t!(key, file = problem.file, line = line, text = problem.text);
            let (spf, field, wear) = (this.downgrade(), problem.field, problem.wear.clone());
            let repair = Button::new(SharedString::from(format!("repair-{}", problem.text)), text("notes.repair"))
                .small()
                .on_click(move |_, _, cx| {
                    let _ = spf.update(cx, |spf, cx| match &wear {
                        Some(pawn) => spf.wear(vec![(pawn.clone(), None)], cx),
                        None => spf.set_all(field.map(|field| (field, None)).into_iter().collect(), cx),
                    });
                });
            notes.push(Notice::new(Tone::Warning, words).action(repair));
        }
        (!notes.is_empty()).then(|| div().flex().flex_col().gap(px(8.)).children(notes).into_any_element())
    }

    /// What a page shows before anything was read.
    pub fn instead(this: &Entity<Self>, cx: &App) -> Option<AnyElement> {
        let status = this.read(cx).status.read(cx);
        if status.value().is_some() {
            return None;
        }
        Some(match status.failure() {
            Some(failure) => failure.into_any_element(),
            None => groups().child(super::super::placeholder_rows(6)).into_any_element(),
        })
    }
}

impl Sends<SpfField, Option<SpfValue>> for Spf {
    /// Also whether the panel follows the language of this program.
    type Answer = (Saved<SpfSettings>, bool);

    fn outbox(&mut self) -> &mut Outbox<SpfField, Option<SpfValue>> {
        &mut self.fields
    }
    fn deliver(&self) -> Delivery<SpfField, Option<SpfValue>, Self::Answer> {
        Box::new(|changes| Ok((spf::set(&changes)?, spf::follows_language())))
    }
    fn delivered(&mut self, answer: Result<Self::Answer>, cx: &mut Context<Self>) {
        let answer = answer.map(|(saved, follows)| Saved { settings: (saved.settings, follows), applied: saved.applied });
        self.delivered_with(answer, cx, |held, (settings, follows)| {
            held.settings = settings;
            held.follows_language = follows;
        });
    }
}

impl Sends<String, Option<i64>> for Spf {
    type Answer = Saved<SpfSettings>;

    fn outbox(&mut self) -> &mut Outbox<String, Option<i64>> {
        &mut self.wear
    }
    fn deliver(&self) -> Delivery<String, Option<i64>, Self::Answer> {
        Box::new(|changes| spf::set_all(&[], &changes))
    }
    fn delivered(&mut self, answer: Result<Self::Answer>, cx: &mut Context<Self>) {
        self.delivered_with(answer, cx, |held, settings| held.settings = settings);
    }
}

impl Sends<CameraField, CameraValue> for Spf {
    type Answer = Saved<CameraSettings>;

    fn outbox(&mut self) -> &mut Outbox<CameraField, CameraValue> {
        &mut self.camera
    }
    fn deliver(&self) -> Delivery<CameraField, CameraValue, Self::Answer> {
        Box::new(|changes| spf::set_camera(&changes))
    }
    fn delivered(&mut self, answer: Result<Self::Answer>, cx: &mut Context<Self>) {
        self.delivered_with(answer, cx, |held, camera| held.camera = camera);
    }
}

impl FieldHost for Spf {
    type Field = SpfField;
    type Value = SpfValue;
    type Settings = SpfSettings;
    const TEXTS: &'static str = "desktop.spf";

    fn key(field: SpfField) -> &'static str {
        field.name()
    }
    fn is_on(settings: &SpfSettings, field: SpfField) -> bool {
        settings.is_on(field)
    }
    fn number(settings: &SpfSettings, field: SpfField) -> Option<f64> {
        settings.number(field)
    }
    fn word(settings: &SpfSettings, field: SpfField) -> String {
        settings.word(field)
    }
    fn is_locked(settings: &SpfSettings, field: SpfField) -> bool {
        settings.protected(field.file()).is_some()
    }
    fn set_field(&mut self, field: SpfField, value: SpfValue, cx: &mut Context<Self>) {
        self.set(field, value, cx);
    }
}

impl CameraHost for Spf {
    const TEXTS: &'static [&'static str] = &["desktop.spf.camera", "settings.efmr.camera"];
    const KEYS: &'static str = "spf-hotkeys:camera";
    const SCALES_FOV: bool = true;

    fn shared<P: 'static>(window: &mut Window, cx: &mut Context<P>) -> Entity<Self> {
        Self::of(window, cx)
    }
    fn watch(&mut self, shown: bool, cx: &mut Context<Self>) {
        self.show(shown, cx);
    }
    fn bar(this: &Entity<Self>, head: Head, cx: &App) -> Head {
        Self::bar(this, head, "camera", cx)
    }
    fn instead(this: &Entity<Self>, cx: &App) -> Option<AnyElement> {
        Self::instead(this, cx)
    }
    fn above(this: &Entity<Self>, cx: &App) -> Vec<AnyElement> {
        let flight = flight(this, cx).map(IntoElement::into_any_element);
        Self::notes(this, &[SpfFile::View], cx).into_iter().chain(flight).collect()
    }
    fn camera(&self, cx: &App) -> Option<CameraSettings> {
        Some(self.held(cx)?.camera.clone())
    }
    fn set_camera(&mut self, changes: Vec<(CameraField, CameraValue)>, cx: &mut Context<Self>) {
        send(self, changes, cx);
    }
    fn protected(&self, cx: &App) -> String {
        // The notes above already say what is wrong with the file as a whole.
        let whole = self.held(cx).is_some_and(|held| held.settings.protected(SpfFile::View).is_some());
        text(if whole { "camera.viewOnly" } else { "camera.cameraProtected" })
    }
    fn key_name(key: &str) -> String {
        spf::key_label(key)
    }
}

/// The camera in the running game.
fn flight(this: &Entity<Spf>, cx: &App) -> Option<SettingGroup> {
    let view = this.read(cx).live()?.view.clone()?;
    let camera = &view.camera;
    let state = match (camera.on, camera.available) {
        (true, _) if camera.mode == spf::CameraMode::Held => text("camera.held"),
        (true, _) => text("camera.flying"),
        (false, true) => text("camera.ready"),
        (false, false) => text(&format!("camera.blocked.{}", camera.blocked.name())),
    };
    let frames = (camera.keyframes > 0).then(|| t!("desktop.spf.camera.keyframes", count = camera.keyframes));
    let words = std::iter::once(state).chain(frames).collect::<Vec<_>>().join(" · ");
    let command = |id: &'static str, label: String, command: ViewCommand| {
        let spf = this.downgrade();
        Button::new(id, label).small().on_click(move |_, _, cx| {
            let command = command.clone();
            let _ = spf.update(cx, |spf, cx| spf.view(command, cx));
        })
    };
    let row = SettingRow::new("in-game", text("camera.state")).description(words);
    let row = match camera.on {
        true => row
            .control(command("camera-reset", t!("settings.efmrKeys.camera.reset"), ViewCommand::ResetCamera))
            .control(command("camera-land", text("camera.land"), ViewCommand::CameraOff)),
        false => row.control(
            command("camera-off", text("camera.takeOff"), ViewCommand::CameraOn).disabled(!camera.available),
        ),
    };
    Some(SettingGroup::new("").child(row))
}

impl Spf {
    /// Has the stage of the running game change, which answers with how it is then.
    pub fn stage(&mut self, command: StageCommand, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let answer = task::attempt(move || spf::stage(&command)).await;
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok(stage) => {
                        if let Some(Ok(live)) = &mut this.live {
                            live.stage = Some(stage);
                        }
                    }
                    Err(error) => Toast::error(&error).key(SAVED).show(cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Uses the view of the running game, which answers with how it is then.
    pub fn view(&mut self, command: ViewCommand, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let answer = task::attempt(move || spf::view(&command)).await;
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok(view) => {
                        if let Some(Ok(live)) = &mut this.live {
                            live.view = Some(view);
                        }
                    }
                    Err(error) => Toast::error(&error).key(SAVED).show(cx),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
