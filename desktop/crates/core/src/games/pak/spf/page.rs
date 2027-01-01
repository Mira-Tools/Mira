//! What the page of one Mod shows of SPF.

use super::{
    choices::{self, ChoiceBackup, Chosen, ChosenItem},
    keys::{self, SpfKeyRow},
    manifest::{self, Declared},
    pipe::{self, LoadError},
    running,
    tools::{self, Tools},
};
use crate::{
    games::{endfield::control_pipe::Control, pak::files},
    prelude::*,
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SpfMod {
    /// What its manifests say about it. Empty for a Mod without switches.
    pub manifests: Vec<Declared>,
    pub keys: Vec<SpfKeyRow>,
    /// It is in the running game, where its keys and choices can be changed.
    pub loaded: bool,
    /// The game runs without it. Nothing that is saved for it can be changed before the game has ended.
    pub waits: bool,
    pub paused: bool,
    /// What was chosen in it, where that is not the author's own.
    pub chosen: Vec<ChosenItem>,
    pub errors: Vec<LoadError>,
    /// It also replaces files of the game, which stay as they are until the next start.
    pub has_packages: bool,
    /// The newest first.
    pub backups: Vec<ChoiceBackup>,
    pub tools: Tools,
}

pub(crate) fn read(root: &Path, control: &Control, folder: &Path) -> SpfMod {
    let manifests = manifest::declared(folder);
    let mut page = SpfMod { has_packages: files::has_packages(folder), tools: tools::tools(), ..Default::default() };
    if manifests.is_empty() {
        return page;
    }
    let is_running = control.is_running();
    let folders = [folder.to_path_buf()];
    if is_running {
        let programs = running::programs(control).map(|(_, programs)| programs).unwrap_or_default();
        let own: Vec<_> = running::inside(&programs, &folders).collect();
        page.loaded = !own.is_empty();
        page.paused = page.loaded && own.iter().all(|program| program.paused);
        let is_own = |error: &LoadError| {
            // What is wrong with SPF's own files and with works has no Mod.
            let is_named = !error.mod_id.is_empty() && manifests.iter().any(|own| own.id.eq_ignore_ascii_case(&error.mod_id));
            is_named || paths::is_inside(&error.file, folder)
        };
        page.errors = pipe::errors(control).unwrap_or_default().errors.into_iter().filter(is_own).collect();
    }
    page.waits = is_running && !page.loaded;
    page.keys = keys::of_mod(root, folder, control);
    page.chosen = Chosen::now(root, control).in_words(folder);
    page.backups = choices::backups(folder);
    page.manifests = manifests;
    page
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::{
        endfield::control_pipe::{
            Overrides,
            tests::{Answer, FakePipe},
        },
        pak::spf::control::SPEC,
        test_files::write,
    };

    #[test]
    fn a_mod_is_shown_as_it_is_saved_or_as_the_running_game_has_it() {
        let folder = tempfile::tempdir().unwrap();
        let (root, coat) = (folder.path().join("SPF"), folder.path().join("lib/阿芙/Coat"));
        write(&coat, "mod.ini", "[Mod]\nid=Coat\nauthor=A\n[ToggleGroupSleeves]\nlabel=袖子\nkey=F9\nstate.0.label=有\nstate.1.label=无\n");
        write(&coat, "x_P.pak", "");
        write(&root, "state.ini", "[State.coat]\n$group_sleeves=1\nkey.group:sleeves=F8\n");
        let stopped = Control::with(&SPEC, &root, Overrides { process: Some(None), ..Default::default() });
        let page = read(&root, &stopped, &coat);
        assert_eq!((page.keys.len(), page.keys[0].key.as_ref().unwrap().label()), (1, "F8".to_owned()));
        assert_eq!((page.chosen[0].label.as_str(), page.chosen[0].value.as_str()), ("袖子", "无"));
        assert!(page.keys[0].is_changed() && page.has_packages && !page.loaded && !page.waits);

        let place = coat.to_string_lossy().into_owned();
        let pipe = FakePipe::serve(move |request| {
            Answer::Json(match request.command.as_str() {
                "status" => json!({ "ok": true, "ready": true, "generation": 4 }),
                "list" => json!({ "ok": true, "generation": 4, "programs": [{ "index": 1, "id": "Coat", "root": place, "paused": true,
                    "groups": [{ "index": 0, "label": "袖子", "state": 0, "states": ["有", "无"] }] }] }),
                "hotkeys" => json!({ "ok": true, "generation": 4, "keys": [{ "index": 3, "mod": "Coat", "modIndex": 1, "root": place,
                    "binding": "group:sleeves", "label": "袖子", "key": "F7", "default": "F9", "enabled": true }] }),
                "errors" => json!({ "ok": true, "errors": [{ "mod": "Coat", "line": 3, "text": "a" }, { "mod": "Hat", "text": "b" }] }),
                _ => json!({ "ok": false, "error": "unknown_command" }),
            })
        });
        let page = read(&root, &Control::with(&SPEC, &root, pipe.overrides()), &coat);
        assert!(page.loaded && page.paused && page.chosen.is_empty());
        assert_eq!((page.keys[0].key.as_ref().unwrap().label(), page.errors.len()), ("F7".to_owned(), 1));

        // Another Mod is in the game: this one is as it is saved.
        let other = folder.path().join("lib/阿芙/New");
        write(&other, "mod.ini", "[Mod]\nid=New\n[KeyX]\nkey=F6\n");
        let page = read(&root, &Control::with(&SPEC, &root, pipe.overrides()), &other);
        assert!(page.waits && page.keys[0].key.as_ref().unwrap().label() == "F6" && page.errors.is_empty());
    }
}
