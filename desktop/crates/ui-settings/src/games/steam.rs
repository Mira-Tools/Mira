//! Playing the official clients through Steam, so that Steam counts the time.

mod timing;

use qaqr_core::{
    api::games::{
        self, ChannelId, GameInfo, LaunchMethod, SteamBridgeChange, SteamBridgeOptions, SteamBridgeStatus, SteamGameStatus, SteamTiming,
    },
    error::Result,
    task,
};
use qaqr_ui::prelude::*;

use super::placeholder_rows;
use crate::{
    registry::{Head, SettingsPart, groups},
    status::{Acting, Acts, Status, act, handler, say},
};

pub struct SteamPage {
    game_id: String,
    timing: Entity<Status<SteamTiming>>,
    status: Entity<Status<SteamBridgeStatus>>,
    /// Choices made on the page and not applied yet.
    draft: Option<SteamBridgeOptions>,
    acting: Acting,
}

/// Steam's library button has three outcomes. Existing bridges store them as two fields.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LibraryAction {
    Mira,
    Overlay,
    Official,
}

impl LibraryAction {
    fn selected(options: &SteamBridgeOptions) -> Self {
        match options.launch_method.unwrap_or_default() {
            LaunchMethod::Official => Self::Official,
            LaunchMethod::Qaqr if options.qaqr_steam_managed == Some(true) => Self::Overlay,
            LaunchMethod::Qaqr => Self::Mira,
        }
    }

    fn choose(self, options: &mut SteamBridgeOptions) {
        options.launch_method = Some(if self == Self::Official { LaunchMethod::Official } else { LaunchMethod::Qaqr });
        options.qaqr_steam_managed = Some(self == Self::Overlay);
    }
}

impl Acts for SteamPage {
    fn acting(&mut self) -> &mut Acting {
        &mut self.acting
    }
}

/// What the bridge needs, with what was found.
fn requirements(game: &SteamGameStatus) -> [(bool, String, String); 4] {
    let library = match (game.account_known, game.owned) {
        (true, true) => t!("settings.steam.gameOwned"),
        (true, false) => t!("settings.steam.addToLibrary"),
        (false, _) => game.account_error.clone().unwrap_or_else(|| t!("settings.steam.noLibrary")),
    };
    let steam = if game.steam_installed() { "detected" } else { "notDetected" };
    let client = match game.client_ready {
        true => t!("settings.steam.ready"),
        false => game.client_status.clone().unwrap_or_else(|| t!("settings.steam.gamePathRequired")),
    };
    let version = if game.metadata_ready {
        t!("settings.steam.cacheAvailable")
    } else {
        game.metadata_error.clone().unwrap_or_else(|| t!("settings.steam.refreshMetadataHint"))
    };
    [
        (game.steam_installed(), "Steam".into(), t!(format!("settings.steam.{steam}"))),
        (game.account_known && game.owned, t!("settings.steam.library"), library),
        (game.client_ready, t!("settings.steam.client"), client),
        (game.metadata_ready, t!("settings.steam.version"), version),
    ]
}

impl SteamPage {
    pub fn new(game: &GameInfo, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let id = game.id.clone();
        let timing = Status::new(&[], move || games::steam_timing(&id), window, cx);
        let id = game.id.clone();
        Self {
            game_id: game.id.clone(),
            timing,
            status: Status::new(&[], move || games::steam_bridge_status(&id, None), window, cx),
            draft: None,
            acting: Acting::default(),
        }
    }

    fn options(&self, cx: &App) -> SteamBridgeOptions {
        let saved = || self.status.read(cx).value().map(|status| status.game.options.clone());
        self.draft.clone().or_else(saved).unwrap_or_default()
    }

    fn edit(&mut self, edit: impl FnOnce(&mut SteamBridgeOptions), cx: &mut Context<Self>) {
        let mut options = self.options(cx);
        edit(&mut options);
        self.draft = Some(options);
        cx.notify();
    }

    /// Looks again with the choices on the page.
    fn detect(&mut self, cx: &mut Context<Self>) {
        self.refresh_timing(cx);
        let (game_id, options) = (self.game_id.clone(), self.options(cx));
        let work = task::attempt(move || games::steam_bridge_status(&game_id, Some(&options)));
        let done = |page: &mut Self, status, cx: &mut Context<Self>| {
            page.status.update(cx, |shown, cx| shown.publish(status, cx));
        };
        act(self, "detect", work, done, cx);
    }

