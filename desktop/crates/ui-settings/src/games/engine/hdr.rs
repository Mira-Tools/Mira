//! HDR of Wuthering Waves, which only the Direct3D 12 mode has. It is off at first, and after each update of the game it
//! takes one start to know the picture again.

use qaqr_core::api::{
    install::ComponentSource,
    wuwa::{self, ShaderSearch, WuwaHdrStatus, WuwaHdrUpdate},
};
use qaqr_ui::prelude::*;

use super::{super::{open_path, source_button}, state::text};
use crate::status::{Acting, Acts, Status, act, say};

const SOURCE: &str = "https://github.com/Mira-Tools/renodx";

pub struct HdrPart {
    status: Entity<Status<WuwaHdrStatus>>,
    acting: Acting,
}

impl Acts for HdrPart {
    fn acting(&mut self) -> &mut Acting {
        &mut self.acting
    }
}

fn search_name(search: ShaderSearch) -> (Tone, &'static str) {
    match search {
        ShaderSearch::Watching => (Tone::Info, "watching"),
        ShaderSearch::Ready => (Tone::Success, "ready"),
        ShaderSearch::Unsupported => (Tone::Warning, "unsupported"),
    }
}

impl HdrPart {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&cx.updates(), |_, _, cx| cx.notify()).detach();
        let sources = &[ComponentSource::Hdr, ComponentSource::Dx12];
        Self { status: Status::new(sources, wuwa::wuwa_hdr_status, window, cx), acting: Acting::default() }
    }

    pub fn show(&mut self, shown: bool, cx: &mut Context<Self>) {
        self.acting.clear();
        self.status.update(cx, |status, cx| status.show(shown, cx));
    }

    fn busy(&self, cx: &App) -> bool {
        self.acting.is_busy() || cx.updates().read(cx).working().is_some()
    }

    fn set_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let work = updates::perform("hdr", move || wuwa::wuwa_hdr_set_enabled(enabled), cx);
        let done = move |part: &mut Self, status, cx: &mut Context<Self>| {
            part.status.update(cx, |state, cx| state.publish(status, cx));
            say(text(if enabled { "hdr.switchedOn" } else { "hdr.switchedOff" }), cx);
        };
        act(self, "switch", work, done, cx);
    }

    /// Switching it on also changes a setting of Windows for the game, where that would make HDR of the picture too.
    fn ask(&mut self, enabled: bool, auto_hdr: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !enabled || !auto_hdr {
            self.set_enabled(enabled, cx);
            return;
        }
        let part = cx.weak_entity();
        Question::new(text("hdr.confirmTitle"))
            .detail(text("hdr.confirmDetail"))
            .action(text("hdr.confirm"))
            .then(window, cx, move |_, cx| {
                let _ = part.update(cx, |part, cx| part.set_enabled(true, cx));
            });
        // The switch goes back until it is settled.
        cx.notify();
    }

    fn update_fork(&mut self, cx: &mut Context<Self>) {
        let work = updates::perform("hdr", wuwa::wuwa_hdr_update_fork, cx);
        let done = |part: &mut Self, update: WuwaHdrUpdate, cx: &mut Context<Self>| {
            let key = if update.applied { "updated" } else { "downloaded" };
            part.status.update(cx, |state, cx| state.publish(update.status, cx));
            say(t!(format!("desktop.engine.hdr.{key}"), version = update.version), cx);
        };
        act(self, "update", work, done, cx);
    }

    /// What keeps the picture as it is, and how far the add-on got.
    fn notes(&self, status: &WuwaHdrStatus, cx: &mut Context<Self>) -> Vec<Notice> {
        let mut notes = Vec::new();
        let folder = |id: &'static str| {
            let folder = status.folder.clone().unwrap_or_default();
            Button::new(id, text("notes.openFolder")).small().on_click(move |_, _, cx| open_path(&folder, cx))
        };
        if status.foreign {
            notes.push(Notice::new(Tone::Warning, text("hdr.foreign")).action(folder("foreign-folder")));
        } else if status.available.is_none() && !status.enabled {
            notes.push(Notice::new(Tone::Warning, text("hdr.errors.bundleMissing")));
        }
        if status.windows_hdr == Some(false) && !status.foreign {
            notes.push(Notice::new(Tone::Warning, text("hdr.windowsOff")));
        }
        if !status.enabled {
            return notes;
        }
        if status.auto_hdr {
            let off = Button::new("auto-off", text("hdr.autoOff")).small().disabled(self.busy(cx));
            let off = off.on_click(cx.listener(|part, _, _, cx| part.set_enabled(true, cx)));
            notes.push(Notice::new(Tone::Warning, text("hdr.auto")).action(off));
        }
        if status.switched_off {
            notes.push(Notice::new(Tone::Warning, text("hdr.switchedOffThere")));
        } else {
            let (tone, name) = search_name(status.search);
            notes.push(Notice::new(tone, text(&format!("hdr.search.{name}"))));
        }
        notes
    }

    fn component(&self, status: &WuwaHdrStatus, cx: &mut Context<Self>) -> Option<SettingRow> {
        let build = status.installed.as_ref().or(status.available.as_ref())?;
        let update = status.fork_updates.update_available.then(|| {
            Button::new("update", t!("settings.mi.update"))
                .small()
                .loading(self.acting.is("update"))
                .disabled(self.busy(cx))
                .on_click(cx.listener(|part, _, _, cx| part.update_fork(cx)))
        });
        let latest = status.fork_updates.latest.clone().filter(|_| update.is_some());
        let latest = latest.map(|latest| t!("desktop.engine.hdr.latest", version = latest));
        let words = [Some(build.version.clone()), Some(build.build.clone()), latest];
        let words = words.into_iter().flatten().filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" · ");
        let row = SettingRow::new("hdr-component", text("hdr.component")).description(words).control(source_button("hdr-source", SOURCE));
        let row = match status.fork_updates.error.as_ref().filter(|_| status.enabled) {
            Some(error) => row.note(Tone::Warning, error.clone()),
            None => row,
        };
        Some(match update {
            Some(update) => row.control(update),
            None => row,
        })
    }
}

impl Render for HdrPart {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let group = SettingGroup::new(text("hdr.title"));
        let state = self.status.read(cx);
        let (failure, value) = (state.failure(), state.value().cloned());
        let Some(status) = value else {
            return group.children(failure).child(super::super::placeholder_rows(1));
        };
        let row = SettingRow::new("hdr", text("hdr.output"));
        if !status.dx12 {
            let open = Button::new("open-renderer", text("hdr.chooseDx12")).small();
            let open = open.on_click(|_, _, cx| session::open(Route::GameSettings(Some("loader-components".into())), cx));
            return group.child(row.description(text("hdr.needsDx12")).control(open));
        }
        let locked = self.busy(cx) || status.foreign || status.available.is_none() && !status.enabled;
        let auto_hdr = status.auto_hdr;
        let switch = Switch::new("hdr", status.enabled)
            .disabled(locked)
            .on_change(cx.listener(move |part, on: &bool, window, cx| part.ask(*on, auto_hdr, window, cx)));
        let row = row.description(text("hdr.hint")).when(self.acting.is("switch"), |row| row.control(Spinner::new()));
        let notes = self.notes(&status, cx);
        group
            .child(row.control(switch))
            .children(self.acting.notice())
            .children((!notes.is_empty()).then(|| div().py(px(8.)).flex().flex_col().gap(px(8.)).children(notes)))
            .children(self.component(&status, cx))
    }
}
