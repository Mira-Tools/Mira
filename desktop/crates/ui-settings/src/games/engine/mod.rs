//! What the engine of the importers adds to a game: the picture, how the game itself looks, a free camera, movements, the
//! memory and media of Mods and what they cost, whether they still fit, and keys of the player's own. All of it is saved
//! with and without the game. Only Wuthering Waves has the first four.

pub mod binds;
mod faces;
mod game;
mod guests;
mod hdr;
mod matches;
mod motion;
mod performance;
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
        PageDef::game("engine-game", |_, window, cx| cx.new(|cx| game::GamePage::new(window, cx)).into()).finds(
            "",
            &[
                "desktop.engine.game.objects",
                "desktop.engine.game.picture.title",
                "desktop.engine.game.picture.motion_blur",
                "desktop.engine.game.picture.radial_blur",
                "desktop.engine.game.picture.bloom",
                "desktop.engine.game.picture.lens_flare",
                "desktop.engine.game.picture.vignette",
                "desktop.engine.game.picture.chromatic_aberration",
                "desktop.engine.game.picture.film_grain",
                "desktop.engine.game.picture.depth_of_field",
                "desktop.engine.game.picture.fog",
                "desktop.engine.game.picture.by",
                "desktop.engine.game.weather.look",
                "desktop.engine.game.weather.blend",
                "desktop.engine.game.weather.air",
                "desktop.engine.game.weather.light",
                "desktop.engine.game.effects.own",
                "desktop.engine.game.effects.scenery",
                "desktop.engine.game.hud.all",
                "desktop.engine.game.hud.minimap",
                "desktop.engine.game.hud.quests",
                "desktop.engine.game.hud.chat",
                "desktop.engine.game.hud.team",
                "desktop.engine.game.hud.hints",
                "desktop.engine.game.hud.damage",
                "desktop.engine.game.widgets.title",
                "desktop.engine.game.voice.title",
                "desktop.engine.game.voice.confirm",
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
                "desktop.engine.motion.guests.title",
                "desktop.engine.motion.guests.count",
                "desktop.engine.motion.guests.others",
                "desktop.engine.motion.guests.formation",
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
                "desktop.engine.resources.tex_share",
                "desktop.engine.performance.title",
                "desktop.efmr.perf.costs",
                "desktop.efmr.perf.compareTitle",
            ],
        ),
        PageDef::game("engine-matches", |_, window, cx| cx.new(|cx| matches::MatchesPage::new(window, cx)).into())
            .finds("", &["desktop.engine.matches.remap", "desktop.engine.matches.forget", "desktop.engine.matches.bones"]),
    ]
}
