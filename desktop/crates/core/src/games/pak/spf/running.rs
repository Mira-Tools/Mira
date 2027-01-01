//! The Mods SPF has loaded in the running game, and pausing some of them.

use std::{
    collections::HashSet,
    sync::{Mutex, PoisonError},
};

use super::{
    control::SPEC,
    pipe::{self, Answer},
};
use crate::{games::endfield::control_pipe::Control, prelude::*};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Program {
    pub index: u32,
    pub id: String,
    /// The folder of its manifest.
    pub root: PathBuf,
    pub paused: bool,
}

/// What was paused in which process. SPF tells it only of Mods that have controls.
static PAUSED: Mutex<(u32, Option<HashSet<String>>)> = Mutex::new((0, None));

fn remember(control: &Control, id: &str, paused: bool) {
    let mut known = PAUSED.lock().unwrap_or_else(PoisonError::into_inner);
    let process = SPEC.game_process(&control.root).unwrap_or_default();
    if known.0 != process {
        *known = (process, None);
    }
    let ids = known.1.get_or_insert_default();
    if paused { ids.insert(id.to_owned()) } else { ids.remove(id) };
}

fn is_remembered(control: &Control, id: &str) -> bool {
    let known = PAUSED.lock().unwrap_or_else(PoisonError::into_inner);
    known.0 == SPEC.game_process(&control.root).unwrap_or_default() && known.1.as_ref().is_some_and(|ids| ids.contains(id))
}

/// Every Mod SPF speaks of, with the generation its number belongs to. The list has those with controls, the other two
/// those with keys and those on somebody in the scene.
pub(crate) fn programs(control: &Control) -> Answer<(u32, Vec<Program>)> {
    let list = control.list()?.list;
    let mut programs: Vec<Program> = list
        .programs
        .into_iter()
        .map(|program| Program { index: program.index, id: program.id, root: program.root.into(), paused: program.paused })
        .collect();
    let keys = pipe::hotkeys(control).unwrap_or_default().keys.into_iter();
    let keys = keys.map(|key| (key.mod_index, key.mod_id, key.root));
    let active = pipe::active(control).unwrap_or_default().mods.into_iter().map(|item| (item.index, item.id, item.root));
    for (index, id, root) in keys.chain(active) {
        if !programs.iter().any(|known| known.index == index) {
            programs.push(Program { index, paused: is_remembered(control, &id), id, root: root.into() });
        }
    }
    Ok((list.generation.unwrap_or_default(), programs))
}

/// Pauses these Mods, or has them go on.
pub(crate) fn set_paused(control: &Control, generation: u32, programs: &[Program], paused: bool) -> Answer<()> {
    for program in programs.iter().filter(|program| program.paused != paused) {
        pipe::pause(control, generation, program.index, paused)?;
        remember(control, &program.id, paused);
    }
    Ok(())
}

/// Those whose manifest lies in one of the folders.
pub(crate) fn inside<'a>(programs: &'a [Program], folders: &'a [PathBuf]) -> impl Iterator<Item = &'a Program> {
    programs.iter().filter(|program| folders.iter().any(|folder| paths::is_inside(&program.root, folder)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::endfield::control_pipe::tests::{Answer, FakePipe};

    #[test]
    fn mods_without_controls_are_known_by_their_keys_and_by_who_wears_them() {
        let pipe = FakePipe::serve(|request| {
            Answer::Json(match request.command.as_str() {
                "status" => json!({ "ok": true, "ready": true, "generation": 4 }),
                "list" => json!({ "ok": true, "generation": 4, "programs": [{ "index": 1, "id": "Coat", "root": r"D:\Mods\A\Coat", "paused": true }] }),
                "hotkeys" => json!({ "ok": true, "generation": 4, "keys": [{ "mod": "Hat", "modIndex": 2, "root": r"D:\Mods\A\Hat" },
                    { "mod": "Coat", "modIndex": 1, "root": r"D:\Mods\A\Coat" }] }),
                "active" => json!({ "ok": true, "mods": [{ "index": 3, "id": "Skin", "root": r"D:\Mods\B\Skin" }] }),
                _ => json!({ "ok": true }),
            })
        });
        let control = pipe.control(&SPEC);
        let (generation, all) = programs(&control).unwrap();
        let shown: Vec<_> = all.iter().map(|program| (program.index, program.id.as_str(), program.paused)).collect();
        assert_eq!(shown, [(1, "Coat", true), (2, "Hat", false), (3, "Skin", false)]);
        let of_a = |all: &[Program]| -> Vec<Program> { inside(all, &[r"D:\Mods\A".into()]).cloned().collect() };
        pipe.requests();
        set_paused(&control, generation, &of_a(&all), true).unwrap();
        assert_eq!(pipe.requests(), ["pause 4 2 1"]);
        // SPF does not tell it of a Mod without controls.
        let all = programs(&control).unwrap().1;
        assert!(all[1].paused && !all[2].paused);
        pipe.requests();
        set_paused(&control, generation, &of_a(&all), false).unwrap();
        assert_eq!(pipe.requests(), ["pause 4 1 0", "pause 4 2 0"]);
        assert!(!programs(&control).unwrap().1[1].paused);
    }
}
