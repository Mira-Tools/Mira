//! The engine as every page of it shows it: what is saved, what the running game says, and one way to change it.

use std::time::Duration;

use qaqr_core::{
    api::{
        engine::{
            self, Applied, Backend, CameraCommand, CameraField, CameraSettings, CameraState, CameraValue, EngineField, EngineFile,
            EngineSettings, EngineStatus, EngineValue, Placed, Saved,
        },
        endfield::CameraAction,
        install::ComponentSource,
        spf::ControlStatus,
    },
    error::Result,
    task,
};
use qaqr_ui::prelude::*;

use super::super::{importer::importer_name, open_path};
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
const SAVED: &str = "engine-saved";

pub fn text(key: &str) -> String {
    t!(format!("desktop.engine.{key}"))
}

/// Leads to the page of the keys.
pub fn keys_button() -> Button {
    Button::new("open-keys", t!("settings.efmr.openKeys"))
        .small()
        .icon(Lucide::Keyboard)
        .on_click(|_, _, cx| session::open(Route::GameSettings(Some("loader-hotkeys".into())), cx))
}

/// Leads to the page with the versions.
pub fn versions_button(label: String) -> Button {
    Button::new("open-versions", label)
        .small()
        .on_click(|_, _, cx| session::open(Route::GameSettings(Some("loader-components".into())), cx))
}

/// What is on the disk.
#[derive(Clone, Debug)]
pub struct Held {
    pub status: EngineStatus,
    pub settings: EngineSettings,
    pub camera: CameraSettings,
}

fn read(game_id: &str) -> Result<Held> {
    Ok(Held {
        status: engine::status(game_id).unwrap_or_default(),
        settings: engine::settings(game_id),
        camera: engine::camera(game_id),
    })
}

/// The engine in the running game.
#[derive(Clone, Debug)]
pub struct Live {
    pub status: ControlStatus,
    /// Nothing where the camera has no settings or is not in this build.
    pub camera: Option<CameraState>,
}

impl Live {
    pub fn can(&self, word: &str) -> bool {
        self.status.features.iter().flatten().any(|known| known == word)
    }
}

/// Nothing without the game. The text says why a running one does not answer.
fn ask(game_id: &str) -> Option<std::result::Result<Live, String>> {
    if !engine::is_running(game_id) {
        return None;
    }
    Some(match engine::live(game_id) {
        Ok(status) => {
            let mut live = Live { status, camera: None };
            if live.can("camera") {
                live.camera = engine::use_camera(game_id, CameraCommand::State).ok();
            }
            Ok(live)
        }
        Err(error) => Err(error.to_string()),
    })
}

/// Says how a change went. A running game has it at once.
pub fn told(applied: &Applied) -> Toast {
    match (&applied.note, applied.applied) {
        (Some(note), _) => Toast::new(note.clone()).info(),
        (None, true) => Toast::new(text("applied")).success(),
        (None, false) => Toast::new(text("saved")).success(),
    }
}

pub struct Engine {
    pub game_id: String,
    status: Entity<Status<Held>>,
    fields: Outbox<EngineField, Option<EngineValue>>,
    camera: Outbox<CameraField, CameraValue>,
    live: Option<std::result::Result<Live, String>>,
    shown: bool,
    looking: bool,
}

struct Shared(WeakEntity<Engine>);

impl Global for Shared {}

