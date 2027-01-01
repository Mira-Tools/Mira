//! Whether Mods still fit the game after an update, by Mod: what of them matches, what goes by a new hash, and what
//! seems to have changed. `native/xxmi-runtime/qaqr/docs/match.md` explains how the engine finds that out.

use std::fs;

use super::{
    Engine,
    library::{Library, ModName},
    pipe::{self, Bones},
    said,
};
use crate::{games::endfield::control_pipe::Control, prelude::*};

/// What the engine found out about meshes, in its folder.
const RECORD: &str = "mira-remap.txt";
/// The feature of a build that can forget it while the game runs.
pub const FORGET: &str = "matches_forget";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MatchState {
    /// Something of it seems to be in the game in another form and does not work.
    Suspected,
    /// It follows the game's new form.
    Remapped,
    /// Nothing of it was in the game so far, which usually means that nobody wore it.
    Unseen,
    Fits,
}

/// The matches of all scripts of a Mod.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModMatches {
    /// Nothing for scripts outside the library.
    pub name: Option<ModName>,
    pub title: String,
    pub meshes: u32,
    pub mesh_hits: u32,
    pub remapped: u32,
    pub suspected: u32,
    pub textures: u32,
    pub texture_hits: u32,
    /// Why the suspected parts were left alone, for the player.
    pub doubts: Vec<String>,
}

impl ModMatches {
    pub fn state(&self) -> MatchState {
        match self {
            Self { suspected: 1.., .. } => MatchState::Suspected,
            Self { remapped: 1.., .. } => MatchState::Remapped,
            Self { mesh_hits: 0, texture_hits: 0, .. } => MatchState::Unseen,
            _ => MatchState::Fits,
        }
    }
}

/// How far the bone counts of scripts can be trusted in this version of the game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoneTrust {
    /// Too little was compared so far.
    Waiting(Bones),
    Good(Bones),
    /// None agrees, so nothing that depends on them is changed.
    Useless(Bones),
}

#[derive(Clone, Debug, PartialEq)]
pub struct MatchReport {
    /// Meshes of scripts may go by new hashes.
    pub remap: bool,
    /// The engine's word for why it does not look at meshes at all.
    pub disabled: Option<String>,
    pub bones: BoneTrust,
    /// The ones to look at come first.
    pub mods: Vec<ModMatches>,
}

fn by_mod(scripts: Vec<pipe::ScriptMatches>, library: &Library) -> Vec<ModMatches> {
    let mut mods: Vec<ModMatches> = Vec::new();
    for script in scripts {
        // The importer's own files match things of the game as well, which says nothing about a Mod.
        let Some(name) = script.path.as_deref().and_then(|path| library.mod_of(path)) else { continue };
        let known = mods.iter().position(|known| known.name.as_ref() == Some(&name));
        let place = known.unwrap_or_else(|| {
            mods.push(ModMatches { title: name.title(), name: Some(name), ..Default::default() });
            mods.len() - 1
        });
        let own = &mut mods[place];
        own.meshes += script.meshes;
        own.mesh_hits += script.mesh_hits;
        own.remapped += script.remapped;
        own.suspected += script.suspected;
        own.textures += script.textures;
        own.texture_hits += script.texture_hits;
        if let Some(doubt) = script.doubt.filter(|_| script.suspected > 0).map(|word| said::doubt(&word))
            && !own.doubts.contains(&doubt)
        {
            own.doubts.push(doubt);
        }
    }
    mods.sort_by(|left, right| left.state().cmp(&right.state()).then_with(|| left.title.cmp(&right.title)));
    mods
}

pub fn read(engine: &Engine) -> Result<MatchReport> {
    let found = pipe::matches(&engine.control())?;
    let bones = match found.bones {
        bones if !bones.usable => BoneTrust::Useless(bones),
        bones if bones.compared < 3 => BoneTrust::Waiting(bones),
        bones => BoneTrust::Good(bones),
    };
    Ok(MatchReport {
        remap: found.remap,
        disabled: found.disabled,
        bones,
        mods: by_mod(found.scripts, &Library::new(&engine.root)),
    })
}

