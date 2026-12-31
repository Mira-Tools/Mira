//! SPF's side of the control pipe, `native/spf/docs/control-pipe.md`, and its `list` reply as controls of the
//! in-game window.

use crate::{
    games::{
        definitions::SILVER_PALACE,
        endfield::{
            control_pipe::{Control, Listed, Spec},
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
}

/// An action, or an animation that plays or not.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Trigger {
    pub index: u32,
    pub label: String,
    pub key: String,
    pub playing: bool,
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
    pub groups: Vec<Group>,
    pub values: Vec<Setting>,
    pub actions: Vec<Trigger>,
    pub animations: Vec<Trigger>,
}

fn items(program: &ProgramControls, generation: Option<u32>, enabled: bool) -> Vec<ControlItem> {
    let item = |label: &str, kind, target, index| ControlItem {
        label: label.to_owned(),
        kind,
        enabled,
        menu: None,
        target: ControlTarget { source: ControlSource::Spf, generation, kind: target, indices: vec![program.index, index] },
    };
    let chords = |key: &str| if key.is_empty() { Vec::new() } else { vec![key.to_owned()] };
    let choice = |key: &str, options: Vec<String>, current: usize| ControlKind::Choice {
        chords: chords(key),
        current: current.min(options.len().saturating_sub(1)),
        options,
    };
    let groups = program.groups.iter().map(|group| {
        item(&group.label, choice(&group.key, group.states.clone(), group.state), TargetKind::Group, group.index)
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
        item(&value.label, kind, TargetKind::Value, value.index)
    });
    let actions = program.actions.iter().map(|action| {
        let kind = ControlKind::Button { detail: action.key.clone(), primary: true, secondary: false, selected: None };
        item(&action.label, kind, TargetKind::Action, action.index)
    });
    let animations = program.animations.iter().map(|animation| {
        let options = vec![t!("desktop.spf.controls.stopped"), t!("desktop.spf.controls.playing")];
        let kind = choice(&animation.key, options, usize::from(animation.playing));
        item(&animation.label, kind, TargetKind::Animation, animation.index)
    });
    groups.chain(values).chain(actions).chain(animations).collect()
}

/// `title` gives a Mod's name.
pub fn organize(listed: &Listed, title: impl Fn(&ProgramControls) -> String) -> Vec<ControlGroup> {
    let programs = listed.list.programs.iter().map(|program| ControlGroup {
        id: format!("spf:{}", program.index),
        title: title(program),
        items: items(program, listed.list.generation, !listed.status.paused),
    });
    programs.filter(|group| !group.items.is_empty()).collect()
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
    fn nothing_can_be_used_while_spf_is_paused() {
        let pipe = serve(true);
        let groups = organize(&pipe.control(&SPEC).list().unwrap(), |program| program.id.clone());
        assert!(groups[0].items.iter().all(|item| !item.enabled));
    }
}
