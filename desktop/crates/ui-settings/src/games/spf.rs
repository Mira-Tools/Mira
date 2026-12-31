//! SPF, which Aurora takes along into Silver Palace: it gives the Mods their switches and keys in the game.

use qaqr_core::{
    api::{
        games::{self, SpfMode, SpfOption, SpfStatus},
        install::ComponentSource,
    },
    error::Result,
    task,
};
use qaqr_ui::prelude::*;

use super::{
    client::{check_button, last_checked},
    open_path, source_button,
};
use crate::{
    registry::groups,
    status::{Acting, Acts, Status, act, say},
    versions::{Component, ForkRelease, VersionRow, VersionState},
};

const SOURCE: &str = "https://github.com/Mira-Tools/SPF";

fn text(key: &str) -> String {
    t!(format!("desktop.spf.{key}"))
}

pub struct SpfSettings {
    status: Entity<Status<SpfStatus>>,
    acting: Acting,
}

impl Acts for SpfSettings {
    fn acting(&mut self) -> &mut Acting {
        &mut self.acting
    }
}

impl SpfSettings {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let updates = cx.updates();
        cx.observe(&updates, |_, _, cx| cx.notify()).detach();
        Self {
            status: Status::new(&[ComponentSource::Spf], || Ok(games::spf_status()), window, cx),
            acting: Acting::default(),
        }
    }

    pub fn show(&mut self, shown: bool, cx: &mut Context<Self>) {
        self.acting.clear();
        self.status.update(cx, |status, cx| status.show(shown, cx));
    }

    fn change(
        &mut self,
        id: &'static str,
        work: impl FnOnce() -> Result<()> + Send + 'static,
        said: String,
        cx: &mut Context<Self>,
    ) {
        let done = move |page: &mut Self, (), cx: &mut Context<Self>| {
            page.status.update(cx, |status, cx| status.refresh(cx));
            say(said, cx);
        };
        act(self, id, task::attempt(work), done, cx);
    }

    fn update(&mut self, cx: &mut Context<Self>) {
        let work = updates::perform("spf", games::spf_update, cx);
        let done = |page: &mut Self, version: String, cx: &mut Context<Self>| {
            page.status.update(cx, |status, cx| status.refresh(cx));
            say(t!("desktop.spf.updated", version = version), cx);
        };
        act(self, "update", work, done, cx);
    }

    fn mode(&self, status: &SpfStatus, cx: &mut Context<Self>) -> SettingRow {
        let hint = match (status.mode, status.needed) {
            (SpfMode::Auto, true) => "mode.autoNeeded",
            (SpfMode::Auto, false) if status.controller => "mode.autoController",
            (SpfMode::Auto, false) => "mode.autoIdle",
            (SpfMode::Always, _) => "mode.alwaysHint",
            (SpfMode::Off, _) => "mode.offHint",
        };
        let choices = Segmented::new("spf-mode", status.mode)
            .option(SpfMode::Auto, text("mode.auto"))
            .option(SpfMode::Always, text("mode.always"))
            .option(SpfMode::Off, text("mode.off"))
            .on_change(cx.listener(|page, mode: &SpfMode, _, cx| {
                let mode = *mode;
                page.change("mode", move || games::spf_set_mode(mode), text("mode.saved"), cx);
            }));
        SettingRow::new("spf-mode", text("mode.title")).description(text(hint)).control(choices)
    }

    fn option(&self, id: &'static str, option: SpfOption, on: Option<bool>, cx: &mut Context<Self>) -> SettingRow {
        let hint = text(if on.is_some() { "options.hint" } else { "options.firstRun" });
        SettingRow::new(id, text(&format!("options.{id}"))).description(hint).control(
            Switch::new(id, on.unwrap_or(true)).disabled(on.is_none() || self.acting.is_busy()).on_change(cx.listener(
                move |page, on: &bool, _, cx| {
                    let on = *on;
                    page.change(id, move || games::spf_set_option(option, on), t!("common.status.saved"), cx);
                },
            )),
        )
    }

    fn component(&self, status: &SpfStatus, cx: &mut Context<Self>) -> Component {
        let busy = self.acting.is_busy() || cx.updates().read(cx).working().is_some();
        let release = ForkRelease::new(Some(&status.updates), status.version.as_deref(), VersionState::Current);
        let row = VersionRow::new("spf", "SPF")
            .in_use(status.running)
            .local(status.version.clone())
            .build(status.build.clone())
            .latest(release.latest, release.state)
            .action(release.released.then(|| {
                Button::new("update-spf", t!("settings.mi.update"))
                    .small()
                    .loading(self.acting.is("update"))
                    .disabled(busy)
                    .on_click(cx.listener(|page, _, _, cx| page.update(cx)))
            }));
        let problem = [&status.error, &status.updates.error].into_iter().flatten().next();
        Component::new(text("title"))
            .description(text("summary"))
            .action(source_button("spf-source", SOURCE))
            .action(check_button(cx).tooltip(last_checked(cx)))
            .row(row)
            .note(problem.map(|error| Notice::new(Tone::Warning, error.clone())))
    }
}

impl Render for SpfSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.status.read(cx);
        let page = groups().children(self.acting.notice()).children(state.failure());
        let Some(status) = state.value().cloned() else { return page };
        let options = status.options;
        let folder = status.folder.clone();
        page.child(self.component(&status, cx)).child(
            SettingGroup::new("")
                .child(self.mode(&status, cx))
                .child(self.option("hideUid", SpfOption::HideUid, options.map(|options| options.hide_uid), cx))
                .child(self.option("keepClose", SpfOption::KeepClose, options.map(|options| options.keep_close), cx))
                .child(
                    PathRow::new("spf-folder", text("folder"), Some(&status.folder))
                        .description(format!("{} · {}", text("folderHint"), text("panelHint")))
                        .on_open(move |_, cx| open_path(&folder, cx)),
                ),
        )
    }
}