impl Engine {
    /// The state all pages of the current game share, for a page that is drawn again when it changes.
    pub fn of<P: 'static>(window: &mut Window, cx: &mut Context<P>) -> Entity<Self> {
        let game_id = cx.session().read(cx).game().map(|game| game.id.clone()).unwrap_or_default();
        let kept = cx.try_global::<Shared>().and_then(|shared| shared.0.upgrade());
        let engine = kept.filter(|kept| kept.read(cx).game_id == game_id).unwrap_or_else(|| {
            let engine = cx.new(|cx| {
                let id = game_id.clone();
                let sources = &[ComponentSource::Importer, ComponentSource::Dx12];
                Self {
                    status: Status::new(sources, move || read(&id), window, cx),
                    game_id,
                    fields: Outbox::default(),
                    camera: Outbox::default(),
                    live: None,
                    shown: false,
                    looking: false,
                }
            });
            cx.set_global(Shared(engine.downgrade()));
            engine
        });
        cx.observe(&engine, |_, _, cx| cx.notify()).detach();
        engine
    }

    pub fn show(&mut self, shown: bool, cx: &mut Context<Self>) {
        self.shown = shown;
        self.status.update(cx, |status, cx| status.show(shown, cx));
        if shown {
            self.look(cx);
        }
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.status.update(cx, |status, cx| status.refresh(cx));
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.looking, true) {
            return;
        }
        let game_id = self.game_id.clone();
        cx.spawn(async move |this, cx| {
            loop {
                let id = game_id.clone();
                let live = task::attempt(move || Ok(ask(&id))).await.unwrap_or_default();
                let go_on = this.update(cx, |this, cx| {
                    this.live = live;
                    this.looking = this.shown;
                    cx.notify();
                    this.shown
                });
                if !go_on.unwrap_or(false) {
                    break;
                }
                cx.background_executor().timer(LOOK).await;
            }
        })
        .detach();
    }

    pub fn held<'a>(&self, cx: &'a App) -> Option<&'a Held> {
        self.status.read(cx).value()
    }

    pub fn live(&self) -> Option<&Live> {
        self.live.as_ref()?.as_ref().ok()
    }

    /// The running game has a feature.
    pub fn can(&self, word: &str) -> bool {
        self.live().is_some_and(|live| live.can(word))
    }

    pub fn is_running(&self) -> bool {
        self.live.is_some()
    }

    fn change(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Held)) {
        self.status.update(cx, |status, cx| {
            if let Some(mut held) = status.value().cloned() {
                change(&mut held);
                status.publish(held, cx);
            }
        });
    }

    pub fn set(&mut self, field: EngineField, value: impl Into<EngineValue>, cx: &mut Context<Self>) {
        send(self, [(field, Some(value.into()))], cx);
    }

    /// Goes back to the engine's own.
    pub fn unset(&mut self, field: EngineField, cx: &mut Context<Self>) {
        send(self, [(field, None)], cx);
    }

    /// Where the stage and dancers stand after a move.
    pub fn placed(&mut self, places: Vec<Placed>, cx: &mut Context<Self>) {
        self.change(cx, |held| held.settings.places = places);
        cx.notify();
    }

    /// Runs what is no plain setting, says how it went and reads everything again. `said` may use this entity.
    pub fn run<T: Send + 'static>(
        &mut self,
        work: impl FnOnce(&str) -> Result<T> + Send + 'static,
        said: impl FnOnce(T, &mut App) -> Option<Toast> + 'static,
        cx: &mut Context<Self>,
    ) {
        let game_id = self.game_id.clone();
        cx.spawn(async move |this, cx| {
            let answer = task::attempt(move || work(&game_id)).await;
            cx.update(|cx| {
                let toast = match answer {
                    Ok(answer) => said(answer, cx),
                    Err(error) => Some(Toast::error(&error)),
                };
                if let Some(toast) = toast {
                    toast.key(SAVED).show(cx);
                }
            });
            let _ = this.update(cx, |this, cx| this.refresh(cx));
        })
        .detach();
    }

    fn delivered_with<T>(&mut self, answer: Result<Saved<T>>, cx: &mut Context<Self>, keep: impl FnOnce(&mut Held, T)) {
        match answer {
            Ok(saved) => {
                told(&saved.applied).key(SAVED).show(cx);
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

    /// What keeps the settings of these files from the game, with what helps. `word` is what a running game calls it.
    pub fn notes(this: &Entity<Self>, files: &[EngineFile], word: &str, cx: &App) -> Option<AnyElement> {
        let engine = this.read(cx);
        let Held { status, settings, .. } = engine.held(cx)?;
        let mut notes = Vec::new();
        let is_open = settings.is_on(EngineField::ControlPipe);
        if engine.live().is_some_and(|live| !word.is_empty() && !live.can(word)) {
            notes.push(Notice::new(Tone::Info, text("notes.oldInGame")));
        } else if let Some(Err(silence)) = &engine.live
            && is_open
        {
            notes.push(Notice::new(Tone::Info, silence.clone()));
        }
        if !is_open && status.support.control {
            let engine = this.downgrade();
            let open = Button::new("open-channel", text("notes.open")).small().on_click(move |_, _, cx| {
                let _ = engine.update(cx, |engine, cx| engine.set(EngineField::ControlPipe, true, cx));
            });
            notes.push(Notice::new(Tone::Warning, text("notes.closed")).action(open));
        }
        for file in files {
            if let Some(reason) = settings.protected_file(*file) {
                let folder = status.folder.clone();
                let open = Button::new(SharedString::from(file.name()), text("notes.openFolder"))
                    .small()
                    .on_click(move |_, _, cx| open_path(&folder, cx));
                notes.push(Notice::new(Tone::Warning, reason.to_owned()).action(open));
            }
        }
        for problem in settings.problems.iter().filter(|problem| files.contains(&problem.file)) {
            // The engine reads the rest of some files, and refuses others as a whole.
            let key = match problem.file {
                EngineFile::Display | EngineFile::Stage | EngineFile::Options => "desktop.engine.notes.strict",
                // And of this one a section, or all of it.
                EngineFile::Game => "desktop.engine.notes.part",
                _ => "desktop.engine.notes.problem",
            };
            let words = t!(key, file = problem.file.name(), line = problem.line, text = problem.text);
            let notice = Notice::new(Tone::Warning, words);
            let id = SharedString::from(format!("repair-{}-{}", problem.file.name(), problem.line));
            notes.push(match problem.field {
                Some(field) => {
                    let engine = this.downgrade();
                    notice.action(Button::new(id, text("notes.repair")).small().on_click(move |_, _, cx| {
                        let _ = engine.update(cx, |engine, cx| send(engine, [(field, None)], cx));
                    }))
                }
                None => {
                    let folder = status.folder.clone();
                    let open = move |_: &ClickEvent, _: &mut Window, cx: &mut App| open_path(&folder, cx);
                    notice.action(Button::new(id, text("notes.openFolder")).small().on_click(open))
                }
            });
        }
        (!notes.is_empty()).then(|| div().flex().flex_col().gap(px(8.)).children(notes).into_any_element())
    }

    /// What a page shows before anything was read, and while nothing on it would do anything. `has` tells whether the
    /// build for the next start can do it, and `word` is what a running one calls it.
    pub fn instead(this: &Entity<Self>, has: fn(&EngineStatus) -> bool, word: &str, cx: &App) -> Option<AnyElement> {
        let engine = this.read(cx);
        let status = engine.status.read(cx);
        let held = match (status.value(), status.failure()) {
            (Some(held), _) => &held.status,
            (None, Some(failure)) => return Some(failure.into_any_element()),
            (None, None) => return Some(groups().child(super::super::placeholder_rows(6)).into_any_element()),
        };
        let missing = |name: &str| {
            let words = t!("desktop.engine.notes.notInstalled", name = name);
            EmptyState::new(Lucide::PackageOpen, words).action(versions_button(text("notes.install")).primary())
        };
        let importer = importer_name(&engine.game_id);
        let state = if !held.installed {
            missing(importer)
        } else if !held.located {
            let locate = Button::new("locate-game", text("notes.locate")).small().primary();
            EmptyState::new(Lucide::FolderSearch, text("notes.gameMissing"))
                .action(locate.on_click(|_, _, cx| session::open(Route::GameSettings(Some("game-paths".into())), cx)))
        } else if !held.loadable {
            missing(if held.backend == Backend::Dx12 { "WWMI-DX12" } else { importer })
        } else if !has(held) && !engine.can(word) {
            EmptyState::new(Lucide::CircleArrowUp, text("notes.old"))
                .detail(text("notes.oldHint"))
                .action(versions_button(text("notes.update")).primary())
        } else {
            return None;
        };
        Some(state.into_any_element())
    }

    /// Uses the free camera of the running game, which answers with how it is then.
    pub fn use_camera(&mut self, command: CameraCommand, cx: &mut Context<Self>) {
        let game_id = self.game_id.clone();
        cx.spawn(async move |this, cx| {
            let answer = task::attempt(move || engine::use_camera(&game_id, command)).await;
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok(camera) => {
                        if let Some(Ok(live)) = &mut this.live {
                            live.camera = Some(camera);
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

impl Sends<EngineField, Option<EngineValue>> for Engine {
    type Answer = Saved<EngineSettings>;

    fn outbox(&mut self) -> &mut Outbox<EngineField, Option<EngineValue>> {
        &mut self.fields
    }
    fn deliver(&self) -> Delivery<EngineField, Option<EngineValue>, Self::Answer> {
        let game_id = self.game_id.clone();
        Box::new(move |changes| engine::set(&game_id, &changes))
    }
    fn delivered(&mut self, answer: Result<Self::Answer>, cx: &mut Context<Self>) {
        self.delivered_with(answer, cx, |held, settings| held.settings = settings);
    }
}

impl Sends<CameraField, CameraValue> for Engine {
    type Answer = Saved<CameraSettings>;

    fn outbox(&mut self) -> &mut Outbox<CameraField, CameraValue> {
        &mut self.camera
    }
    fn deliver(&self) -> Delivery<CameraField, CameraValue, Self::Answer> {
        let game_id = self.game_id.clone();
        Box::new(move |changes| engine::set_camera(&game_id, &changes))
    }
    fn delivered(&mut self, answer: Result<Self::Answer>, cx: &mut Context<Self>) {
        self.delivered_with(answer, cx, |held, camera| held.camera = camera);
    }
}

impl FieldHost for Engine {
    type Field = EngineField;
    type Value = EngineValue;
    type Settings = EngineSettings;
    const TEXTS: &'static str = "desktop.engine";

    fn key(field: EngineField) -> &'static str {
        field.name()
    }
    fn is_on(settings: &EngineSettings, field: EngineField) -> bool {
        settings.is_on(field)
    }
    fn number(settings: &EngineSettings, field: EngineField) -> Option<f64> {
        match settings.get(field) {
            EngineValue::Number(number) => Some(number),
            _ => None,
        }
    }
    fn word(settings: &EngineSettings, field: EngineField) -> String {
        settings.word(field)
    }
    fn is_locked(settings: &EngineSettings, field: EngineField) -> bool {
        settings.protected(field).is_some()
    }
    fn set_field(&mut self, field: EngineField, value: EngineValue, cx: &mut Context<Self>) {
        self.set(field, value, cx);
    }
}

impl CameraHost for Engine {
    const TEXTS: &'static [&'static str] = &["desktop.engine.camera", "settings.efmr.camera"];
    const KEYS: &'static str = "loader-hotkeys";
    const SCALES_FOV: bool = false;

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
        Self::instead(this, |status| status.support.camera, "camera", cx)
    }
    fn above(this: &Entity<Self>, cx: &App) -> Vec<AnyElement> {
        let notes = Self::notes(this, &[], "camera", cx);
        notes.into_iter().chain(flight(this, cx).map(IntoElement::into_any_element)).collect()
    }
    fn camera(&self, cx: &App) -> Option<CameraSettings> {
        Some(self.held(cx)?.camera.clone())
    }
    fn shares_pad(&self, cx: &App) -> bool {
        self.held(cx).is_some_and(|held| held.status.backend == Backend::Dx12)
    }
    fn set_camera(&mut self, changes: Vec<(CameraField, CameraValue)>, cx: &mut Context<Self>) {
        send(self, changes, cx);
    }
    fn protected(&self, _: &App) -> String {
        text("camera.cameraProtected")
    }
    fn key_name(key: &str) -> String {
        engine::key_label(key)
    }
}

/// How the camera of the running game is, in words, and whether it can be used.
pub fn camera_words(camera: &CameraState) -> (String, bool) {
    match camera {
        CameraState { enabled: false, .. } => (text("camera.disabled"), false),
        CameraState { ready: false, .. } => (text("camera.waiting"), false),
        CameraState { on: true, held: true, .. } => (text("camera.held"), true),
        CameraState { on: true, pose: true, .. } => (text("camera.posed"), true),
        CameraState { on: true, beyond: true, .. } => (text("camera.beyond"), true),
        CameraState { on: true, away, .. } => (t!("desktop.engine.camera.flying", away = format!("{away:.1}")), true),
        _ => (text("camera.ready"), true),
    }
}

/// The camera in the running game.
fn flight(this: &Entity<Engine>, cx: &App) -> Option<SettingGroup> {
    let camera = this.read(cx).live()?.camera.clone()?;
    let (state, usable) = camera_words(&camera);
    let frames = (camera.keyframes > 0).then(|| t!("desktop.engine.camera.keyframes", count = camera.keyframes));
    let words = std::iter::once(state).chain(frames).collect::<Vec<_>>().join(" · ");
    let command = |id: &'static str, label: String, command: CameraCommand| {
        let engine = this.downgrade();
        Button::new(id, label).small().on_click(move |_, _, cx| {
            let _ = engine.update(cx, |engine, cx| engine.use_camera(command, cx));
        })
    };
    let row = SettingRow::new("in-game", text("camera.state")).description(words);
    let row = match camera.on {
        true => row
            .control(command("camera-reset", engine::camera_label(CameraAction::Reset), CameraCommand::Reset))
            .control(command("camera-land", text("camera.land"), CameraCommand::Off)),
        false => row.control(command("camera-off", text("camera.takeOff"), CameraCommand::On).disabled(!usable)),
    };
    Some(SettingGroup::new("").child(row))
}
