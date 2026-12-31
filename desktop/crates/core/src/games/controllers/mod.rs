//! Per-game controller choices. EFMR already implements both Steam Controller paths in the game.
//! The common choices stay saved while that loader is active and are never written to its INI.

mod direct;
mod link;
mod reports;

use super::{
    definitions::{ENDFIELD, SILVER_PALACE},
    endfield::{
        native_settings::{self, OptionField},
        service as endfield,
    },
    pak,
    settings,
};
use crate::{mods::loaders, prelude::*};
use reports::Device;

pub(crate) use direct::{HELPER, run};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ControllerField {
    SteamController,
    SteamInput,
    DualSense,
    DualSenseEdge,
    /// Show the game's PlayStation pictures for these two.
    PlayStationIcons,
}

impl ControllerField {
    fn key(self) -> &'static str {
        match self {
            Self::SteamController => "steamController",
            Self::SteamInput => "steamInput",
            Self::DualSense => "dualSenseXInput",
            Self::DualSenseEdge => "dualSenseEdgeXInput",
            Self::PlayStationIcons => "playStationIcons",
        }
    }

    fn is_on_at_first(self) -> bool {
        matches!(self, Self::SteamInput | Self::PlayStationIcons)
    }

    fn check(self, id: &str) -> Result<()> {
        ensure!(
            id == SILVER_PALACE || matches!(self, Self::SteamController | Self::SteamInput),
            t!("desktop.controllers.sonyUnavailable")
        );
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sony {
    pub dual_sense: bool,
    pub edge: bool,
    pub icons: bool,
}

impl Sony {
    pub fn any(self) -> bool {
        self.dual_sense || self.edge
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Direct {
    steam: bool,
    sony: Option<Sony>,
}

impl Direct {
    fn accepts(self, device: Device) -> bool {
        match device {
            Device::Steam => self.steam,
            Device::DualSense => self.sony.is_some_and(|sony| sony.dual_sense),
            Device::Edge => self.sony.is_some_and(|sony| sony.edge),
        }
    }

    fn any(self) -> bool {
        self.steam || self.sony.is_some_and(Sony::any)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ControllerSettings {
    pub steam_controller: bool,
    pub steam_input: bool,
    pub sony: Option<Sony>,
    pub efmr: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ControllerStatus {
    pub settings: ControllerSettings,
    /// SPF hands the controller to the game, so that no driver is needed.
    pub native: bool,
    /// Whether the driver is there, when it is needed.
    pub driver_ready: Option<bool>,
}

fn managed(id: &str) -> bool {
    id == ENDFIELD && endfield::is_efmr_current() && loaders::primary_enabled(ENDFIELD)
}

impl ControllerSettings {
    fn from_game(game: &GameConfig, efmr: bool) -> Self {
        let flag = |field: ControllerField| game.flag(field.key(), field.is_on_at_first());
        Self {
            steam_controller: flag(ControllerField::SteamController),
            steam_input: flag(ControllerField::SteamInput),
            sony: (game.id() == SILVER_PALACE).then(|| Sony {
                dual_sense: flag(ControllerField::DualSense),
                edge: flag(ControllerField::DualSenseEdge),
                icons: flag(ControllerField::PlayStationIcons),
            }),
            efmr,
        }
    }

    fn direct(self) -> Direct {
        Direct { steam: self.steam_controller && !self.steam_input && !self.efmr, sony: self.sony }
    }

    fn route(self) -> Routing {
        if self.steam_controller && self.steam_input {
            Routing::Steam
        } else if self.steam_controller || self.direct().any() {
            Routing::Direct
        } else {
            Routing::Default
        }
    }
}

/// Direct input keeps the overlay from creating a second gamepad. The bridge can still count play time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Routing {
    #[default]
    Default,
    Steam,
    Direct,
}

fn effective(game: &GameConfig) -> ControllerSettings {
    let mut options = ControllerSettings::from_game(game, managed(&game.id()));
    if options.efmr {
        let efmr = endfield::efmr();
        let native = native_settings::native_options(&efmr.root, efmr.version().as_deref());
        options.steam_controller = native.is_on(OptionField::SteamController);
        options.steam_input = native.is_on(OptionField::SteamInput);
    }
    options
}

pub(super) fn routing(id: &str) -> Routing {
    settings::game(id).map(|game| effective(&game).route()).unwrap_or_default()
}

/// What SPF does for the controllers of a start. Nothing when none is read directly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ForSpf {
    pub icons: bool,
}

pub(super) fn for_spf() -> Option<ForSpf> {
    let direct = effective(&settings::game(SILVER_PALACE)?).direct();
    direct.any().then(|| ForSpf { icons: direct.sony.is_some_and(|sony| sony.any() && sony.icons) })
}

pub(crate) fn status(id: &str) -> Result<ControllerStatus> {
    let game = settings::settings_game(Some(id))?;
    let settings = ControllerSettings::from_game(&game, managed(id));
    let native = id == SILVER_PALACE && pak::spf::takes_controllers();
    let driver_ready = (settings.direct().any() && !native).then(|| vigem_client::Client::connect().is_ok());
    Ok(ControllerStatus { settings, native, driver_ready })
}

pub(crate) fn set(id: &str, field: ControllerField, enabled: bool) -> Result<ControllerStatus> {
    field.check(id)?;
    ensure!(!managed(id), t!("desktop.controllers.managed"));
    settings::update_game(id, |game| game.set(field.key(), enabled))?;
    status(id)
}

/// Only after a successful launch. A missing optional controller driver never fails or retries the game.
pub(super) fn launched(game: &GameConfig, program: Option<&Path>) -> Option<String> {
    let settings = effective(game);
    let id = game.id();
    let direct = settings.direct();
    if direct.any()
        && let Some(program) = program
        && let Err(error) = direct::start(&id, program, direct, id == SILVER_PALACE && pak::has_controller())
    {
        warn!("Controller helper ({id}): {error:#}");
        return Some(t!("desktop.controllers.notStarted", reason = error));
    }
    None
}

#[cfg(test)]
mod tests;
