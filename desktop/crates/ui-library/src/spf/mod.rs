//! What SPF says about the Mods of Silver Palace, and the manifests it reads, in every window the same.

mod manifest;
mod reports;

use qaqr_core::api::spf_mods::SPF_FAILURES;
use qaqr_ui::prelude::*;

pub use manifest::{check, draft};
pub use reports::{Finding, rows as findings, show_errors};

/// Says it when Mods could not be loaded after the library changed. Called once, by the program.
pub fn watch(cx: &mut App) {
    let mut failures = SPF_FAILURES.stream();
    cx.spawn(async move |cx| {
        while let Some(count) = failures.latest().await {
            cx.update(|cx| {
                Toast::new(t!("desktop.spf.errors.found", count = count))
                    .warning()
                    .key("spf-failures")
                    .sticky()
                    .action(t!("desktop.spf.errors.show"), show_errors)
                    .show(cx);
            });
        }
    })
    .detach();
}
