//! Who keeps dashing while the key is held.

use qaqr_core::api::efmr::{self, Dash, DashChange, DashSettings, DashSupport, KNOWN_DASHERS, Standing};
use qaqr_ui::prelude::*;

use super::super::state::Efmr;

fn text(key: &str) -> String {
    t!(format!("desktop.efmr.dash.{key}"))
}

fn change(efmr: &WeakEntity<Efmr>, change: DashChange, cx: &mut App) {
    let _ = efmr.update(cx, |efmr, cx| {
        efmr.write(move || efmr::set_dash(&change), |status, dash| status.dash = Some(dash), cx);
    });
}

/// `says` is what the file has about them. Without a word only those are in who were tried.
fn row(efmr: &Entity<Efmr>, name: &str, says: Option<bool>, support: Option<DashSupport>) -> SettingRow {
    let (owner, chosen) = (efmr.downgrade(), name.to_owned());
    let hint = support.and_then(|support| match support {
        DashSupport::None => Some("without"),
        DashSupport::Looping => Some("looping"),
        DashSupport::No => Some("unfit"),
        DashSupport::Unseen => Some("unseen"),
        DashSupport::Untested => Some("untested"),
        DashSupport::Verified => None,
    });
    let can = matches!(support, Some(DashSupport::Verified | DashSupport::Untested));
    let on = says.unwrap_or(support == Some(DashSupport::Verified));
    let switch = Switch::new(SharedString::from(format!("{name}-dash")), on)
        .on_change(move |on: &bool, _, cx| change(&owner, DashChange::Character(chosen.clone(), *on), cx));
    SettingRow::new(SharedString::from(name.to_owned()), efmr::character_name(name).unwrap_or(name).to_owned())
        .when(support == Some(DashSupport::Untested), |row| row.badge(Badge::new(text("unverified"))))
        .when_some(hint, |row, hint| row.description(text(hint)))
        // What was turned on before can still be turned off.
        .when(can || says.is_some(), |row| row.control(switch))
}

/// `known` is what the game said about characters, now or before it ended.
pub fn dash(efmr: &Entity<Efmr>, settings: &DashSettings, play: Option<&Dash>, known: Option<&Dash>, cx: &App) -> SettingGroup {
    let group = SettingGroup::new(text("title")).description(text("summary"));
    if let Some(fault) = settings.fault {
        return group.child(Efmr::broken(fault, cx));
    }
    let owner = efmr.downgrade();
    let enabled = Switch::new("dash", settings.enabled).on_change(move |on: &bool, _, cx| change(&owner, DashChange::Enabled(*on), cx));
    let lacks = settings.enabled && play.is_some_and(|play| play.state == Standing::Unavailable);
    let enabled = SettingRow::new("dash", text("enabled")).description(text("enabledHint")).control(enabled);
    let group = group.child(enabled.when(lacks, |row| row.note(Tone::Warning, t!("desktop.efmr.characters.unavailable"))));
    if !settings.enabled {
        return group;
    }
    // The game knows better than the list, and the file can name others.
    let mut people: Vec<(String, Option<DashSupport>)> =
        KNOWN_DASHERS.iter().map(|(name, support)| ((*name).to_owned(), Some(*support))).collect();
    let told = known.iter().flat_map(|known| &known.characters).filter(|one| one.support != DashSupport::None);
    let told = told.map(|one| (one.name.clone(), Some(one.support)));
    for (name, support) in told.chain(settings.characters.iter().map(|(name, _)| (name.clone(), None))) {
        match people.iter_mut().find(|(known, _)| known.eq_ignore_ascii_case(&name)) {
            Some(person) => person.1 = support.or(person.1),
            None => people.push((name, support)),
        }
    }
    let rows: Vec<_> = people.iter().map(|(name, support)| row(efmr, name, settings.says(name), *support)).collect();
    group.children(rows).child(div().py(px(10.)).text_size(text::SMALL).text_color(cx.tokens().fg3).child(text("others")))
}
