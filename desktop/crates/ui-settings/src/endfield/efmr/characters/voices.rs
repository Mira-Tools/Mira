//! Single speakers with a voice language of their own. The game has names of its own for them, which EFMR hears once
//! somebody speaks.

use qaqr_core::{
    api::efmr::{self, VoiceChange, VoiceLanguage},
    task,
};
use qaqr_ui::prelude::*;

use super::super::state::Efmr;

/// Speakers that are listed though they have no language of their own, the last who spoke.
const HEARD: usize = 12;

fn text(key: &str) -> String {
    t!(format!("desktop.efmr.voices.{key}"))
}

pub struct VoicesGroup {
    efmr: Entity<Efmr>,
    heard: Vec<String>,
    /// The running game lacks what it takes, for everything or for short lines alone.
    lacking: (bool, bool),
}

impl VoicesGroup {
    pub fn new(efmr: Entity<Efmr>, cx: &mut Context<Self>) -> Self {
        cx.observe(&efmr, |_, _, cx| cx.notify()).detach();
        Self { efmr, heard: Vec::new(), lacking: (false, false) }
    }

    /// Looks who has spoken in the meantime.
    pub fn listen(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let heard = task::attempt(|| Ok(efmr::heard_speakers())).await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                this.heard = heard;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn tell(&mut self, lacking: (bool, bool), cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.lacking, lacking) != lacking {
            cx.notify();
        }
    }

    fn change(&self, change: VoiceChange, cx: &mut Context<Self>) {
        self.efmr.update(cx, |efmr, cx| {
            efmr.write(move || efmr::set_voice(&change), |status, voices| status.voices = Some(voices), cx);
        });
    }

    fn speaker(&self, name: &str, language: Option<VoiceLanguage>, cx: &mut Context<Self>) -> SettingRow {
        let chosen = name.to_owned();
        let languages = VoiceLanguage::ALL
            .into_iter()
            .fold(Select::new(SharedString::from(format!("{name}-language")), language).width(px(150.)).option(None, text("game")), |all, language| {
                all.option(Some(language), text(&format!("languages.{}", language.name())))
            })
            .on_change(cx.listener(move |group, language: &Option<VoiceLanguage>, _, cx| {
                group.change(VoiceChange::Speaker(chosen.clone(), *language), cx);
            }));
        SettingRow::new(SharedString::from(name.to_owned()), efmr::character_name(name).unwrap_or(name).to_owned()).control(languages)
    }
}

impl Render for VoicesGroup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(settings) = self.efmr.read(cx).read(cx).and_then(|status| status.voices.clone()) else {
            return SettingGroup::new("");
        };
        // An EFMR that leaves short lines alone has no packs either.
        let long_only = settings.short_lines.is_none();
        let group = SettingGroup::new(text("title")).description(text(if long_only { "summaryLong" } else { "summary" }));
        if let Some(fault) = settings.fault {
            return group.child(Efmr::broken(fault, cx));
        }
        let enabled = Switch::new("voices", settings.enabled)
            .on_change(cx.listener(|group, on: &bool, _, cx| group.change(VoiceChange::Enabled(*on), cx)));
        let (title, hint) = if long_only { ("enabled", "enabledHint") } else { ("change", "changeHint") };
        let lacks = settings.enabled && self.lacking.0;
        let enabled = SettingRow::new("voices", text(title)).description(text(hint)).control(enabled);
        let group = group.child(enabled.when(lacks, |row| row.note(Tone::Warning, t!("desktop.efmr.characters.unavailable"))));
        if !settings.enabled {
            return group;
        }
        let short = settings.short_lines.map(|on| {
            let switch = Switch::new("short-lines", on)
                .on_change(cx.listener(|group, on: &bool, _, cx| group.change(VoiceChange::ShortLines(*on), cx)));
            SettingRow::new("short-lines", text("shortLines"))
                .description(text("shortLinesHint"))
                .when(on && !lacks && self.lacking.1, |row| row.note(Tone::Warning, text("shortLinesLacking")))
                .control(switch)
        });
        let has = |name: &String| settings.speakers.iter().any(|(known, _)| known == name);
        let others = self.heard.iter().filter(|name| !has(name)).take(HEARD).map(|name| (name.clone(), None));
        let speakers = settings.speakers.iter().map(|(name, language)| (name.clone(), Some(*language))).chain(others);
        let speakers: Vec<_> = speakers.map(|(name, language)| self.speaker(&name, language, cx)).collect();
        let free = efmr::characters().filter(|(name, _)| !has(&(*name).to_owned()));
        let add = Combobox::new("add-speaker", None::<&'static str>).placeholder(text("add")).width(px(150.)).options(free).on_change(
            cx.listener(|group, name: &&'static str, _, cx| {
                group.change(VoiceChange::Speaker((*name).to_owned(), Some(VoiceLanguage::Japanese)), cx);
            }),
        );
        let again = IconButton::new("listen", Lucide::RefreshCw, text("again")).on_click(cx.listener(|group, _, _, cx| group.listen(cx)));
        group
            .action(again)
            .children(short)
            .children(speakers)
            .child(SettingRow::new("add-speaker", text("add")).description(text("addHint")).control(add))
    }
}
