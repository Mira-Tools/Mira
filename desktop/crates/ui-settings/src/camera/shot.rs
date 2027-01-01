//! A move of the camera by itself: around a subject, up, or along.

use qaqr_core::api::endfield::{CameraFeature, CameraField, CameraSettings};
use qaqr_ui::prelude::*;

use super::{CameraHost, CameraPage, keys_button, text};

const SHOTS: [(&str, &str); 4] = [("off", "shotOff"), ("orbit", "orbit"), ("crane", "crane"), ("truck", "truck")];

impl<H: CameraHost> CameraPage<H> {
    pub(super) fn shot(&self, camera: &CameraSettings, cx: &mut Context<Self>) -> SettingGroup {
        let chosen = camera.word(CameraField::Shot).unwrap_or("off").to_owned();
        let blocked = camera.blocked(CameraFeature::Shot).filter(|_| chosen == "off").map(str::to_owned);
        let locked = !camera.exists || blocked.is_some();
        let choices = SHOTS.into_iter().fold(Segmented::new("shot", chosen.clone()), |choices, (word, name)| {
            choices.option(word.to_owned(), text::<H>(name)).disabled(locked)
        });
        let choices = choices.on_change(cx.listener(|page, word: &String, _, cx| {
            // One turns in degrees, the others go in metres.
            let speed = match word.as_str() {
                "off" => None,
                "orbit" => Some(15.),
                _ => Some(0.5),
            };
            let speed = speed.map(|speed: f64| (CameraField::ShotSpeed, speed.into()));
            let changes = [(CameraField::Shot, word.as_str().into())].into_iter().chain(speed).collect();
            page.host.update(cx, |host, cx| host.set_camera(changes, cx));
        }));
        let row = Self::row(CameraField::Shot).disabled(locked).control(choices);
        let row = match blocked {
            Some(reason) => row.note(Tone::Warning, reason),
            None => row,
        };
        let group = SettingGroup::new(text::<H>("groups.shot")).action(keys_button::<H>()).child(row);
        if chosen == "off" {
            return group;
        }
        let orbits = chosen == "orbit";
        let speed = if orbits { ([-90., 90., 1.], "°/s".to_owned()) } else { ([-3., 3., 0.1], text::<H>("metresPerSecond")) };
        group
            .children(self.number_row(CameraField::ShotSpeed, camera, speed.0, speed.1, cx))
            .children(self.number_row(CameraField::ShotSeconds, camera, [0., 60., 1.], text::<H>("seconds"), cx))
            .children(self.number_row(CameraField::ShotHeight, camera, [0., 3., 0.1], text::<H>("metres"), cx))
            .children(self.number_row(CameraField::SubjectDistance, camera, [0.5, 20., 0.5], text::<H>("metres"), cx))
    }
}
