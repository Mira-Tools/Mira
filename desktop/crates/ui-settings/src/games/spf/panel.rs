//! How SPF's panel looks, and how Mods behave in the game.

use qaqr_core::{
    api::spf::{self, SpfField, SpfFile, SpfSettings},
    task,
};
use qaqr_ui::{label::Key, prelude::*};

use super::{
    keys::keys_button,
    state::{Held, Spf, text},
};
use crate::{
    registry::{Head, SettingsPart, groups},
    rows::Rows,
};

/// The languages SPF brings along, under their own names.
const LANGUAGES: [(&str, &str); 6] = [
    ("zh", "简体中文"),
    ("zh-tw", "繁體中文"),
    ("en", "English"),
    ("ja", "日本語"),
    ("ko", "한국어"),
    ("ru", "Русский"),
];
const SIZES: [f64; 4] = [0., 4096., 2048., 1024.];

#[derive(Clone, Debug, PartialEq, Eq)]
enum Language {
    Mira,
    /// As `spf.ini` has it.
    Own(String),
}

pub struct PanelPage {
    spf: Entity<Spf>,
    /// How many Mods have something saved.
    saved: Option<usize>,
}

impl PanelPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self { spf: Spf::of(window, cx), saved: None }
    }

    fn count(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let count = task::attempt(|| Ok(spf::saved_mods())).await.ok();
            let _ = this.update(cx, |this, cx| {
                this.saved = count;
                cx.notify();
            });
        })
        .detach();
    }

    fn language(&self, held: &Held, locked: bool) -> SettingRow {
        let own = held.settings.word(SpfField::Language);
        let chosen = if held.follows_language { Language::Mira } else { Language::Own(own.clone()) };
        let of = |code: &str| Language::Own(code.to_owned());
        let choices = Select::new("spf-language", chosen)
            .width(px(180.))
            .locked(locked)
            .option(Language::Mira, text("panel.followMira"))
            .option(of("auto"), text("panel.followWindows"));
        let mut choices = LANGUAGES.into_iter().fold(choices, |choices, (code, name)| choices.option(of(code), name));
        // A pack of the player's own.
        if own != "auto" && LANGUAGES.iter().all(|(code, _)| *code != own) {
            choices = choices.option(of(&own), own.clone());
        }
        let spf = self.spf.downgrade();
        SettingRow::new("language", text("panel.language")).control(choices.on_change(move |language, _, cx| {
            let language = language.clone();
            let _ = spf.update(cx, |spf, cx| match language {
                Language::Mira => spf.run(spf::follow_language, |saved| Some(Spf::told(&saved.applied)), cx),
                Language::Own(code) => spf.set(SpfField::Language, code.as_str(), cx),
            });
        }))
    }

    fn theme(&self, light: bool, running: bool) -> SettingRow {
        let spf = self.spf.downgrade();
        let choices = Segmented::new("spf-theme", light)
            .option(false, text("panel.dark"))
            .disabled(running)
            .option(true, text("panel.light"))
            .disabled(running)
            .on_change(move |light: &bool, _, cx| {
                let light = *light;
                let done = |()| Some(Toast::new(text("saved")).success());
                let _ = spf.update(cx, |spf, cx| spf.run(move || spf::set_light_panel(light), done, cx));
            });
        SettingRow::new("theme", text("panel.theme"))
            .when(running, |row| row.description(text("panel.themeRunning")))
            .control(choices)
    }

    fn media(rows: &Rows<Spf>, settings: &SpfSettings, spf: &Entity<Spf>) -> SettingGroup {
        let locked = settings.protected(SpfFile::Media).is_some();
        let size = settings.number(SpfField::TextureSize).unwrap_or_default();
        let own = (!SIZES.contains(&size)).then_some(size);
        let named = |size: f64| if size == 0. { text("panel.original") } else { format!("{size:.0}") };
        let sizes = SIZES.into_iter().chain(own).fold(Select::new("texture-size", size), |sizes, size| {
            sizes.option(size, named(size))
        });
        let spf = spf.downgrade();
        let sizes = sizes.width(px(140.)).locked(locked).on_change(move |size: &f64, _, cx| {
            let size = *size;
            let _ = spf.update(cx, |spf, cx| spf.set(SpfField::TextureSize, size, cx));
        });
        let sound = settings.is_on(SpfField::Audio);
        SettingGroup::new(text("panel.media"))
            .description(text("panel.mediaHint"))
            .child(rows.switch(SpfField::Audio))
            .when(sound, |group| {
                group
                    .child(rows.percent(SpfField::AudioVolume, [0., 2., 0.05]))
                    .child(rows.switch(SpfField::MuteUnfocused))
            })
            .child(rows.switch(SpfField::Textures))
            .when(settings.is_on(SpfField::Textures), |group| {
                group.child(SettingRow::new("texture-size", text("panel.texture_max_size")).control(sizes))
            })
            .child(rows.switch(SpfField::Meshes))
            .child(rows.switch(SpfField::Sequences))
    }

    fn forget(&self, count: usize, window: &mut Window, cx: &mut Context<Self>) {
        let answer = Question::new(text("panel.forgetTitle"))
            .detail(t!("desktop.spf.panel.forgetText", count = count))
            .action(text("panel.forget"))
            .danger()
            .confirm(window, cx);
        cx.spawn(async move |this, cx| {
            if !answer.await {
                return;
            }
            let result = task::attempt(|| spf::forget(None)).await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(_) => Toast::new(text("panel.forgotten")).success().show(cx),
                    Err(error) => Toast::error(&error).show(cx),
                }
                this.count(cx);
            });
        })
        .detach();
    }
}

