//! Start the game as before, or offer to close the running client.

use std::time::Duration;

use qaqr_core::{
    api::{
        arknights::{GAME_MISSING, arknights_check_bindings},
        games::{self, GameInfo, LaunchRequest, RunningGame},
    },
    games::{
        arknights::service::BUILD,
        definitions::{ARKNIGHTS, SILVER_PALACE},
    },
    jobs::{self, JOBS_CHANGED, Job, JobStatus},
    mods::loaders::{self, LOADER_LEFT},
    prefs, task,
    view::{
        launch::{self, LaunchOption},
        loaders::LaunchLoaders,
    },
};
use qaqr_ui::prelude::*;

/// Messages about a start replace each other.
const MESSAGE: &str = "launch";
/// Stays beside those: it says why another loader is on than before.
const LOADER_MESSAGE: &str = "launch-loader";
const BINDINGS_SHOWN: &str = "qaqm.arknights.bindingCheckShown";
const PACKAGES_SHOWN: &str = "mira.pak.checkShown";
const LOOK_EVERY: Duration = Duration::from_secs(1);
/// The one that takes enlarged pictures in. A start that came meanwhile waits for it.
const REFRESH: &str = "arknights-refresh";

/// A message about Mods that were left out leads to the list of them.
fn with_problems(toast: Toast, game: Option<&str>) -> Toast {
    if game != Some(ARKNIGHTS) {
        return toast;
    }
    toast.action(t!("desktop.arknights.problems.show"), |window, cx| {
        qaqr_ui_arknights::problems::open_in_manager(window, cx);
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Work {
    Starting(LaunchRequest),
    Switching,
}

#[derive(Default)]
pub struct Launch {
    work: Option<Work>,
    game: Option<String>,
    preferred: LaunchRequest,
    running: Option<RunningGame>,
    watch: Option<Task<()>>,
    /// What is being built for the start.
    building: Option<Job>,
}

impl Launch {
    pub fn new(cx: &mut Context<Self>) -> Self {
        cx.observe(&cx.session(), |launch: &mut Self, _, cx| launch.follow_game(cx)).detach();
        cx.spawn(async |this, cx| {
            let mut changes = JOBS_CHANGED.stream();
            while let Some(jobs) = changes.latest().await {
                let is_build = |job: &Job| [BUILD, REFRESH].contains(&&*job.kind) && job.status == JobStatus::Running;
                let job = jobs.into_iter().find(is_build);
                let update = this.update(cx, |launch: &mut Self, cx| {
                    if launch.building != job {
                        launch.building = job;
                        cx.notify();
                    }
                });
                if update.is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async |this, cx| {
            let mut changes = LOADER_LEFT.stream();
            loop {
                // It may have been left before there was a window.
                if let Some(message) = loaders::take_left() {
                    let show = |_: &mut Self, cx: &mut Context<Self>| {
                        Toast::new(message).warning().key(LOADER_MESSAGE).sticky().show(cx);
                    };
                    if this.update(cx, show).is_err() {
                        break;
                    }
                }
                if changes.latest().await.is_none() {
                    break;
                }
            }
        })
        .detach();
        let mut launch = Self::default();
        launch.follow_game(cx);
        launch
    }

    fn follow_game(&mut self, cx: &mut Context<Self>) {
        let game = cx.session().read(cx).game_id().map(str::to_owned);
        if self.game != game {
            self.preferred = game.as_deref().map(launch::preferred).unwrap_or_default();
            self.game = game;
            self.running = None;
            self.watch_game(cx);
            Toast::dismiss(MESSAGE, cx);
            match self.game.as_deref() {
                Some(ARKNIGHTS) => self.check_bindings(cx),
                Some(SILVER_PALACE) => self.check_packages(cx),
                _ => {}
            }
        }
        cx.notify();
    }

    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    /// Replacing the task cancels the old watch and checks immediately, including after a start or close.
    fn watch_game(&mut self, cx: &mut Context<Self>) {
        self.watch = self.game.clone().map(|game| {
            cx.spawn(async move |this, cx| loop {
                let id = game.clone();
                if let Ok(running) = task::attempt(move || games::running_game(&id)).await {
                    let _ = this.update(cx, |launch, cx| {
                        if launch.running != running {
                            launch.running = running;
                            cx.notify();
                        }
                    });
                }
                cx.background_executor().timer(LOOK_EVERY).await;
            })
        });
    }

    fn ask_to_close(&self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(game) = self.running.clone() else { return };
        let this = cx.weak_entity();
        Question::new(t!("desktop.bar.closeTitle", name = name))
            .detail(t!("desktop.bar.closeDetail"))
            .danger()
            .action(t!("desktop.bar.closeAction"))
            .run(move |_, _, cx| {
                if crate::window::is_driven() {
                    Toast::new("a script drives the program: no game is closed").warning().key(MESSAGE).show(cx);
                    return None;
                }
                let game = game.clone();
                Some(cx.spawn(async move |_| task::attempt(move || games::force_close_game(&game)).await))
            })
            .then(window, cx, move |_, cx| {
                let _ = this.update(cx, |launch, cx| launch.watch_game(cx));
            });
    }

    /// After a game update, says once which Arknights Mods a start will leave out.
    fn check_bindings(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let Ok(check) = task::attempt(|| Ok(arknights_check_bindings())).await else { return };
            let Some(notice) = check.notice.filter(|notice| !notice.is_empty()) else { return };
            if prefs::get(BINDINGS_SHOWN).as_deref() == Some(check.signature.as_str()) {
                return;
            }
            let _ = this.update(cx, |launch, cx| {
                if launch.game.as_deref() == Some(ARKNIGHTS) {
                    prefs::set(BINDINGS_SHOWN, check.signature);
                    with_problems(Toast::new(notice), Some(ARKNIGHTS)).info().key(MESSAGE).sticky().show(cx);
                }
            });
        })
        .detach();
    }

    /// The last way of starting once more.
    pub fn start_again(&mut self, cx: &mut Context<Self>) {
        self.running = None;
        self.start(self.preferred, cx);
    }

    /// Says once which enabled Mods the installed version of the game has no use for.
    fn check_packages(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let Ok(check) = task::attempt(|| games::pak_check(SILVER_PALACE)).await else { return };
            let Some(notice) = check.notice else { return };
            if prefs::get(PACKAGES_SHOWN).as_deref() == Some(check.signature.as_str()) {
                return;
            }
            let _ = this.update(cx, |launch, cx| {
                if launch.game.as_deref() == Some(SILVER_PALACE) {
                    prefs::set(PACKAGES_SHOWN, check.signature);
                    Toast::new(notice).info().key(MESSAGE).sticky().show(cx);
                }
            });
        })
        .detach();
    }

    pub fn start(&mut self, request: LaunchRequest, cx: &mut Context<Self>) {
        let Some(game) = self.game.clone().filter(|_| self.work.is_none() && !self.is_running()) else { return };
        // The made-up profiles name the games of this PC.
        if crate::window::is_driven() {
            return Toast::new("a script drives the program: no game is started").warning().key(MESSAGE).show(cx);
        }
        self.work = Some(Work::Starting(request));
        Toast::dismiss(MESSAGE, cx);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let id = game.clone();
            let result = task::attempt(move || games::launch_game(request, Some(&id))).await;
            let _ = this.update(cx, |launch, cx| {
                launch.work = None;
                let shown = launch.game.as_ref() == Some(&game);
                if shown {
                    launch.watch_game(cx);
                }
                match result {
                    Ok(done) => {
                        launch::remember(&game, request);
                        if shown {
                            launch.preferred = request;
                            if let Some(notice) = done.notice.filter(|notice| !notice.is_empty()) {
                                with_problems(Toast::new(notice), Some(&game)).info().key(MESSAGE).sticky().show(cx);
                            }
                        }
                    }
                    Err(error) if shown && !qaqr_core::error::is_canceled(&error) => launch.report(&error, cx),
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn report(&self, error: &qaqr_core::error::Error, cx: &mut Context<Self>) {
        let text = format!("{error:#}");
        let text = if text.is_empty() { t!("games.launch.checkPaths") } else { text };
        let toast = Toast::new(text).danger().key(MESSAGE).sticky();
        // Only a missing program is a matter of the settings there.
        if self.game.as_deref() == Some(ARKNIGHTS) && qaqr_core::error::error_code(error) != Some(GAME_MISSING) {
            let this = cx.weak_entity();
            let again = move |_: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |launch, cx| launch.start_again(cx));
            };
            return toast.action(t!("common.actions.retry"), again).show(cx);
        }
        toast
            .action(t!("navigation.gameSettings"), |_, cx| session::open(Route::GameSettings(Some("game-paths".into())), cx))
            .show(cx);
    }

    fn set_loader(&mut self, loader: String, enabled: bool, cx: &mut Context<Self>) {
        let Some(game) = self.game.clone().filter(|_| self.work.is_none() && !self.is_running()) else { return };
        self.work = Some(Work::Switching);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = task::attempt(move || games::game_set_loader_enabled(&game, &loader, enabled)).await;
            let _ = this.update(cx, |launch, cx| {
                launch.work = None;
                if let Err(error) = result {
                    launch.report(&error, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn menu(&self, others: Vec<LaunchOption>, loaders: LaunchLoaders, cx: &mut Context<Self>) -> Menu {
        let busy = self.work.is_some() || self.is_running();
        let mut menu = Menu::new();
        if !loaders.switches.is_empty() {
            menu = menu.heading(t!("games.launch.loadersTitle")).items(loaders.switches.into_iter().map(|loader| {
                let (id, enabled) = (loader.id.clone(), loader.enabled);
                let item = MenuItem::check(loader.label, enabled).keep_open();
                let item = match loader.unsupported {
                    Some(reason) => item.description(reason).disabled(true),
                    None => item.disabled(busy),
                };
                item.on_click(cx.listener(move |launch, _, _, cx| launch.set_loader(id.clone(), !enabled, cx)))
            }));
            menu = menu.separator();
        }
        menu.items(others.into_iter().map(|option| {
            let symbol = if option.request == LaunchRequest::Official { Lucide::ExternalLink } else { Lucide::Play };
            MenuItem::new(option.label)
                .description(option.hint)
                .icon(symbol)
                .disabled(busy)
                .on_click(cx.listener(move |launch, _, _, cx| launch.start(option.request, cx)))
        }))
    }
}

/// The button while resources are built: how far it is, and a way to stop.
fn building(job: &Job) -> SplitButton {
    let progress = job.progress.clone().unwrap_or_default();
    let phase = if progress.phase.is_empty() { t!(&job.title) } else { t!(&progress.phase) };
    let label = if progress.total > 0 {
        t!("desktop.bar.building", done = progress.done, total = progress.total)
    } else {
        t!("games.launch.launching")
    };
    let button = SplitButton::new("launch", label).icon(Lucide::Play).loading(true).disabled(true).tooltip(phase);
    // Stopping the other one would only begin the build again for the start.
    if !job.cancelable || job.kind != BUILD {
        return button;
    }
    let id = job.id.clone();
    button.action(t!("common.actions.cancel"), Lucide::X, move |_, _, _| {
        jobs::cancel(&id);
    })
}

impl Render for Launch {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let game: Option<GameInfo> = cx.session().read(cx).game().cloned();
        let switching = cx.session().read(cx).switching().is_some();
        let busy = self.work.is_some() || game.is_none() || switching;
        let game = game.unwrap_or_default();
        if self.is_running() && !switching {
            return SplitButton::new("launch", t!("desktop.bar.running"))
                .icon(Lucide::Gamepad2)
                .disabled(true)
                .action(
                    t!("desktop.bar.forceClose"),
                    Lucide::X,
                    cx.listener(move |launch, _, window, cx| launch.ask_to_close(&game.name, window, cx)),
                );
        }
        let mut options = launch::options(&game).to_vec();
        let place = options.iter().position(|option| option.request == self.preferred).unwrap_or(0);
        let main = options.remove(place);
        let starting = matches!(self.work, Some(Work::Starting(_)));
        let loaders = LaunchLoaders::new(&game);
        let request = main.request;
        if let Some(job) = self.building.as_ref().filter(|_| starting) {
            return building(job);
        }
        let label = if starting { t!("games.launch.launching") } else { main.label };
        SplitButton::new("launch", label)
            .icon(Lucide::Play)
            .loading(starting)
            .disabled(busy)
            .tooltip(main.hint)
            .on_click(cx.listener(move |launch, _, _, cx| launch.start(request, cx)))
            .menu(
                t!("games.launch.moreOptions"),
                view_menu(cx, move |launch: &mut Self, _, cx| launch.menu(options.clone(), loaders.clone(), cx)),
            )
    }
}
