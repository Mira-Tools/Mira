//! The engine's side of the control pipe, `native/xxmi-runtime/qaqr/docs/control.md`.

use super::{Engine, support};
use crate::games::{
    endfield::control_pipe::{Control, Controls, Spec},
    settings,
};

pub static SPEC: Spec = Spec {
    name: "XXMI",
    prefix: "xxmi/1",
    pipe_name: r"\\.\pipe\XXMI.Control.",
    status_file: "loader-status.json",
    runtime_file: "d3d11.dll",
    // The number says nothing about the channel: the original authors count on without it. A program that does not
    // name the pipe is older than the first one that does.
    read_version: |bytes| (!support::of(bytes).control).then(|| "0.0.0.0".to_owned()),
    first_version: [0, 0, 0, 1],
    long: &["reload"],
    controls: Controls { scripts: true, stop: true, variables: true, switched_animations: false },
    texts: "desktop.engine.control",
};

/// The engine of a game whose Mods it loads and which serves the channel. Nothing for other loaders and older builds,
/// where the caller presses keys.
pub fn control_for(game_id: &str) -> Option<Control> {
    if settings::primary_loader(game_id).is_some_and(|loader| loader.data_root.is_some()) {
        return None;
    }
    let engine = Engine::of(game_id)?;
    engine.support().control.then(|| engine.control())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        games::endfield::{
            control_pipe::{
                Overrides,
                tests::{Answer, FakePipe},
            },
            controls::{ControlKind, ControlSource, UseKind},
            efmr_control_list,
        },
        prelude::*,
    };

    #[test]
    fn script_keys_variables_and_tracks_are_used_in_the_words_of_the_engine() {
        let list = json!({ "ok": true, "generation": 2, "menus": [],
            "animations": [
                { "index": 0, "source": "Mods\\Role\\Coat\\body.ini", "name": "Idle", "group": "", "active": true, "paused": false, "speed": 1 },
                { "index": 1, "source": "Mods\\Role\\Coat\\body.ini", "name": "Pulse", "group": "", "active": true, "paused": true,
                    "speed": 0.5, "driven": true, "stopped": true, "finished": false }],
            "keys": [
                { "index": 4, "scope": "mods\\role\\coat\\mod.ini", "section": "keycoat", "type": "cycle", "keys": ["no_modifiers f8"],
                    "back": ["f6"], "steps": 3, "current": 1, "on": false,
                    "variables": [{ "index": 7, "name": "$\\mods\\role\\coat\\mod.ini\\coat", "value": 1 }] },
                { "index": 5, "scope": "mods\\role\\coat\\mod.ini", "section": "keyhat", "type": "toggle", "keys": [], "back": [],
                    "steps": 2, "current": null, "on": true,
                    "variables": [{ "index": 7, "name": "$\\mods\\role\\coat\\mod.ini\\coat", "value": 1 },
                        { "index": 8, "name": "$\\mods\\role\\coat\\mod.ini\\hat", "value": 0.25 }] },
                { "index": 6, "scope": "mods\\role\\coat\\mod.ini", "section": "keyheld", "type": "hold", "keys": ["x"],
                    "variables": [{ "index": 8, "name": "$\\mods\\role\\coat\\mod.ini\\hat", "value": 0.25 },
                        { "index": 9, "name": "$\\mods\\role\\coat\\mod.ini\\glow", "value": 0.5 }] },
                { "index": 7, "scope": "mods\\role\\coat\\mod.ini", "section": "keyglow", "type": "activate", "keys": ["y"],
                    "variables": [{ "index": 9, "name": "$\\mods\\role\\coat\\mod.ini\\glow", "value": 0.5 }] }] });
        let pipe = FakePipe::serve(move |request| match request.command.as_str() {
            "status" => Answer::Json(json!({ "ok": true, "ready": true, "generation": 2, "features": ["set", "animation"] })),
            "list" => Answer::Json(list.clone()),
            _ => Answer::Json(json!({ "ok": true })),
        });
        let control = pipe.control(&SPEC);
        let listed = control.list().unwrap();
        let groups = efmr_control_list::organize(&listed.list, ControlSource::Xxmi, false, |_| 2, |group| group.id.clone());
        assert_eq!((groups.len(), groups[0].title.as_str()), (1, "mods\\role\\coat"));
        let items = &groups[0].items;
        let shown: Vec<_> = items.iter().map(|item| (item.label.as_str(), item.section.len())).collect();
        // The silenced key works from here and the held one cannot. A variable is there once, unless a key steps it.
        assert_eq!(shown, [("Idle", 0), ("Pulse", 0), ("coat", 0), ("hat", 0), ("glow", 0), ("glow", 1)]);
        assert!(matches!(&items[2].kind, ControlKind::Key { chords, .. } if chords[..] == ["f8"]));
        let ends = |item: usize| matches!(items[item].kind, ControlKind::Animation { stops: true, .. });
        assert_eq!((ends(0), ends(1)), (false, true));
        pipe.requests();
        let sent = |item: usize, how| {
            control.use_control(&items[item].using(how)).unwrap();
            pipe.requests().remove(0)
        };
        assert_eq!(sent(0, UseKind::Pause), "pause 2 0");
        assert_eq!(sent(0, UseKind::Set(1.5)), "speed 2 0 1.5");
        assert_eq!(sent(1, UseKind::Play), "play 2 1");
        assert_eq!(sent(1, UseKind::Stop), "stop 2 1");
        assert_eq!(sent(2, UseKind::Back), "key 2 4 back");
        assert_eq!(sent(3, UseKind::Press), "key 2 5");
        assert_eq!(sent(5, UseKind::Set(-0.5)), "set 2 9=-0.5");
        assert!(control.use_control(&items[5].using(UseKind::Press)).is_err());
    }

    #[test]
    fn a_runtime_without_the_channel_asks_for_an_update() {
        let folder = tempfile::tempdir().unwrap();
        let answer = |bytes: &[u8]| {
            std::fs::write(folder.path().join("d3d11.dll"), bytes).unwrap();
            let overrides = Overrides {
                pipe_name: Some(format!(r"\\.\pipe\mira-none-{}", uuid::Uuid::new_v4())),
                process: Some(Some(std::process::id())),
                ..Default::default()
            };
            Control::with(&SPEC, folder.path(), overrides).status().unwrap_err().failure.code()
        };
        assert_eq!(answer(b"3DMigoto"), "tooOld");
        let named: Vec<u8> = r"\\.\pipe\XXMI.Control.".encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(answer(&named), "unavailable");
    }
}
