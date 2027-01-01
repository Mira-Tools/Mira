//! SPF as every page of it shows it: what is saved, what the running game says, and one way to change it.

use std::time::Duration;

use qaqr_core::{
    api::{
        endfield::{CameraField, CameraSettings, CameraValue},
        games,
        install::ComponentSource,
        spf::{self, Applied, ControlStatus, Features, Saved, SpfField, SpfFile, SpfMode, SpfSettings, SpfStatus, SpfValue},
        spf::{ViewCommand, ViewState},
    },
    error::Result,
    task,
};
use qaqr_ui::{label::Badge, prelude::*};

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
}

/// Nothing without the game. The text says why a running one does not answer.
fn ask() -> Option<std::result::Result<Live, String>> {
    if !spf::is_running() {
        return None;
    }
    Some(match spf::live() {
        Ok((status, features)) => {
            let view = features.has("view").then(|| spf::view(&ViewCommand::State).ok()).flatten();
            Ok(Live { status, features, view })
        }
        Err(error) => Err(error.to_string()),
    })
}

pub struct Spf {
    status: Entity<Status<Held>>,
    fields: Outbox<SpfField, Option<SpfValue>>,
    camera: Outbox<CameraField, CameraValue>,
    live: Option<std::result::Result<Live, String>>,
    shown: bool,
    looking: bool,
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
                camera: Outbox::default(),
                live: None,
                shown: false,
                looking: false,
            });
            cx.set_global(Shared(spf.downgrade()));
            spf
        });
        cx.observe(&spf, |_, _, cx| cx.notify()).detach();
        spf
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
        cx.spawn(async move |this, cx| {
            loop {
                let live = task::attempt(|| Ok(ask())).await.unwrap_or_default();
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
        let is_idle = !(status.needed || status.controller || status.features || status.running);
        match status.mode {
            SpfMode::Off if !spf.is_running() => notes.push(
                Notice::new(Tone::Warning, text("notes.off")).action(mode("turn-on", text("notes.turnOn"), SpfMode::Auto)),
            ),
            SpfMode::Auto if is_idle => notes.push(
                Notice::new(Tone::Info, text("notes.idle")).action(mode("always", text("notes.always"), SpfMode::Always)),
            ),
            _ => {}
        }
        if status.old {
            let update = Button::new("update", text("notes.update"))
                .small()
                .on_click(|_, _, cx| session::open(Route::GameSettings(Some("pak".into())), cx));
            notes.push(Notice::new(Tone::Info, text("notes.old")).action(update));
        } else if spf.live().is_some_and(|live| live.features.is_old()) {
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
            let (spf, field) = (this.downgrade(), problem.field);
            let repair = Button::new(SharedString::from(format!("repair-{}", problem.text)), text("notes.repair"))
                .small()
                .on_click(move |_, _, cx| {
                    let change = field.map(|field| (field, None)).into_iter().collect();
                    let _ = spf.update(cx, |spf, cx| spf.set_all(change, cx));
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
        field.key()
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
