//! Switching several versions for something that has no page to ask on: a preset, a rotation, a
//! key, a selection of many, the way back.

pub use super::service::LeftOut;
use super::{
    layout::ModName,
    service::{self, ReloadResult, SwitchSet, SwitchedVersion},
};
use crate::prelude::*;

#[derive(Clone, Debug, Default)]
pub struct Switched {
    pub changed: Vec<SwitchedVersion>,
    /// Versions that were asked for and are not in use.
    pub left_out: Vec<LeftOut>,
    /// The Mods are switched, but the running game did not take them.
    pub reload_error: Option<String>,
    pub reload: ReloadResult,
}

/// Uses versions and switches others off in one step. What is in their way makes room, and what
/// cannot be used is left out. A running game takes it over at once.
pub fn switch(r#use: Vec<ModName>, release: Vec<ModName>) -> Result<Switched> {
    switch_at(r#use, release, true)
}

/// Like [`switch`]. Without `live` a running game keeps what it shows until its next start.
pub fn switch_at(r#use: Vec<ModName>, release: Vec<ModName>, live: bool) -> Result<Switched> {
    if r#use.is_empty() && release.is_empty() {
        return Ok(Switched::default());
    }
    let wanted = r#use.clone();
    let done = service::switch_set(SwitchSet { r#use, release, only: false, later: !live })?;
    let gone = done.missing.into_iter().filter(|name| wanted.contains(name));
    let gone = gone.map(|version| LeftOut { version, reason: t!("arknights.errors.modMissing") });
    Ok(Switched {
        left_out: done.left_out.into_iter().chain(gone).collect(),
        changed: done.changed,
        reload_error: done.reload_error,
        reload: done.reload,
    })
}
