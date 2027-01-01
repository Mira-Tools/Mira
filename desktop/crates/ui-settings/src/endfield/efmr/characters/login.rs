//! Who stands in the picture of the login.

use qaqr_core::api::efmr::{self, Login, LoginChange, LoginSettings, Standing};
use qaqr_ui::prelude::*;

use super::super::state::Efmr;

fn text(key: &str) -> String {
    t!(format!("desktop.efmr.login.{key}"))
}

fn change(efmr: &WeakEntity<Efmr>, change: LoginChange, cx: &mut App) {
    let _ = efmr.update(cx, |efmr, cx| {
        efmr.write(move || efmr::set_login(&change), |status, login| status.login = Some(login), cx);
    });
}

/// What the game calls somebody, or the name in its files.
fn called(name: &str) -> String {
    efmr::character_name(name).unwrap_or(name).to_owned()
}

pub fn login(efmr: &Entity<Efmr>, settings: &LoginSettings, play: Option<&Login>, cx: &App) -> SettingGroup {
    let group = SettingGroup::new(text("title")).description(text("summary"));
    if let Some(fault) = settings.fault {
        return group.child(Efmr::broken(fault, cx));
    }
    let owner = || efmr.downgrade();
    let chosen = (!settings.character.is_empty()).then(|| settings.character.clone());
    let enabled = {
        let owner = owner();
        Switch::new("login", settings.enabled)
            .disabled(chosen.is_none() && !settings.enabled)
            .on_change(move |on: &bool, _, cx| change(&owner, LoginChange::Enabled(*on), cx))
    };
    let mut people: Vec<(String, String)> = match play.filter(|play| !play.characters.is_empty()) {
        Some(play) => play.characters.iter().map(|name| (name.clone(), called(name))).collect(),
        None => efmr::characters().map(|(name, called)| (name.to_owned(), called.to_owned())).collect(),
    };
    people.extend(chosen.iter().filter(|name| !people.iter().any(|(known, _)| known == *name)).map(|name| (name.clone(), called(name))).collect::<Vec<_>>());
    let character = {
        let owner = owner();
        Combobox::new("login-character", chosen.clone())
            .placeholder(text("choose"))
            .width(px(200.))
            .options(people)
            .on_change(move |name: &String, _, cx| change(&owner, LoginChange::Character(name.clone()), cx))
    };
    // The game may not have read yet who was chosen.
    let is_chosen = |name: &str| name.eq_ignore_ascii_case(settings.character.trim_end_matches("_postmodel"));
    let told = play.filter(|play| play.motions_of.as_deref().is_some_and(is_chosen));
    let motions = told.map(|play| play.motions.clone()).unwrap_or_default();
    let hint = match play {
        _ if !motions.is_empty() => None,
        _ if told.is_some() => Some("motionNone"),
        Some(play) if is_chosen(play.character.trim_end_matches("_postmodel")) => Some("motionReading"),
        Some(play) if play.state != Standing::Off => Some("motionReload"),
        _ => Some("motionHint"),
    };
    let kept = (!settings.motion.is_empty() && !motions.contains(&settings.motion)).then(|| settings.motion.clone());
    let motion = {
        let owner = owner();
        let names = kept.into_iter().chain(motions.iter().cloned()).map(|name| (Some(name.clone()), name));
        Combobox::new("login-motion", Some(Some(settings.motion.clone()).filter(|name| !name.is_empty())))
            .width(px(200.))
            .option(None, text("auto"))
            .options(names)
            .on_change(move |name: &Option<String>, _, cx| change(&owner, LoginChange::Motion(name.clone()), cx))
    };
    let problem = play.filter(|_| settings.enabled).and_then(|play| match play.state {
        Standing::Unavailable => Some(t!("desktop.efmr.characters.unavailable")),
        _ => play.problem.clone(),
    });
    group
        .child(
            SettingRow::new("login", text("enabled"))
                .when(chosen.is_none(), |row| row.description(text("chooseFirst")))
                .disabled(chosen.is_none())
                .control(enabled),
        )
        .child(
            SettingRow::new("login-character", text("character"))
                .when_some(problem, |row, problem| row.note(Tone::Warning, problem))
                .control(character),
        )
        .when(chosen.is_some(), |group| {
            let row = SettingRow::new("login-motion", text("motion")).control(motion);
            group.child(row.when_some(hint, |row, hint| row.description(text(hint))))
        })
}
