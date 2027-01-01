//! Packs of voices for EFMR, from wherever files are given to the program.

use std::path::PathBuf;

use qaqr_core::{
    api::efmr::{self, PackImport, is_voice_pack},
    error::Result,
    task,
};
use qaqr_ui::prelude::*;

const KEY: &str = "voice-packs";

fn text(key: &str) -> String {
    t!(format!("desktop.efmr.packs.{key}"))
}

/// What a drop of these files would do, when all of them are packs of voices.
pub fn drop_plan(paths: &[PathBuf]) -> Option<DropPlan> {
    let all = !paths.is_empty() && paths.iter().all(|path| is_voice_pack(path));
    all.then(|| DropPlan::new(text("drop")).detail(text("dropDetail")).icon(Lucide::AudioLines))
}

/// Imports the packs among these files and hands back the others.
pub fn take(paths: Vec<PathBuf>, cx: &mut App) -> Vec<PathBuf> {
    let (packs, others): (Vec<PathBuf>, Vec<PathBuf>) = paths.into_iter().partition(|path| is_voice_pack(path));
    if !packs.is_empty() {
        import(move || efmr::import_voice_packs(&packs).map(Some), |_| (), cx);
    }
    others
}

/// Runs an import and says how it went. `done` is called once something came in.
pub fn import(
    work: impl FnOnce() -> Result<Option<PackImport>> + Send + 'static,
    done: impl FnOnce(&mut App) + 'static,
    cx: &mut App,
) {
    cx.spawn(async move |cx| {
        let answer = task::attempt(work).await;
        cx.update(|cx| match answer {
            Ok(Some(import)) => {
                if let Some(toast) = told(&import, cx) {
                    toast.key(KEY).show(cx);
                }
                if !import.files.is_empty() {
                    done(cx);
                }
            }
            Ok(None) => {}
            Err(error) => Toast::error(&error).key(KEY).show(cx),
        });
    })
    .detach();
}

/// Nothing when every pack was left out on purpose.
fn told(import: &PackImport, cx: &App) -> Option<Toast> {
    let failed: Vec<String> = import.failed.iter().map(|(file, reason)| format!("{file}: {reason}")).collect();
    let toast = match (import.names.as_slice(), failed.is_empty()) {
        ([], true) => return None,
        ([], false) => return Some(Toast::new(text("failed")).danger().detail(failed.join("\n"))),
        ([name], _) => Toast::new(t!("desktop.efmr.packs.importedOne", name = name)),
        (names, _) => Toast::new(t!("desktop.efmr.packs.imported", count = names.len())),
    };
    let toast = if failed.is_empty() { toast.success().detail(text("later")) } else { toast.warning().detail(failed.join("\n")) };
    let page = Route::GameSettings(Some("efmr-characters".into()));
    let session = cx.session().read(cx);
    // The settings are those of the current game.
    let is_away = session.is_game("endfield") && *session.route() != page;
    Some(if is_away { toast.action(text("show"), move |_, cx| session::open(page.clone(), cx)) } else { toast })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::drop_plan;

    #[test]
    fn packs_are_told_apart_from_mods() {
        let files = |names: &[&str]| names.iter().map(PathBuf::from).collect::<Vec<_>>();
        assert!(drop_plan(&files(&["D:/a.bevoice", "D:/b.BEVOICE"])).is_some());
        for mods in [&["D:/a.bevoice", "D:/mod.zip"][..], &["D:/bevoice"], &[]] {
            assert!(drop_plan(&files(mods)).is_none(), "{mods:?}");
        }
    }
}
