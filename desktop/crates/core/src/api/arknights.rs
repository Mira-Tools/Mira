//! The Arknights library: versions, parts, the loader and its settings.

use std::path::Path;

pub use crate::games::arknights::{
    component::ComponentState,
    enhance::{ENHANCE_CHANGED, ENHANCED, EnhancePage, EnhanceStatus, EnhancedPage, Waiting as EnhanceWaiting},
    files::Collision,
    launch_option::{LaunchOption, LaunchOptionStatus},
    layout::ModName,
    library::{Category, SEPARATOR, is_category_folder, targets_overlap},
    problems::{PROBLEMS_CHANGED, Problem, ProblemAction, ProblemKind, needing_attention},
    quality::{HdMode, QUALITY_CHANGED, Quality, QualityChange, QualityRequest, QualityState},
    runtime::LoadedBundle,
    service::{
        Analysis, ArchiveInfo, BackupAction, BindingCheck, Crash, CreatedCopy, GAME_CRASHED, GAME_MISSING, LAUNCHED, Launched, PATCH_SHOWN,
        LayoutBackup, LayoutRestored, LayoutStatus, LeftOut, NextOutcome, NextVersion, PreparedLoader, RUNTIME_TROUBLE, ReloadResult,
        ResourcePlan, SectionName, SkippedMod, Status, SwitchSet, SwitchedSet, SwitchedVersion, UseOutcome, UsePart,
        UseVersions, VersionInfo,
    },
};
use crate::{
    error::Result,
    games::arknights::{enhance, launch_option, problems, quality, runtime, service},
    support::operation_log,
};
use serde_json::json;

pub fn arknights_status() -> Status {
    service::status()
}

/// Gives the running game everything that is different in the library, also what was edited or
/// moved in Explorer.
pub fn arknights_reload() -> Result<ReloadResult> {
    operation_log::run("arknights:reload", (), service::reload_changed)
}

pub fn arknights_prepare_loader() -> Result<PreparedLoader> {
    operation_log::run("arknights:prepare-loader", (), service::prepare_loader)
}

pub fn arknights_check_bindings() -> BindingCheck {
    service::check_bindings()
}

pub fn arknights_reload_mod(version: &ModName) -> Result<ReloadResult> {
    operation_log::run("arknights:reload-mod", version, || service::reload_mod(version))
}

pub fn arknights_use_versions(request: UseVersions) -> Result<UseOutcome> {
    operation_log::run("arknights:use-versions", (), || service::use_versions(request))
}

pub fn arknights_use_part(request: UsePart) -> Result<UseOutcome> {
    operation_log::run("arknights:use-part", json!({ "choice": request.choice }), || service::use_part(request))
}

/// Makes the bundles of some parts again for the running game, after a choice of quality for them.
pub fn arknights_reload_bundles(bundles: Vec<String>) -> Result<ReloadResult> {
    operation_log::run("arknights:reload-bundles", &bundles, || service::reload_bundles(bundles.clone()))
}

pub fn arknights_is_running() -> bool {
    runtime::is_running()
}

