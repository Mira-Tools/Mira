//! How a work of movements is described: for how many it is, what comes with it and how long it is.

use crate::games::mmd::MotionSet;
pub use crate::games::mmd::{Placed, Spot};

/// `3:21`.
pub fn clock(seconds: f64) -> String {
    let seconds = seconds.max(0.) as u64;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// `texts` is the group of the loader that plays it, `desktop.spf.motion`.
pub fn facts(set: &MotionSet, texts: &str) -> String {
    let facts = [
        (set.actors > 0).then(|| t!(format!("{texts}.actors"), count = set.actors)),
        set.camera.then(|| t!(format!("{texts}.hasCamera"))),
        set.music.then(|| t!(format!("{texts}.hasMusic"))),
        (set.contacts > 0).then(|| t!("desktop.works.contacts", count = set.contacts)),
        set.seconds.map(clock),
    ];
    facts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_known_is_told() {
        let set = MotionSet { actors: 2, music: true, seconds: Some(201.4), ..Default::default() };
        assert_eq!(facts(&set, "desktop.spf.motion"), "2 人 · 音乐 · 3:21");
        assert_eq!(facts(&MotionSet::default(), "desktop.efmr.motion"), "");
    }
}
