//! What the engine of the importers adds to a game: the picture, a free camera, movements, the memory and media of Mods,
//! whether they still fit, and keys of the player's own. All of it is saved with and without the game. Only Wuthering
//! Waves has the first three.

pub mod binds;
mod faces;
mod hdr;
mod matches;
mod motion;
mod resources;
pub mod state;
mod view;

use qaqr_ui::prelude::*;

use self::state::Engine;
use crate::{camera::CameraPage, registry::PageDef};

pub fn pages() -> Vec<PageDef> {
    vec![
        PageDef::game("engine-view", |_, window, cx| cx.new(|cx| view::ViewPage::new(window, cx)).into()).finds(
            "",
            &[
                "desktop.engine.view.uid",
                "desktop.engine.view.hud_key",
                "desktop.engine.view.hud",
                "desktop.engine.view.outlines",
                "desktop.engine.view.copies",
                "desktop.engine.view.outline_width",
                "desktop.engine.view.characters",
                "desktop.engine.view.rt_textures",
                "desktop.engine.hdr.title",
                "desktop.engine.view.mips",
                "desktop.engine.view.look",
                "desktop.engine.view.all_mips",
            ],
        ),
        PageDef::game("engine-camera", |_, window, cx| cx.new(|cx| CameraPage::<Engine>::new(window, cx)).into()).finds(
            "",
            &[
                "desktop.engine.camera.enabled",
                "desktop.engine.camera.fov",
                "desktop.engine.camera.follow",
                "desktop.engine.camera.max_distance",
                "desktop.engine.camera.shot",
                "desktop.engine.camera.take_input",
                "desktop.engine.camera.shake",
                "desktop.engine.camera.no_fade",
                "desktop.engine.camera.keys.around",
                "desktop.engine.camera.keys.freeze_pose",
                "settings.efmr.camera.move_speed",
                "settings.efmr.camera.path",
            ],
        ),
        PageDef::game("engine-motion", |_, window, cx| cx.new(|cx| motion::MotionPage::new(window, cx)).into()).finds(
            "",
            &[
                "desktop.engine.motion.enabled",
                "desktop.engine.motion.works",
                "desktop.engine.motion.music",
                "desktop.engine.motion.volume",
                "desktop.engine.motion.camera",
                "desktop.engine.motion.squad",
                "desktop.engine.motion.cloth",
                "desktop.engine.motion.speed",
                "desktop.engine.motion.game_volume",
                "desktop.engine.motion.audio_offset",
                "desktop.engine.motion.stride",
                "desktop.engine.motion.spacing",
                "desktop.engine.motion.blend",
                "desktop.engine.faces.guess",
                "desktop.efmr.motion.place.title",
                "desktop.engine.faces.title",
            ],
        ),
        PageDef::game("engine-resources", |_, window, cx| cx.new(|cx| resources::ResourcesPage::new(window, cx)).into()).finds(
            "",
            &[
                "desktop.engine.resources.budget",
                "desktop.engine.resources.tex_budget",
                "desktop.engine.resources.texture_max_size",
                "desktop.engine.resources.background_load",
                "desktop.engine.resources.sounds",
                "desktop.engine.resources.volume",
                "desktop.engine.resources.videos",
            ],
        ),
        PageDef::game("engine-matches", |_, window, cx| cx.new(|cx| matches::MatchesPage::new(window, cx)).into())
            .finds("", &["desktop.engine.matches.remap", "desktop.engine.matches.forget", "desktop.engine.matches.bones"]),
    ]
}