impl SettingsPart for PanelPage {
    fn head(&mut self, head: Head, _: &mut Window, cx: &mut Context<Self>) -> Head {
        Spf::bar(&self.spf, head, "panel", cx)
    }

    fn shown(&mut self, shown: bool, _: Option<SharedString>, _: &mut Window, cx: &mut Context<Self>) {
        self.spf.update(cx, |spf, cx| spf.show(shown, cx));
        if shown {
            self.count(cx);
        }
    }
}

impl Render for PanelPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(instead) = Spf::instead(&self.spf, cx) {
            return groups().child(instead);
        }
        let spf = self.spf.read(cx);
        let running = spf.is_running();
        let Some(held) = spf.held(cx).cloned() else { return groups() };
        let settings = &held.settings;
        let rows = Rows::new(&self.spf, settings, "panel");
        let locked = settings.protected(SpfFile::Main).is_some();
        let policy = [("all_active", text("panel.allActive")), ("world_first", text("panel.worldFirst"))];
        let saved = match self.saved {
            Some(0) => text("panel.savedNone"),
            Some(count) => t!("desktop.spf.panel.savedCount", count = count),
            None => String::new(),
        };
        let count = self.saved.unwrap_or_default();
        let forget = Button::new("forget", text("panel.forget"))
            .icon(Lucide::Undo2)
            .disabled(count == 0)
            .on_click(cx.listener(move |page, _, window, cx| page.forget(count, window, cx)));
        groups()
            .children(Spf::notes(&self.spf, &[SpfFile::Main, SpfFile::Media], cx))
            .child(
                SettingGroup::new(text("panel.look"))
                    .child(
                        SettingRow::new("open-key", text("keys.actions.toggle_panel"))
                            .when_some(settings.key(SpfField::PanelKey), |row, key| row.control(Key::new(key.label())))
                            .control(keys_button("framework")),
                    )
                    .child(self.language(&held, locked))
                    .child(self.theme(held.light_panel, running))
                    .child(rows.percent(SpfField::PanelScale, [0.5, 2.5, 0.05]))
                    .child(rows.percent(SpfField::PanelOpacity, [0.25, 1., 0.05])),
            )
            .child(
                SettingGroup::new(text("panel.behaviour"))
                    .child(rows.switch(SpfField::SyncPreview))
                    .child(rows.choice(SpfField::KeyPolicy, &policy))
                    .child(rows.switch(SpfField::MaterialModsOnly))
                    .child(rows.switch(SpfField::AutoReload)),
            )
            .child(Self::media(&rows, settings, &self.spf))
            .child(
                SettingGroup::new("")
                    .child(SettingRow::new("saved", text("panel.saved")).description(saved).control(forget)),
            )
    }
}
