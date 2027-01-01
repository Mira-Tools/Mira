//! SPF's side of the control pipe, `native/spf/docs/control-pipe.md`, and its `list` reply as controls of the
//! in-game window.

use crate::{
    games::{
        definitions::SILVER_PALACE,
        endfield::{
            control_pipe::{Control, Controls, Listed, Spec},
            controls::{ControlGroup, ControlItem, ControlKind, ControlSource, ControlTarget, TargetKind},
        },
    },
    install::mi_forks::pe_version,
    prelude::*,
};

pub static SPEC: Spec = Spec {
    name: "SPF",
    prefix: "spf/1",
    pipe_name: r"\\.\pipe\SPF.Control.",
    status_file: super::STATUS_FILE,
    runtime_file: super::MODULE,
    read_version: pe_version,
    first_version: [1, 0, 6, 0],
    long: &["reload"],
    controls: Controls { scripts: false, stop: false, variables: false, switched_animations: true },
    texts: "desktop.spf.control",
};

/// The control of SPF in this game. It says itself when it is not there.
pub fn control_for(game_id: &str) -> Option<Control> {
    (game_id == SILVER_PALACE).then(|| Control::new(&SPEC, super::root()))
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Group {
    pub index: u32,
    pub label: String,
    pub key: String,
    pub state: usize,
    pub states: Vec<String>,
    /// The author's own state.
    pub default: Option<usize>,
    /// The titles of the part of the panel it is in, from the outside.
    pub section: Vec<String>,
    /// What it has in `state.ini`. Nothing from an earlier SPF.
    pub variable: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Setting {
    pub index: u32,
    pub label: String,
    /// `float`, `int` or `bool`.
    #[serde(rename = "type")]
    pub kind: String,
    pub value: f64,
    pub min: f64,
    pub max: f64,
    pub default: Option<f64>,
    pub section: Vec<String>,
    pub variable: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Trigger {
    pub index: u32,
    pub label: String,
    pub key: String,
    pub section: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Animation {
    pub index: u32,
    pub id: String,
    pub label: String,
    pub key: String,
    pub playing: bool,
    pub paused: bool,
    /// Nothing for an SPF that only starts and stops it.
    pub speed: Option<f64>,
    /// Seconds. An endless one has no length.
    pub length: Option<f64>,
    pub position: Option<f64>,
    pub looping: bool,
    pub section: Vec<String>,
}

/// One Mod as SPF lists it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ProgramControls {
    pub index: u32,
    pub id: String,
    pub name: String,
    /// The folder of its manifest.
    pub root: String,
    pub author: String,
    pub version: String,
    pub description: String,
    /// It is on a character in the scene. Nothing where SPF does not tell.
    pub present: Option<bool>,
    /// Its manifest does nothing in this run.
    pub paused: bool,
    /// Its keys answer.
    pub keys: Option<bool>,
    pub groups: Vec<Group>,
    pub values: Vec<Setting>,
    pub actions: Vec<Trigger>,
    pub animations: Vec<Animation>,
}

fn items(program: &ProgramControls, generation: Option<u32>, enabled: bool) -> Vec<ControlItem> {
    let item = |label: &str, section: &[String], kind, target, index| ControlItem {
        label: label.to_owned(),
        kind,
        enabled,
        menu: None,
        section: section.to_vec(),
        target: ControlTarget { source: ControlSource::Spf, generation, kind: target, indices: vec![program.index, index] },
    };
    let chords = |key: &str| if key.is_empty() { Vec::new() } else { vec![key.to_owned()] };
    let choice = |key: &str, options: Vec<String>, current: usize| ControlKind::Choice {
        chords: chords(key),
        current: current.min(options.len().saturating_sub(1)),
        options,
    };
    let groups = program.groups.iter().map(|group| {
        let states = choice(&group.key, group.states.clone(), group.state);
        item(&group.label, &group.section, states, TargetKind::Group, group.index)
    });
    let values = program.values.iter().map(|value| {
        let kind = match value.kind.as_str() {
            "bool" => choice("", vec![t!("overlay.controls.off"), t!("overlay.controls.on")], usize::from(value.value != 0.)),
            kind => ControlKind::Slider {
                value: value.value,
                min: value.min.min(value.max),
                max: value.max.max(value.min),
                step: (kind == "int").then_some(1.),
            },
        };
        item(&value.label, &value.section, kind, TargetKind::Value, value.index)
    });
    let actions = program.actions.iter().map(|action| {
        let kind = ControlKind::Button { detail: action.key.clone(), primary: true, secondary: false, selected: None };
        item(&action.label, &action.section, kind, TargetKind::Action, action.index)
    });
    let animations = program.animations.iter().map(|animation| {
        if let Some(speed) = animation.speed {
            let length = animation.length.filter(|length| *length > 0.);
            let kind = ControlKind::Animation {
                active: animation.playing,
                paused: animation.paused,
                speed,
                group: String::new(),
                place: length.map(|length| (animation.position.unwrap_or_default().clamp(0., length), length)),
                stops: true,
            };
            return item(&animation.label, &animation.section, kind, TargetKind::Track, animation.index);
        }
        let options = vec![t!("desktop.spf.controls.stopped"), t!("desktop.spf.controls.playing")];
        let kind = choice(&animation.key, options, usize::from(animation.playing));
        item(&animation.label, &animation.section, kind, TargetKind::Animation, animation.index)
    });
    let mut items: Vec<ControlItem> = groups.chain(values).chain(actions).chain(animations).collect();
    // What the author put together stays together, in the order the parts come up. The rest goes first.
    let mut parts: Vec<Vec<String>> = vec![Vec::new()];
    for item in &items {
        if !parts.contains(&item.section) {
            parts.push(item.section.clone());
        }
    }
    items.sort_by_key(|item| parts.iter().position(|part| *part == item.section));
    items
}

/// Something in it is not the author's own. Nothing for an SPF that does not tell what that is.
fn is_changed(program: &ProgramControls) -> Option<bool> {
    let groups = program.groups.iter().map(|group| Some(group.state != group.default?));
    let values = program.values.iter().map(|value| Some((value.value - value.default?).abs() > 1e-6));
    let speeds = program.animations.iter().map(|animation| Some((animation.speed? - 1.).abs() > 1e-6));
    let known: Option<Vec<bool>> = groups.chain(values).chain(speeds).collect();
    Some(known?.contains(&true))
}

/// `title` gives a Mod's name.
pub fn organize(listed: &Listed, title: impl Fn(&ProgramControls) -> String) -> Vec<ControlGroup> {
    let generation = listed.list.generation;
    let can = |word: &str| listed.status.features.as_ref().is_some_and(|words| words.iter().any(|known| known == word));
    let whole = |program: &ProgramControls| ControlTarget {
        source: ControlSource::Spf,
        generation,
        kind: TargetKind::Program,
        indices: vec![program.index],
    };
    let programs = listed.list.programs.iter().map(|program| ControlGroup {
        id: format!("spf:{}", program.index),
        title: title(program),
        items: items(program, generation, !listed.status.paused && !program.paused),
        whole: (can("pause") && can("reset")).then(|| whole(program)),
        folder: Some(program.root.as_str().into()).filter(|root: &PathBuf| !root.as_os_str().is_empty()),
        paused: program.paused,
        changed: is_changed(program),
        present: program.present,
    });
    let mut groups: Vec<ControlGroup> = programs.filter(|group| !group.items.is_empty()).collect();
    groups.sort_by_key(|group| group.present == Some(false));
    groups
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::games::endfield::{
        control_pipe::tests::{Answer, FakePipe},
        controls::{ControlUse, UseKind},
    };

    fn serve(paused: bool) -> FakePipe {
        FakePipe::serve(move |request| match request.command.as_str() {
            "status" => Answer::Json(json!({ "ok": true, "version": "1.0.6.2", "ready": true, "paused": paused, "generation": 4 })),
            "list" => Answer::Json(json!({ "ok": true, "generation": 4, "programs": [{
                "index": 2, "id": "Coat", "name": "外套", "root": "D:\\Mods\\Coat",
                "groups": [{ "index": 1, "label": "袖子", "key": "Num 1", "state": 1, "states": ["显示", "隐藏"] }],
                "values": [{ "index": 5, "label": "发光", "type": "float", "value": 0.5, "min": 0, "max": 2 },
                    { "index": 6, "label": "湿身", "type": "bool", "value": 1, "min": 0, "max": 1 }],
                "actions": [{ "index": 0, "label": "复位", "key": "" }],
                "animations": [{ "index": 3, "label": "摇摆", "key": "", "playing": false }]
            }, { "index": 3, "id": "Empty" }] })),
            _ if request.arguments.last().is_some_and(|last| last == "9") => Answer::Json(json!({ "ok": false, "error": "range" })),
            _ => Answer::Json(json!({ "ok": true })),
        })
    }

    #[test]
    fn everything_the_panel_offers_can_be_used_from_the_overlay() {
        let pipe = serve(false);
        let control = pipe.control(&SPEC);
        let groups = organize(&control.list().unwrap(), |program| program.name.clone());
        assert_eq!((groups.len(), groups[0].title.as_str()), (1, "外套"));
        let items = &groups[0].items;
        let choice = ControlKind::Choice { chords: vec!["Num 1".into()], options: vec!["显示".into(), "隐藏".into()], current: 1 };
        assert_eq!((items[0].kind.clone(), items[0].enabled), (choice, true));
        pipe.requests();
        let sent = |item: usize, how| {
            let used = control.use_control(&items[item].using(how)).unwrap();
            assert!(used.outcome.is_ok());
            pipe.requests().remove(0)
        };
        assert_eq!(sent(0, UseKind::Set(0.)), "group 4 2 1 0");
        assert_eq!(sent(1, UseKind::Set(1.25)), "value 4 2 5 1.25");
        assert_eq!(sent(2, UseKind::Set(0.)), "value 4 2 6 0");
        assert_eq!(sent(3, UseKind::Press), "action 4 2 0");
        assert_eq!(sent(4, UseKind::Set(1.)), "animation 4 2 3 1");
        let refused = control.use_control(&items[0].using(UseKind::Set(9.))).unwrap().outcome.unwrap_err();
        assert_eq!((refused.remote(), refused.to_string()), (Some("range"), t!("desktop.spf.control.remote.range")));
        let pressed = ControlUse { how: UseKind::Press, ..items[0].using(UseKind::Press) };
        assert!(control.use_control(&pressed).is_err(), "a group needs its state");
    }

    #[test]
    fn a_newer_spf_has_its_animations_held_sped_up_and_wound() {
        let pipe = FakePipe::serve(|request| match request.command.as_str() {
            "status" => Answer::Json(json!({ "ok": true, "ready": true, "generation": 4, "features": ["animate"] })),
            "list" => Answer::Json(json!({ "ok": true, "generation": 4, "programs": [{ "index": 2, "id": "Coat", "present": true,
                "animations": [{ "index": 3, "label": "摇摆", "playing": true, "paused": true, "speed": 1.5, "length": 4, "position": 9 }] },
                { "index": 3, "id": "Hat", "paused": true, "actions": [{ "index": 0, "label": "复位" }] }] })),
            _ => Answer::Json(json!({ "ok": true })),
        });
        let control = pipe.control(&SPEC);
        let groups = organize(&control.list().unwrap(), |program| program.id.clone());
        let sway = &groups[0].items[0];
        let ControlKind::Animation { place, stops, speed, .. } = &sway.kind else { panic!("{:?}", sway.kind) };
        assert_eq!((*place, *stops, *speed), (Some((4., 4.)), true, 1.5));
        assert!(sway.enabled && !groups[1].items[0].enabled);
        pipe.requests();
        let sent = |how| {
            control.use_control(&sway.using(how)).unwrap();
            pipe.requests().remove(0)
        };
        assert_eq!(sent(UseKind::Play), "animate 4 2 3 resume");
        assert_eq!(sent(UseKind::Pause), "animate 4 2 3 pause");
        assert_eq!(sent(UseKind::Set(0.5)), "animate 4 2 3 speed 0.5");
        assert_eq!(sent(UseKind::Seek(1.25)), "animate 4 2 3 seek 1.25");
        assert_eq!(sent(UseKind::Stop), "animation 4 2 3 0");
        assert!(control.use_control(&sway.using(UseKind::Set(9.))).is_err());
    }

    #[test]
    fn controls_stand_in_the_parts_of_their_page_and_a_mod_can_be_put_back() {
        let pipe = FakePipe::serve(|request| match request.command.as_str() {
            "status" => Answer::Json(json!({ "ok": true, "ready": true, "generation": 4, "features": ["pause", "reset"] })),
            "list" => Answer::Json(json!({ "ok": true, "generation": 4, "programs": [
                { "index": 1, "id": "Hat", "present": false, "actions": [{ "index": 0, "label": "x" }] },
                { "index": 2, "id": "Coat", "present": true,
                    "groups": [{ "index": 0, "label": "a", "states": ["x", "y"], "state": 1, "default": 0, "section": ["Coat", "Top"] },
                        { "index": 1, "label": "b", "states": ["x", "y"], "default": 0 }],
                    "values": [{ "index": 0, "label": "c", "type": "float", "value": 1, "default": 1, "section": ["Coat", "Top"] },
                        { "index": 1, "label": "d", "type": "float", "default": 0, "section": ["Light"] }] }] })),
            _ => Answer::Json(json!({ "ok": true })),
        });
        let control = pipe.control(&SPEC);
        let groups = organize(&control.list().unwrap(), |program| program.id.clone());
        assert_eq!(groups.iter().map(|group| (group.title.as_str(), group.changed)).collect::<Vec<_>>(), [
            ("Coat", Some(true)),
            ("Hat", Some(false)),
        ]);
        let order: Vec<_> = groups[0].items.iter().map(|item| (item.label.as_str(), item.section.join("/"))).collect();
        assert_eq!(order, [("b", "".into()), ("a", "Coat/Top".into()), ("c", "Coat/Top".into()), ("d", "Light".into())]);
        pipe.requests();
        let sent = |how| {
            control.use_control(&ControlUse { target: groups[0].whole.clone().unwrap(), how }).unwrap();
            pipe.requests().remove(0)
        };
        assert_eq!([UseKind::Reset, UseKind::Pause, UseKind::Resume].map(sent), ["reset 4 2", "pause 4 2 1", "pause 4 2 0"]);
    }

    #[test]
    fn nothing_can_be_used_while_spf_is_paused() {
        let pipe = serve(true);
        let groups = organize(&pipe.control(&SPEC).list().unwrap(), |program| program.id.clone());
        assert!(groups[0].items.iter().all(|item| !item.enabled));
    }
}