    /// Changes the bridge. Whatever came of it, the state is read again.
    fn change(
        &mut self,
        id: &'static str,
        work: impl FnOnce(&str) -> Result<Option<SteamBridgeChange>> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let game_id = self.game_id.clone();
        let work = task::attempt(move || {
            let result = work(&game_id);
            Ok((result, games::steam_bridge_status(&game_id, None)))
        });
        type Outcome = (Result<Option<SteamBridgeChange>>, Result<SteamBridgeStatus>);
        let done = |page: &mut Self, (result, status): Outcome, cx: &mut Context<Self>| {
            match result {
                Ok(None) => return,
                Ok(Some(change)) => {
                    if let Some(message) = change.message {
                        say(message, cx);
                    }
                    if !change.warnings.is_empty() {
                        page.acting.fail(change.warnings.join("；"));
                    }
                }
                Err(error) => page.acting.fail(format!("{error:#}")),
            }
            page.draft = None;
            page.refresh_timing(cx);
            if let Ok(status) = status {
                page.status.update(cx, |shown, cx| shown.publish(status, cx));
            }
        };
        act(self, id, work, done, cx);
    }

    fn apply(&mut self, all: bool, cx: &mut Context<Self>) {
        let mut options = self.options(cx);
        if let Some(id) = self.status.read(cx).value().and_then(|s| s.game.app_id) {
            options.app_id = Some(id);
        }
        let id = if all { "apply-all" } else { "apply" };
        self.change(id, move |game| games::steam_bridge_apply(game, &options, all), cx);
    }

    fn choose_launcher(&mut self, cx: &mut Context<Self>) {
        let game_id = self.game_id.clone();
        let work = task::attempt(move || games::steam_bridge_select_launcher(&game_id));
        let done = |page: &mut Self, launcher: Option<String>, cx: &mut Context<Self>| {
            if launcher.is_some() {
                page.edit(|options| options.launcher = launcher, cx);
                page.detect(cx);
            }
        };
        act(self, "launcher", work, done, cx);
    }

    fn choose_client(&mut self, cx: &mut Context<Self>) {
        let game_id = self.game_id.clone();
        let work = task::attempt(move || games::steam_bridge_select_client(&game_id));
        act(
            self,
            "client",
            work,
            |page, client, cx| {
                if client.is_some() {
                    page.edit(|o| o.client = client, cx);
                    page.detect(cx);
                }
            },
            cx,
        );
    }

    fn select_app(&mut self, app: Option<u32>, cx: &mut Context<Self>) {
        if self.acting.is_busy() {
            return;
        }
        self.edit(|o| o.app_id = app, cx);
        self.detect(cx);
    }

    fn open_library(&mut self, cx: &mut Context<Self>) {
        let game_id = self.game_id.clone();
        let app_id = self.status.read(cx).value().and_then(|status| status.game.app_id);
        let owned = self.status.read(cx).value().is_some_and(|s| s.game.owned);
        let work = task::attempt(move || {
            if owned && app_id.is_some() {
                games::steam_bridge_open_library(&game_id, app_id)
            } else {
                games::steam_bridge_open_store(&game_id, app_id)
            }
        });
        act(self, "library", work, |_, (), _| {}, cx);
    }

