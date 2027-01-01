//! SPF, which Aurora takes along into Silver Palace. The first part stands on the page of the loader; the others are
//! pages of their own that set what SPF itself can do. All of it is saved with and without the game.

mod component;
mod diagnostics;
mod inspect;
mod keys;
mod motion;
mod panel;
mod skins;
mod squad;
mod stage;
mod state;
mod view;
mod world;

use qaqr_ui::prelude::*;

pub use self::component::SpfSettings;
use self::state::Spf;
use crate::{camera::CameraPage, registry::PageDef};

pub fn pages() -> Vec<PageDef> {
    vec![
        PageDef::game("spf-view", |_, window, cx| cx.new(|cx| view::ViewPage::new(window, cx)).into()).finds(
            "",
            &[
                "desktop.spf.picture.hide_key",
                "desktop.spf.picture.hide_uid",
                "desktop.spf.picture.hide_name",
                "desktop.spf.picture.hide_damage",
                "desktop.spf.picture.disable_camera_fade",
                "desktop.spf.picture.near_clip",
                "desktop.spf.picture.lod0",
                "desktop.spf.picture.motion_blur",
                "desktop.spf.picture.chromatic_aberration",
                "desktop.spf.picture.vignette",
                "desktop.spf.picture.film_grain",
                "desktop.spf.picture.bloom",
                "desktop.spf.picture.sharpen",
                "desktop.spf.picture.view_distance",
                "desktop.spf.picture.fps_limit",
                "desktop.spf.picture.auto_hdr",
            ],
        ),
        PageDef::game("spf-camera", |_, window, cx| cx.new(|cx| CameraPage::<Spf>::new(window, cx)).into()).finds(
            "",
            &[
                "settings.efmr.camera.enabled",
                "settings.efmr.camera.follow",
                "settings.efmr.camera.move_speed",
                "settings.efmr.camera.mouse_turn",
                "settings.efmr.camera.fov",
                "settings.efmr.camera.dof",
                "settings.efmr.camera.path",
                "desktop.spf.camera.freeze",
            ],
        ),
        PageDef::game("spf-motion", |_, window, cx| cx.new(|cx| motion::MotionPage::new(window, cx)).into()).finds(
            "",
            &[
                "desktop.spf.motion.works",
                "desktop.spf.motion.folder",
                "desktop.spf.motion.music",
                "desktop.spf.motion.volume",
                "desktop.spf.motion.camera",
                "desktop.spf.motion.loop",
                "desktop.spf.motion.dancers",
                "desktop.spf.motion.cast",
                "desktop.spf.motion.offset_ms",
            ],
        ),
        PageDef::game("spf-world", |_, window, cx| cx.new(|cx| world::WorldPage::new(window, cx)).into()).finds(
            "",
            &[
                "desktop.spf.world.world",
                "desktop.spf.world.time",
                "desktop.spf.world.weather",
                "desktop.spf.voice.voice",
            ],
        ),
        PageDef::game("spf-squad", |_, window, cx| cx.new(|cx| squad::SquadPage::new(window, cx)).into()).finds(
            "",
            &[
                "desktop.spf.squad.squad",
                "desktop.spf.squad.outline",
                "desktop.spf.squad.light",
                "desktop.spf.squad.wet",
                "desktop.spf.squad.effects",
                "desktop.spf.squad.radial_blur",
            ],
        ),
        PageDef::game("spf-skins", |_, window, cx| cx.new(|cx| skins::SkinsPage::new(window, cx)).into())
            .finds("", &["desktop.spf.skins.skins"]),
        PageDef::game("spf-stage", |_, window, cx| cx.new(|cx| stage::StagePage::new(window, cx)).into()).finds(
            "",
            &["desktop.spf.stage.stage", "desktop.spf.stage.most", "desktop.spf.stage.follow_photo", "desktop.spf.stage.dance"],
        ),
        PageDef::game("spf-hotkeys", |_, window, cx| cx.new(|cx| keys::KeysPage::new(window, cx)).into())
            .wide()
            .finds(
                "framework",
                &[
                    "desktop.spf.keys.actions.toggle_panel",
                    "desktop.spf.keys.actions.reload_controls",
                    "desktop.spf.keys.actions.toggle_global_pause",
                ],
            )
            .finds("camera", &["desktop.spf.keys.camera"])
            .finds(
                "looks",
                &[
                    "desktop.spf.keys.actions.next_time",
                    "desktop.spf.keys.actions.next_weather",
                    "desktop.spf.keys.actions.world_toggle",
                    "desktop.spf.keys.actions.next_language",
                    "desktop.spf.keys.actions.voice_toggle",
                    "desktop.spf.keys.actions.squad_toggle",
                ],
            )
            .finds("mod", &["desktop.spf.keys.mod", "desktop.spf.keys.menu_only"]),
        PageDef::game("spf-panel", |_, window, cx| cx.new(|cx| panel::PanelPage::new(window, cx)).into()).finds(
            "",
            &[
                "desktop.spf.panel.look",
                "desktop.spf.panel.language",
                "desktop.spf.panel.theme",
                "desktop.spf.panel.sync_ui_preview_with_world",
                "desktop.spf.panel.hotkey_conflict_policy",
                "desktop.spf.panel.material_mods_only",
                "desktop.spf.panel.auto_hot_reload",
                "desktop.spf.panel.media",
                "desktop.spf.panel.saved",
            ],
        ),
        PageDef::game("spf-diagnostics", |_, window, cx| {
            cx.new(|cx| diagnostics::DiagnosticsPage::new(window, cx)).into()
        })
        .finds(
            "",
            &[
                "desktop.spf.diagnostics.perf",
                "desktop.spf.diagnostics.errors",
                "desktop.spf.diagnostics.log_level",
                "desktop.spf.diagnostics.overlay",
                "desktop.spf.diagnostics.export",
                "desktop.spf.diagnostics.logs",
            ],
        ),
        PageDef::game("spf-inspect", |_, window, cx| cx.new(|cx| inspect::InspectPage::new(window, cx)).into()).wide(),
    ]
}