/// Whether the engine has anything to forget.
pub fn has_record(engine: &Engine) -> bool {
    engine.root.join(RECORD).is_file()
}

/// Has the engine find everything out anew: at once in a running game, or with the next start. It holds the record
/// while the game runs and writes it back, so a build without the command only takes it when the game is closed.
pub fn forget(engine: &Engine) -> Result<()> {
    forget_through(engine, &engine.control())
}

fn forget_through(engine: &Engine, control: &Control) -> Result<()> {
    if control.is_running() {
        let features = control.status()?.features.unwrap_or_default();
        ensure!(features.iter().any(|feature| feature == FORGET), t!("desktop.engine.matches.forgetRunning"));
        return Ok(pipe::forget_matches(control)?);
    }
    match fs::remove_file(engine.root.join(RECORD)) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::{
        endfield::control_pipe::{
            Overrides,
            tests::{Answer, FakePipe},
        },
        engine::control::SPEC,
        test_files::write,
    };

    #[test]
    fn only_a_build_with_the_command_forgets_while_the_game_runs() {
        let folder = tempfile::tempdir().unwrap();
        let engine = super::super::tests::engine(folder.path());
        write(folder.path(), RECORD, "record");
        for (features, can) in [(json!(["matches"]), false), (json!(["matches", FORGET]), true)] {
            let pipe = FakePipe::serve(move |request| match request.command.as_str() {
                "status" => Answer::Json(json!({ "ok": true, "ready": true, "features": features.clone() })),
                _ => Answer::Json(json!({ "ok": true })),
            });
            assert_eq!(forget_through(&engine, &pipe.control(&SPEC)).is_ok(), can);
            assert_eq!(pipe.requests().last().unwrap() == "matches forget", can);
            assert!(has_record(&engine), "the engine clears its own record");
        }
        let stopped = Control::with(&SPEC, folder.path(), Overrides { process: Some(None), ..Default::default() });
        forget_through(&engine, &stopped).unwrap();
        assert!(!has_record(&engine));
    }

    #[test]
    fn scripts_are_added_up_by_mod_and_the_doubtful_ones_come_first() {
        let folder = tempfile::tempdir().unwrap();
        for file in ["安可/Coat/a.ini", "安可/Coat/b.ini", "安可/Hat/mod.ini", "长离/Dress/mod.ini", "长离/Ring/mod.ini"] {
            write(folder.path(), &format!("Mods/{file}"), "");
        }
        let script = |path: &str, meshes, mesh_hits, remapped, suspected, doubt: Option<&str>| pipe::ScriptMatches {
            path: Some(path.replace('/', "\\")),
            meshes,
            mesh_hits,
            remapped,
            suspected,
            doubt: doubt.map(str::to_owned),
            ..Default::default()
        };
        let scripts = vec![
            script("Mods/安可/Coat/a.ini", 4, 4, 0, 0, None),
            script("Core/WWMI/main.ini", 9, 0, 0, 0, None),
            script("Mods/安可/Hat/mod.ini", 2, 0, 0, 0, None),
            script("Mods/长离/Dress/mod.ini", 8, 8, 8, 0, None),
            script("Mods/安可/Coat/b.ini", 3, 0, 0, 2, Some("bones")),
            script("Mods/长离/Ring/mod.ini", 1, 1, 0, 0, Some("bones")),
            pipe::ScriptMatches { path: None, meshes: 1, ..Default::default() },
        ];
        let mods = by_mod(scripts, &Library::new(folder.path()));
        let shown: Vec<_> = mods.iter().map(|own| (own.title.as_str(), own.state(), own.meshes, own.doubts.len())).collect();
        assert_eq!(shown, [
            ("安可 / Coat", MatchState::Suspected, 7, 1),
            ("长离 / Dress", MatchState::Remapped, 8, 0),
            ("安可 / Hat", MatchState::Unseen, 2, 0),
            ("长离 / Ring", MatchState::Fits, 1, 0),
        ]);
        assert_eq!(mods[0].doubts, [said::doubt("bones")]);
    }
}