    fn state(&self, game: &SteamGameStatus, cx: &mut Context<Self>) -> SettingGroup {
        let requirements = requirements(game);
        let title = match (game.installed, game.phase.as_deref()) {
            (true, Some("enabled")) => t!("settings.steam.configured"),
            (true, _) => t!("settings.steam.incompleteHint"),
            (false, _) => t!("settings.steam.title"),
        };
        let list = requirements
            .into_iter()
            .fold(CheckList::new(), |list, (ok, name, detail)| list.item(ok, format!("{name}：{detail}")));
        let mut group = SettingGroup::new(title).action(
            Button::new("detect", t!("settings.steam.detectAgain"))
                .ghost()
                .small()
                .loading(self.acting.is("detect"))
                .disabled(self.acting.is_busy())
                .on_click(cx.listener(|page, _, _, cx| page.detect(cx))),
        );
        let busy = self.acting.is_busy();
        if !game.installed
            && (game.candidates.len() > 1 || game.choice_required)
            && game.app_id.is_none_or(|id| game.candidates.iter().any(|c| c.app_id == id))
        {
            let mut select = Select::new("steam-edition", game.app_id)
                .width(px(300.))
                .locked(busy)
                .placeholder(t!("settings.steam.selectGame"));
            for item in &game.candidates {
                select = select.option(Some(item.app_id), format!("{} · {}", item.name, item.app_id));
                if !item.executable.is_empty() {
                    select = select.description(item.executable.clone());
                }
            }
            group = group.child(
                SettingRow::new("edition", t!("settings.steam.matchedGame"))
                    .description(t!("settings.steam.chooseEdition"))
                    .control(select.on_change(cx.listener(|page, id: &Option<u32>, _, cx| page.select_app(*id, cx)))),
            );
        } else if let Some(id) = game.app_id {
            let label =
                game.steam_name.as_deref().map(|n| format!("{n} · {id}")).unwrap_or_else(|| format!("Steam App ID · {id}"));
            let mut row = SettingRow::new("match", label);
            if let Some(exe) = &game.steam_executable {
                row = row.description(t!("settings.steam.steamProgram", file = exe));
            }
            group = group.child(row);
        }
        if game.generic && !game.installed {
            let value = self.options(cx).app_id.map(|id| id.to_string()).unwrap_or_default();
            let hint = if game.store_unavailable {
                "storeUnavailable"
            } else if game.app_id.is_none() && game.candidates.is_empty() {
                "noMatch"
            } else {
                "overrideHint"
            };
            group = group.child(
                SettingRow::new("manual", t!("settings.steam.storeEntry"))
                    .description(t!(format!("settings.steam.{hint}")))
                    .control(
                        TextField::new("steam-entry", value)
                            .width(px(300.))
                            .disabled(busy)
                            .placeholder(t!("settings.steam.storePlaceholder"))
                            .on_commit(cx.listener(|page, text: &SharedString, _, cx| {
                                if text.trim().is_empty() {
                                    page.select_app(None, cx);
                                } else if let Some(id) = games::steam_app_id(text) {
                                    page.select_app(Some(id), cx);
                                } else {
                                    page.acting.fail(t!("settings.steam.invalidAppId"));
                                    cx.notify();
                                }
                            })),
                    ),
            );
        }
        if game.app_id.is_some() {
            group = group.child(div().py(px(10.)).child(list));
        }
        group
    }

    fn choices(&self, game: &SteamGameStatus, cx: &mut Context<Self>) -> SettingGroup {
        let options = self.options(cx);
        let action = LibraryAction::selected(&options);
        let hint = match action {
            LibraryAction::Mira => t!("settings.steam.independentSessionHint"),
            LibraryAction::Overlay => t!("settings.steam.managedSessionHint"),
            LibraryAction::Official => t!("settings.steam.officialLauncherHint"),
        };
        let launcher = options.launcher.clone().unwrap_or_default();
        let not_found = || t!("settings.steam.notDetected");
        let mut group = SettingGroup::new(t!("settings.steam.options")).child(
            SettingRow::new("method", t!("settings.steam.launchMode")).description(hint).control(
                Segmented::new("method", action)
                    .option(LibraryAction::Mira, t!("settings.steam.currentManager"))
                    .option(LibraryAction::Overlay, t!("settings.steam.managedSession"))
                    .option(LibraryAction::Official, t!("settings.steam.officialLauncher"))
                    .on_change(cx.listener(|page, selected: &LibraryAction, _, cx| {
                        page.edit(|options| selected.choose(options), cx);
                        page.detect(cx);
                    })),
            ),
        );
        if self.game_id == "endfield" {
            group = group.child(
                SettingRow::new("channel", t!("settings.steam.endfieldServer")).control(
                    Segmented::new("channel", options.channel_id.unwrap_or_default())
                        .option(ChannelId::Official, t!("settings.steam.officialServer"))
                        .option(ChannelId::Bilibili, t!("settings.steam.bilibiliServer"))
                        .on_change(cx.listener(|page, channel: &ChannelId, _, cx| {
                            page.edit(|options| options.channel_id = Some(*channel), cx);
                            page.detect(cx);
                        })),
                ),
            );
        }
        if game.generic {
            let mut client = PathRow::new(
                "actual-client",
                t!("settings.steam.clientPath"),
                options.client.as_ref().filter(|v| !v.is_empty()).map(|s| s.as_ref()),
            )
            .description(t!("settings.steam.clientHint"))
            .placeholder(t!("settings.steam.useGamePath"))
            .busy(self.acting.is("client"))
            .on_choose(handler(cx, |page, _, cx| page.choose_client(cx)));
            if options.client.as_ref().is_some_and(|s| !s.is_empty()) {
                client = client.on_clear(handler(cx, |page, _, cx| {
                    page.edit(|o| o.client = Some(String::new()), cx);
                    page.detect(cx);
                }));
            }
            group = group.child(client);
        }
        group
            .child(
                SettingRow::new("sync", t!("settings.steam.autoSync"))
                    .description(t!("settings.steam.autoSyncHint"))
                    .control(Switch::new("sync", options.auto_sync != Some(false)).on_change(
                        cx.listener(|page, on: &bool, _, cx| page.edit(|options| options.auto_sync = Some(*on), cx)),
                    )),
            )
            .child(
                PathRow::new("launcher", t!("settings.steam.officialLauncher"), Some(launcher.as_ref()))
                    .description(t!("settings.steam.detectLauncherHint"))
                    .placeholder(not_found())
                    .busy(self.acting.is("launcher"))
                    .on_choose(handler(cx, |page, _, cx| page.choose_launcher(cx))),
            )
            .child(
                PathRow::new("game", t!("settings.game.executable"), game.game_path.as_ref().map(|path| path.as_ref()))
                    .description(t!("settings.steam.gameExecutableHint"))
                    .placeholder(not_found()),
            )
    }