/// Switches many versions at once. What cannot be used is listed in the answer.
pub fn arknights_switch_set(set: SwitchSet) -> Result<SwitchedSet> {
    let input = json!({ "use": set.r#use.len(), "release": set.release.len(), "only": set.only });
    operation_log::run("arknights:switch-set", input, || service::switch_set(set))
}

pub fn arknights_next_version(request: &NextVersion) -> Result<NextOutcome> {
    operation_log::run("arknights:next-version", request, || service::next_version(request))
}

/// Makes the patches for the other versions of a part ahead, while the game runs. Returns at once.
pub fn arknights_prepare_versions(part: &str) {
    service::prepare_versions(part);
}

/// Mods that are not used, or not whole, what needs attention first.
pub fn arknights_problems() -> Vec<Problem> {
    problems::list()
}

/// How many of them need attention.
pub fn arknights_problem_count() -> usize {
    needing_attention(&problems::list())
}

/// What the game loaded in this session, the latest first. Nothing without a game that can say.
pub fn arknights_loaded() -> Result<Vec<LoadedBundle>> {
    if !service::supports_capability("loaded-bundles-v1") {
        return Ok(Vec::new());
    }
    runtime::process()?.map_or_else(|| Ok(Vec::new()), runtime::loaded)
}

pub fn arknights_version(version: &ModName) -> Result<VersionInfo> {
    operation_log::run("arknights:version", version, || service::version(version, None))
}

/// Saves the notes of a version.
pub fn arknights_set_version_notes(version: &ModName, notes: &str) -> Result<VersionInfo> {
    operation_log::run("arknights:version", version, || service::version(version, Some(notes)))
}

pub fn arknights_layout_backup(action: BackupAction) -> Result<Option<LayoutRestored>> {
    operation_log::run("arknights:layout-backup", (), || service::change_layout_backup(action))
}

pub fn arknights_quality(request: &QualityRequest) -> Result<QualityState> {
    operation_log::run("arknights:quality", (), || quality::state(request))
}

/// How many bundles another mode makes again, and about how many minutes that takes.
pub fn arknights_rebuild_estimate(mode: HdMode) -> Option<(usize, u64)> {
    service::rebuild_estimate(mode)
}

/// How long the rest takes, in words.
pub fn enhance_time_left(status: &EnhanceStatus) -> Option<String> {
    enhance::time_left(status)
}

pub fn arknights_enhance_status() -> EnhanceStatus {
    enhance::status()
}

/// Puts pages in front of everything else, for what the user looks at. Returns at once.
pub fn arknights_enhance_first(pages: Vec<EnhancePage>, mode: HdMode) -> Result<()> {
    enhance::first(pages, mode)
}

/// Takes pages asked for with [`arknights_enhance_first`] back that did not begin.
pub fn arknights_enhance_forget(keys: &[String]) {
    enhance::forget(keys);
}

/// Stops enlarging pictures in the background, or goes on.
pub fn arknights_enhance_pause(paused: bool) -> Result<()> {
    operation_log::run("arknights:enhance-pause", json!({ "paused": paused }), || enhance::set_paused(paused))
}

/// Goes on although the game runs, until it is closed.
pub fn arknights_enhance_in_game() -> Result<()> {
    operation_log::run("arknights:enhance-in-game", (), enhance::continue_in_game)
}

/// Gives the running game the pictures that are finished.
pub fn arknights_enhance_apply() -> Result<ReloadResult> {
    operation_log::run("arknights:enhance-apply", (), enhance::apply_now)
}

/// How many GB enlarged pictures may take, and how many bytes they take.
pub fn arknights_enhance_cache() -> (u64, u64) {
    (enhance::cache_limit(), enhance::cache_bytes())
}

pub fn arknights_set_enhance_cache(gigabytes: u64) -> Result<()> {
    operation_log::run("arknights:enhance-cache", json!({ "gigabytes": gigabytes }), || enhance::set_cache_limit(gigabytes))
}

pub fn arknights_clear_enhance_cache() -> Result<()> {
    operation_log::run("arknights:enhance-clear", (), enhance::clear_cache)
}

/// Nothing for the game's own rate.
pub fn arknights_background_fps() -> Option<u32> {
    launch_option::background_fps()
}

pub fn arknights_set_background_fps(rate: Option<u32>) -> Result<()> {
    operation_log::run("arknights:background-fps", json!({ "rate": rate }), || launch_option::set_background_fps(rate))
}

/// Each option had channels of its own.
fn status_channel(option: LaunchOption) -> &'static str {
    match option {
        LaunchOption::OriginalHd => "arknights:hd-status",
        LaunchOption::Window => "arknights:window-status",
        LaunchOption::Mouse => "arknights:mouse-status",
        LaunchOption::Cursor => "arknights:cursor-status",
        LaunchOption::ScreenRefresh => "arknights:screen-refresh-status",
    }
}

fn change_channel(option: LaunchOption) -> &'static str {
    match option {
        LaunchOption::OriginalHd => "arknights:set-original-hd",
        LaunchOption::Window => "arknights:set-resizable-window",
        LaunchOption::Mouse => "arknights:set-mouse-coalescing",
        LaunchOption::Cursor => "arknights:set-system-cursor",
        LaunchOption::ScreenRefresh => "arknights:set-screen-refresh",
    }
}

/// `arknightsWindowStatus`, `arknightsMouseStatus` and `arknightsHDStatus`.
pub fn arknights_launch_option(option: LaunchOption) -> Result<LaunchOptionStatus> {
    operation_log::run(status_channel(option), (), || launch_option::status(option))
}

/// `arknightsSetResizableWindow`, `arknightsSetMouseCoalescing` and `arknightsSetOriginalHD`.
pub fn arknights_set_launch_option(option: LaunchOption, enabled: bool, game_path: &Path) -> Result<LaunchOptionStatus> {
    operation_log::run(change_channel(option), json!({ "enabled": enabled }), || {
        service::exclusive(|| launch_option::set_enabled(option, enabled, game_path))
    })
}

pub fn arknights_analyze(version: &ModName) -> Result<Analysis> {
    operation_log::run("arknights:analyze", version, || service::analyze(version))
}

pub fn arknights_create_copy(token: &str, selected: Option<&[String]>) -> Result<CreatedCopy> {
    operation_log::run("arknights:create-copy", (), || service::create_copy(token, selected))
}
