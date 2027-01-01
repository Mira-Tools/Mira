//! What can be done to a Mod of Silver Palace through SPF.

use std::{path::PathBuf, rc::Rc};

use qaqr_core::{
    api::spf_mods::{self, ChoiceBackup, Given, Tools},
    error::Result,
    games::definitions::SILVER_PALACE,
    task,
};
use qaqr_ui::prelude::*;

use super::{CharacterMods, CharacterModsEvent};
use crate::mods::say;

/// What is known of SPF for the listed Mods.
#[derive(Default)]
pub(super) struct SpfState {
    tools: Tools,
    /// The Mods that were paused in the running game.
    paused: Vec<SharedString>,
    /// Of the Mod whose menu was opened last. Nothing while they are being read.
    backups: Option<(SharedString, Option<Rc<Vec<ChoiceBackup>>>)>,
}

impl CharacterMods {
    pub fn is_silver_palace(&self) -> bool {
        *self.game_id == *SILVER_PALACE
    }

    pub fn spf_tools(&self) -> Tools {
        self.spf.tools
    }

    pub(super) fn read_spf_tools(&mut self, cx: &mut Context<Self>) {
        if !self.is_silver_palace() {
            return;
        }
        cx.spawn(async move |this, cx| {
            let tools = task::attempt(|| Ok(spf_mods::tools())).await.unwrap_or_default();
            let _ = this.update(cx, |this, _| this.spf.tools = tools);
        })
        .detach();
    }

    pub fn is_paused(&self, name: &str) -> bool {
        self.spf.paused.iter().any(|paused| **paused == *name)
    }

    /// The page of a Mod learned it from the game.
    pub fn set_paused_known(&mut self, name: &str, paused: bool) {
        self.spf.paused.retain(|known| **known != *name);
        if paused {
            self.spf.paused.push(name.to_owned().into());
        }
    }

    /// The game changed something the page of the selected Mod shows.
    pub fn read_details_again(&mut self, cx: &mut Context<Self>) {
        if let Some(name) = self.selected.clone() {
            cx.emit(CharacterModsEvent::DetailsChanged(name));
        }
    }

    /// Runs `work` with the folder of a Mod and has its page read again.
    fn with_folder<T: Send + 'static>(
        &mut self,
        name: &str,
        cx: &mut Context<Self>,
        work: impl FnOnce(PathBuf) -> Result<T> + Send + 'static,
        then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        let Some(folder) = self.get(name).map(|item| item.path.clone()) else { return };
        let name = SharedString::from(name.to_owned());
        cx.spawn(async move |this, cx| {
            let result = task::attempt(move || work(folder)).await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(answer) => then(this, answer, cx),
                    Err(error) => say::error(error.to_string(), cx),
                }
                this.spf.backups = None;
                cx.emit(CharacterModsEvent::DetailsChanged(name));
                cx.notify();
            });
        })
        .detach();
    }

    /// Takes away what the manifest of a Mod does in the running game, or gives it back.
    pub fn pause_in_game(&mut self, name: &str, paused: bool, cx: &mut Context<Self>) {
        let (own, title) = (name.to_owned(), self.title(name));
        let work = move |folder: PathBuf| spf_mods::set_paused(&folder, paused);
        self.with_folder(name, cx, work, move |this, has_packages, cx| {
            this.set_paused_known(&own, paused);
            let text = match paused {
                true => t!("desktop.spf.mods.paused", name = title),
                false => t!("desktop.spf.mods.resumed", name = title),
            };
            let toast = Toast::new(text).success();
            match paused && has_packages {
                true => toast.detail(t!("desktop.spf.mods.packagesStay")).duration(std::time::Duration::from_secs(8)),
                false => toast,
            }
            .show(cx);
        });
    }

    /// Gives a Mod its author's values again. What there was can be brought back.
    pub fn reset_choices(&mut self, name: &str, cx: &mut Context<Self>) {
        let (own, title) = (name.to_owned(), self.title(name));
        let work = |folder: PathBuf| Ok((spf_mods::reset(&folder)?, spf_mods::backups(&folder).first().map(|backup| backup.time)));
        self.with_folder(name, cx, work, move |_, (had_any, backup), cx| {
            let Some(time) = backup.filter(|_| had_any) else {
                return say::info(t!("desktop.spf.mods.nothingChosen", name = title), cx);
            };
            let this = cx.weak_entity();
            let undo = move |_: &mut Window, cx: &mut App| {
                let _ = this.update(cx, |this, cx| this.restore_choices(&own, time, cx));
            };
            Toast::new(t!("desktop.spf.mods.reset", name = title)).success().action(t!("desktop.spf.mods.undo"), undo).show(cx);
        });
    }

    pub fn back_up_choices(&mut self, name: &str, cx: &mut Context<Self>) {
        self.with_folder(name, cx, |folder| spf_mods::back_up(&folder), |_, is_new, cx| match is_new {
            true => say::success(t!("desktop.spf.mods.backedUp"), cx),
            false => say::info(t!("desktop.spf.mods.nothingNew"), cx),
        });
    }

    pub fn restore_choices(&mut self, name: &str, time: i64, cx: &mut Context<Self>) {
        let title = self.title(name);
        self.with_folder(name, cx, move |folder| spf_mods::restore(&folder, time), move |_, given: Given, cx| {
            match given.waiting {
                0 => say::success(t!("desktop.spf.mods.restored", name = title), cx),
                _ => say::info(t!("desktop.spf.mods.restoredLater", name = title), cx),
            }
        });
    }

    /// The kept choices of a Mod, the newest first. The first call for a Mod reads them; the windows are drawn again when
    /// they are there.
    pub fn choice_backups(&mut self, name: &str, cx: &mut Context<Self>) -> Option<Rc<Vec<ChoiceBackup>>> {
        if let Some((known, backups)) = &self.spf.backups
            && **known == *name
        {
            return backups.clone();
        }
        let folder = self.get(name)?.path.clone();
        let name = SharedString::from(name.to_owned());
        self.spf.backups = Some((name.clone(), None));
        cx.spawn(async move |this, cx| {
            let backups = task::attempt(move || Ok(spf_mods::backups(&folder))).await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                if this.spf.backups.as_ref().is_some_and(|(known, _)| *known == name) {
                    this.spf.backups = Some((name, Some(Rc::new(backups))));
                    cx.refresh_windows();
                }
            });
        })
        .detach();
        None
    }

    /// Uses what the game shows now as the cover of a Mod. The in-game window hides for a moment.
    pub fn take_cover(&mut self, name: &str, cx: &mut Context<Self>) {
        let name = name.to_owned();
        cx.spawn(async move |this, cx| {
            let picture = task::attempt(spf_mods::take_picture).await;
            let _ = this.update(cx, |this, cx| match picture {
                Ok(bytes) => this.set_preview_bytes(&name, bytes, cx),
                Err(error) => say::error(error.to_string(), cx),
            });
        })
        .detach();
    }
}