    fn actions(&self, game: &SteamGameStatus, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.acting.is_busy();
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(
                Button::new("apply", t!("settings.steam.applyCurrent"))
                    .primary()
                    .loading(self.acting.is("apply"))
                    .disabled(busy || !game.ready())
                    .on_click(cx.listener(|page, _, _, cx| page.apply(false, cx))),
            )
            .child(
                Button::new("apply-all", t!("settings.steam.applyReady"))
                    .tooltip(t!("settings.steam.batch.hint"))
                    .loading(self.acting.is("apply-all"))
                    .disabled(busy)
                    .on_click(cx.listener(|page, _, _, cx| page.apply(true, cx))),
            )
            .child(div().flex_1())
            .child(
                Button::new("restore", t!("settings.steam.restoreCurrent"))
                    .icon(Lucide::Undo2)
                    .loading(self.acting.is("restore"))
                    .disabled(busy || !game.installed)
                    .on_click(cx.listener(|page, _, _, cx| {
                        page.change("restore", games::steam_bridge_restore, cx);
                    })),
            )
    }
}

impl SettingsPart for SteamPage {
    fn head(&mut self, head: Head, _: &mut Window, cx: &mut Context<Self>) -> Head {
        let label = match self.status.read(cx).value().map(|s| &s.game) {
            Some(g) if g.app_id.is_some() && g.owned => "openLibrary",
            Some(g) if g.app_id.is_some() => "openStore",
            _ => "searchStore",
        };
        let description =
            if label == "searchStore" { t!("settings.steam.discoverHint") } else { t!("settings.steam.description") };
        head.description(description).action(
            Button::new("library", t!(format!("settings.steam.{label}")))
                .icon(Lucide::ExternalLink)
                .loading(self.acting.is("library"))
                .on_click(cx.listener(|page, _, _, cx| page.open_library(cx))),
        )
    }

    fn shown(&mut self, shown: bool, _: Option<SharedString>, _: &mut Window, cx: &mut Context<Self>) {
        self.acting.clear();
        self.timing.update(cx, |status, cx| status.show(shown, cx));
        self.status.update(cx, |status, cx| status.show(shown, cx));
    }
}

impl Render for SteamPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let timer = self.timer(cx);
        let status = self.status.read(cx);
        let page = groups().children(self.acting.notice()).child(timer).children(status.failure());
        let Some(status) = status.value().cloned() else {
            return page.when(status.is_loading(), |page| page.child(placeholder_rows(6)));
        };
        let game = &status.game;
        let automation = status.automation.as_ref();
        let message = automation.and_then(|last| last.message.clone()).map(|text| Notice::new(Tone::Info, text));
        let warnings = automation.map(|last| last.warnings.join("；")).filter(|text| !text.is_empty());
        let error = game.error.clone().or_else(|| automation.and_then(|last| last.error.clone()));
        page.children(error.map(|error| Notice::new(Tone::Danger, error)))
            .children(warnings.map(|text| Notice::new(Tone::Warning, text)))
            .children(message)
            .child(self.state(game, cx))
            .when(game.app_id.is_some(), |page| page.child(self.choices(game, cx)))
            .child(self.actions(game, cx))
    }
}
