//! Single Mods of Silver Palace as SPF has them: their switches, keys and choices, in the running game and without it, and
//! their manifests. `spf` has the rest.

use crate::{
    desktop::notifications::notify_all_mods_changed,
    games::{
        definitions::SILVER_PALACE,
        pak::{
            files,
            spf::{
                self as service,
                choices::{self, Chosen},
                keys, running, tools as programs,
            },
        },
    },
    overlay::game_picture,
    prelude::*,
};

pub use crate::games::pak::{
    SPF_FAILURES,
    spf::{
        choices::{ChoiceBackup, ChosenItem, Given},
        page::SpfMod,
        tools::{Message, Report, Tools},
    },
};

use super::spf::{Applied, KeyChange, SpfKeyTarget};

/// What the page of a Mod shows. Asks the running game.
pub fn page(folder: &Path) -> SpfMod {
    service::page::read(&service::root(), &service::control(), folder)
}

/// Changes a key of a Mod.
pub fn set_key(target: &SpfKeyTarget, change: &KeyChange) -> Result<Applied> {
    operation_log::run("settings:spf-key", json!({ "name": target, "choice": change }), || {
        keys::change(&service::root(), &service::control(), target, change)
    })
}

/// Pauses what the manifests of a Mod do in the running game, or has it go on. The answer is whether it also replaces
/// files, which stay as they are until the next start.
pub fn set_paused(folder: &Path, paused: bool) -> Result<bool> {
    operation_log::run("spf:pause-mod", json!({ "path": folder, "enabled": !paused }), || {
        let control = service::control();
        let folders = [folder.to_path_buf()];
        let (generation, all) = running::programs(&control)?;
        let own: Vec<_> = running::inside(&all, &folders).cloned().collect();
        ensure!(!own.is_empty(), t!("desktop.spf.mods.notLoaded"));
        running::set_paused(&control, generation, &own, paused)?;
        Ok(files::has_packages(folder))
    })
}

/// Whether a Mod also replaces files of the game.
pub fn replaces_files(folder: &Path) -> bool {
    files::has_packages(folder)
}

/// Gives a Mod its author's values again. What there was is kept and can be given back. Changed keys stay. False when
/// nothing was chosen.
pub fn reset(folder: &Path) -> Result<bool> {
    operation_log::run("spf:reset-mod", folder, || {
        let (root, control) = (service::root(), service::control());
        let chosen = Chosen::now(&root, &control);
        let has_choices = !chosen.in_words(folder).is_empty();
        choices::back_up(folder, chosen.of(folder))?;
        let ids: Vec<String> = service::manifest::declared(folder).into_iter().map(|declared| declared.id).collect();
        service::forget(Some(&ids))?;
        Ok(has_choices)
    })
}

/// Keeps what is chosen in a Mod now. False when there is nothing new to keep.
pub fn back_up(folder: &Path) -> Result<bool> {
    operation_log::run("spf:back-up-choices", folder, || {
        choices::back_up(folder, Chosen::now(&service::root(), &service::control()).of(folder))
    })
}

/// Goes back to the choices of this time, after keeping the present ones.
pub fn restore(folder: &Path, time: i64) -> Result<Given> {
    operation_log::run("spf:restore-choices", json!({ "path": folder, "time": time }), || {
        let (root, control) = (service::root(), service::control());
        let backup = choices::backups(folder).into_iter().find(|backup| backup.time == time);
        let backup = backup.with_context(|| t!("desktop.spf.mods.backupGone"))?;
        choices::back_up(folder, Chosen::now(&root, &control).of(folder))?;
        choices::give(&root, &control, &[(folder.to_path_buf(), backup.choices)])
    })
}

pub fn backups(folder: &Path) -> Vec<ChoiceBackup> {
    choices::backups(folder)
}

/// The programs for people who make Mods that come with the installed SPF.
pub fn tools() -> Tools {
    programs::tools()
}

/// Reads the manifests of a Mod as the game would.
pub fn check(folder: &Path) -> Result<Vec<Report>> {
    operation_log::run("spf:check-manifest", folder, || programs::check(folder))
}

/// Makes a manifest from what is in the packages of a Mod, without writing it.
pub fn draft(folder: &Path) -> Result<Report> {
    operation_log::run("spf:draft-manifest", folder, || programs::draft(folder))
}

/// Gives a Mod this manifest. The one before is among the backups of its scripts.
pub fn write(character_name: &str, folder: &Path, text: &str) -> Result<PathBuf> {
    operation_log::run("spf:write-manifest", folder, || {
        let file = programs::write(folder, text)?;
        notify_all_mods_changed(character_name, SILVER_PALACE);
        Ok(file)
    })
}

/// The running game without its interface, as a JPEG for a cover. The in-game window hides meanwhile.
pub fn take_picture() -> Result<Vec<u8>> {
    operation_log::run("spf:take-picture", (), || game_picture::take(SILVER_PALACE))
}
