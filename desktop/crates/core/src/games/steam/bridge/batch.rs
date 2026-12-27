//! The batch button plans one result per game. Only new, unique store bindings go to
//! the regular installer. Shared timing needs one Spacewar option for the whole account.

use super::*;

#[derive(Default)]
struct Plan<'a> {
    keep: Vec<&'a str>,
    bind: Vec<GameRequest<'a>>,
    shared: Vec<&'a str>,
    missing: Vec<&'a str>,
    check: Vec<&'a str>,
    detected: Vec<(&'a str, String)>,
}

impl<'a> Plan<'a> {
    fn build(games: Vec<GameRequest<'a>>, statuses: &[SteamGameStatus], config: &Config) -> Result<Self> {
        let mut plan = Self::default();
        for mut game in games {
            let id = game.game_id;
            let state = statuses.iter().find(|s| s.game_id == id).ok_or_else(|| failure("resultMissing"))?;
            if state.error.is_some()
                || !state.steam_installed()
                || state.account_error.is_some()
                || (state.installed && state.phase.as_deref() != Some("enabled"))
            {
                plan.check.push(id);
                continue;
            }
            let path = state.game_path.as_deref().unwrap_or_default();
            if path.trim().is_empty() || !state.client_ready {
                plan.missing.push(id);
                continue;
            }
            let collision = |other: &SteamGameStatus| {
                other.game_id != id && other.app_id == state.app_id && (other.installed || other.ready())
            };
            if state.installed {
                // Never reinstall or repoint a working binding just to turn timing on.
                plan.keep.push(id);
            } else if state.ready() && state.app_id != Some(480) && !statuses.iter().any(collision) {
                game.app_id = state.app_id;
                game.game = Some(path.into());
                plan.bind.push(game);
            } else if state.app_id.is_some() && state.owned && !state.metadata_ready {
                // A known library entry with an unreadable version record needs attention.
                plan.check.push(id);
                continue;
            } else {
                plan.shared.push(id);
            }
            if config.game(id).is_some_and(|entry| entry.text("gamePath").trim().is_empty()) {
                plan.detected.push((id, path.to_owned()));
            }
        }
        Ok(plan)
    }

    fn count(&self) -> usize {
        self.keep.len() + self.bind.len() + self.shared.len()
    }

    fn preview(&self, statuses: &[SteamGameStatus], spacewar: &Shared) -> Message {
        let mut lines = Vec::new();
        let group = |key: &str, ids: &[&str]| {
            let names = ids.iter().map(|id| game_name(id)).collect::<Vec<_>>().join("、");
            t!(format!("settings.steam.batch.{key}"), games = names)
        };
        if !self.keep.is_empty() {
            lines.push(group("keep", &self.keep));
        }
        if !self.bind.is_empty() {
            lines.push(t!("settings.steam.batch.bind"));
            for game in &self.bind {
                let name = statuses
                    .iter()
                    .find(|s| s.game_id == game.game_id)
                    .and_then(|state| state.steam_name.as_deref())
                    .unwrap_or(game.game_id);
                lines.push(format!("{} → {name} ({})", game_name(game.game_id), game.app_id.unwrap_or_default()));
            }
        }
        if !self.shared.is_empty() {
            lines.push(group("shared", &self.shared));
        }
        if !self.missing.is_empty() {
            lines.push(group("skip", &self.missing));
        }
        if !self.check.is_empty() {
            lines.push(group("check", &self.check));
        }
        for (id, path) in &self.detected {
            lines.push(format!("{} · {}", game_name(id), t!("settings.steam.saveDetected", path = path)));
        }
        match spacewar {
            Shared::Setup => lines.push(t!("settings.steam.batch.setup")),
            Shared::Pending(reason) => lines.push(reason.clone()),
            Shared::Ready => {}
        }
        if !self.bind.is_empty() {
            lines.push(t!("backend.steamBridge.confirmationDetail"));
        }
        lines.push(t!("settings.steam.batch.summary"));
        Message {
            kind: MessageKind::Question,
            title: t!("backend.steamBridge.title"),
            message: t!("settings.steam.batch.title", count = self.count()),
            detail: lines.join("\n"),
            buttons: vec![t!("common.actions.cancel"), t!("backend.steamBridge.continue")],
            default_id: 0,
            cancel_id: 0,
        }
    }

    fn save(&self, config: &mut Config) -> Result<()> {
        let ids =
            self.keep.iter().copied().chain(self.bind.iter().map(|g| g.game_id)).chain(self.shared.iter().copied());
        for id in ids {
            let path = self.detected.iter().find(|(other, _)| *other == id);
            settings::change_game(config, id, |game| {
                if let Some((_, path)) = path
                    && game.text("gamePath").trim().is_empty()
                {
                    game.set("gamePath", path);
                }
                game.set(RECORD_TIME, true);
            })?;
        }
        Ok(())
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Shared {
    Ready,
    Setup,
    Pending(String),
}

impl Shared {
    fn from_status(status: SteamTiming) -> Result<Self> {
        ensure!(status.spacewar(), t!("settings.steam.batch.changed"));
        Ok(if !status.installed {
            Self::Pending(t!("settings.steam.batch.install"))
        } else if status.configured {
            Self::Ready
        } else if let Some(issue) = status.issue {
            Self::Pending(issue)
        } else if status.running {
            Self::Pending(t!("settings.steam.batch.close"))
        } else {
            Self::Setup
        })
    }
}

pub(super) fn apply(games: Vec<GameRequest>, statuses: &[SteamGameStatus]) -> Result<Option<SteamBridgeChange>> {
    let plan = Plan::build(games, statuses, &config::current())?;
    ensure!(plan.count() > 0, failure("noneReady"));
    let shared = plan.shared.first().copied();
    let spacewar = match shared {
        Some(id) => Shared::from_status(timing(id)?)?,
        None => Shared::Ready,
    };
    if dialogs::show(plan.preview(statuses, &spacewar)) != 1 {
        return Ok(None);
    }
    let mut warnings = Vec::new();
    if let Some(id) = shared {
        match spacewar {
            Shared::Setup => {
                let applied = timing_request(Action::SetupSpacewar, id)?;
                ensure!(applied.spacewar() && applied.configured, t!("settings.steam.batch.changed"));
            }
            Shared::Pending(reason) => warnings.push(t!("settings.steam.batch.pending", reason = reason)),
            Shared::Ready => {}
        }
    }
    if !plan.bind.is_empty() {
        let request = Request { action: Action::Apply, games: plan.bind.clone() };
        let answer = run(&program(), &request)?.accepted()?;
        warnings.extend(answer.warnings.unwrap_or_default());
    }
    config::update(|config| plan.save(config))?;
    settings::notify_games_changed();
    let message = t!(
        "settings.steam.batch.done",
        own = plan.keep.len() + plan.bind.len(),
        shared = plan.shared.len(),
        skipped = plan.check.len() + plan.missing.len()
    );
    Ok(Some(SteamBridgeChange { message: Some(message), warnings }))
}

#[cfg(test)]
mod tests;
