//! What the running EFMR can do beside the controls of Mods: performances
//! (`native/efmr/docs/control.md`). An older one refuses a command it does not know, which [`is_missing`] tells.

use serde::de::{DeserializeOwned, IgnoredAny};

use super::{
    control_pipe::{Connection, Control, ControlError},
    efmr_said as said,
};
use crate::{games::mmd::MotionSet, prelude::*, support::js};

pub type Answer<T> = std::result::Result<T, ControlError>;

/// The running EFMR is from before the command.
pub fn is_missing(error: &ControlError) -> bool {
    error.remote() == Some("unknown_command")
}

fn ask<T: DeserializeOwned>(control: &Control, connection: &mut Connection, words: &[&str]) -> Answer<T> {
    connection.request(words[0], &words[1..])?.read(control.spec)
}

fn done(control: &Control, connection: &mut Connection, words: &[&str]) -> Answer<()> {
    ask::<IgnoredAny>(control, connection, words).map(drop)
}

// ---- Performances ----

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    #[default]
    Idle,
    /// The files are being read.
    Loading,
    Playing,
    Paused,
}

/// The works and what plays of them.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Motion {
    /// The number of this list, which a change of the folder raises.
    pub library: u32,
    pub phase: Phase,
    pub current: Option<u32>,
    pub time: f64,
    pub length: f64,
    #[serde(rename = "loop")]
    pub repeats: bool,
    /// Why the last work did not play.
    pub problem: Option<String>,
    pub sets: Vec<MotionSet>,
}

impl Motion {
    fn told(mut self) -> Self {
        self.problem = self.problem.take().filter(|problem| !problem.is_empty()).map(|problem| said::movement(&problem));
        self
    }

    /// The work before or after the current one, around the ends. The first or last one when nothing was played.
    pub fn neighbour(&self, step: i32) -> Option<u32> {
        let count = self.sets.len() as i32;
        let place = self.current.map_or(if step > 0 { -1 } else { 0 }, |current| current as i32);
        (count > 0).then(|| (place + step).rem_euclid(count) as u32)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MotionCommand {
    /// A work of the list with this number.
    Play { library: u32, set: u32 },
    Pause,
    Resume,
    Stop,
    /// Seconds from the start.
    Seek(f64),
    Repeat(bool),
}

pub fn motion(control: &Control) -> Answer<Motion> {
    control.call("motion", &[]).map(Motion::told)
}

/// Nothing while another request has the pipe.
pub fn motion_if_free(control: &Control) -> Answer<Option<Motion>> {
    Ok(control.call_if_free("motion", &[])?.map(Motion::told))
}

/// Answers with how it is after the command.
pub fn play(control: &Control, command: MotionCommand) -> Answer<Motion> {
    let words: Vec<String> = match command {
        MotionCommand::Play { library, set } => vec!["play".into(), library.to_string(), set.to_string()],
        MotionCommand::Pause => vec!["pause".into()],
        MotionCommand::Resume => vec!["resume".into()],
        MotionCommand::Stop => vec!["stop".into()],
        MotionCommand::Seek(seconds) => vec!["seek".into(), js::number((seconds.max(0.) * 100.).round() / 100.)],
        MotionCommand::Repeat(on) => vec!["loop".into(), if on { "on" } else { "off" }.into()],
    };
    let words: Vec<&str> = std::iter::once("motion").chain(words.iter().map(String::as_str)).collect();
    control
        .session(|connection| {
            done(control, connection, &words)?;
            ask(control, connection, &["motion"])
        })
        .map(Motion::told)
}

#[cfg(test)]
mod tests {
    use super::{super::efmr_control::SPEC, *};
    use crate::games::endfield::control_pipe::{Failure, tests::{Answer as Reply, FakePipe}};

    /// Answers each command with a reply, others as an older runtime does.
    fn serve(answers: &[(&str, Value)]) -> FakePipe {
        let answers: Vec<(String, Value)> = answers.iter().map(|(line, value)| ((*line).to_owned(), value.clone())).collect();
        FakePipe::serve(move |request| {
            let line = std::iter::once(&request.command).chain(&request.arguments).cloned().collect::<Vec<_>>().join(" ");
            let known = answers.iter().find(|(known, _)| *known == line);
            let mut answer = known.map_or_else(|| json!({ "ok": false, "error": "unknown_command" }), |known| known.1.clone());
            answer.as_object_mut().unwrap().entry("ok").or_insert(json!(true));
            Reply::Json(answer)
        })
    }

    #[test]
    fn an_older_runtime_is_told_apart_from_one_that_refuses() {
        let old = serve(&[]);
        let control = old.control(&SPEC);
        assert!(is_missing(&motion(&control).unwrap_err()));
        // The pipe takes a moment to be free again.
        let answer = std::iter::repeat_with(|| motion_if_free(&control)).find(|answer| !matches!(answer, Ok(None)));
        assert!(answer.unwrap().is_err_and(|error| is_missing(&error)));
        assert!(!is_missing(&SPEC.error(Failure::NotRunning)));
    }

    #[test]
    fn a_performance_is_played_from_its_list_and_answers_with_its_state() {
        let playing = json!({ "library": 2, "phase": "playing", "current": 0, "time": 12.4, "length": 184.33, "loop": false,
            "problem": null, "sets": [{ "index": 0, "id": "a", "name": "极乐净土", "dancers": 2, "camera": true, "music": true },
                { "index": 1, "id": "b", "name": "b", "dancers": 1, "camera": false, "music": false }] });
        let pipe = serve(&[
            ("motion", playing),
            ("motion play 2 0", json!({})),
            ("motion seek 12.35", json!({})),
            ("motion loop on", json!({})),
            ("motion stop", json!({})),
            ("motion play 1 0", json!({ "ok": false, "error": "stale" })),
        ]);
        let control = pipe.control(&SPEC);
        let state = play(&control, MotionCommand::Play { library: 2, set: 0 }).unwrap();
        assert_eq!((state.phase, state.current, state.sets[0].actors, state.sets[1].camera), (Phase::Playing, Some(0), 2, false));
        for command in [MotionCommand::Seek(12.3456), MotionCommand::Repeat(true), MotionCommand::Stop] {
            play(&control, command).unwrap();
        }
        let sent = "play 2 0, motion, seek 12.35, motion, loop on, motion, stop, motion";
        assert_eq!(pipe.requests().join(", ").replace("motion ", ""), sent);
        assert_eq!(play(&control, MotionCommand::Play { library: 1, set: 0 }).unwrap_err().remote(), Some("stale"));
        assert_eq!((state.neighbour(1), state.neighbour(-1)), (Some(1), Some(1)));
        let idle = Motion { current: None, ..state };
        assert_eq!((idle.neighbour(1), idle.neighbour(-1), Motion::default().neighbour(1)), (Some(0), Some(1), None));
        let failed = serve(&[("motion", json!({ "phase": "idle", "problem": "no character in the world" }))]);
        assert_eq!(motion(&failed.control(&SPEC)).unwrap().problem.as_deref(), Some("场景里没有可以跳的角色"));
    }
}
