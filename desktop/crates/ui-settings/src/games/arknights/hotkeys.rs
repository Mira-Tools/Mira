//! Keys that work while the game is in front: for presets, the next version and the next turn.

use qaqr_ui::prelude::*;
use qaqr_ui_extras::hotkeys;

use crate::registry::{Head, SettingsPart, groups};

pub struct HotkeysPage;

impl HotkeysPage {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let keys = hotkeys::shared(cx);
        cx.observe(&keys, |_, _, cx| cx.notify()).detach();
        Self
    }
}

impl SettingsPart for HotkeysPage {
    fn head(&mut self, head: Head, _: &mut Window, _: &mut Context<Self>) -> Head {
        head.description(t!("desktop.ark.hotkeys.description"))
    }
}

impl Render for HotkeysPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let keys = hotkeys::groups(cx);
        groups().when(keys.is_empty(), |page| page.child(crate::games::placeholder_rows(3))).children(keys)
    }
}
