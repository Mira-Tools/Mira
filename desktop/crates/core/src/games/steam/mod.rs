//! Playing the official clients through Steam, with the Steam bridge program.

pub mod bridge;
mod store;
pub use store::parse_app_id;

pub use bridge::{
    ChannelId, LaunchMethod, SteamAutomation, SteamBridgeChange, SteamBridgeOptions, SteamBridgeStatus, SteamGameStatus, SteamCandidate,
};
