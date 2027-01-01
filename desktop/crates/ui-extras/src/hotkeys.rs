//! The global keys of the current game: one list for the settings and for the menus that set one.

use std::rc::Rc;

use qaqr_core::{
    api::{
        arknights_sets::{self as api, HOTKEYS_CHANGED, HotkeyAction, HotkeyRow, HotkeyRows},
        presets::PRESETS_CHANGED,
    },
    task,
};
use qaqr_ui::prelude::*;

/// What can have a key, and the one it has.
#[derive(Default)]
pub struct Hotkeys {
    rows: Option<Rc<HotkeyRows>>,
    saving: bool,
    /// Why the last key was refused.
    refused: Option<(HotkeyAction, SharedString)>,
    reading: Option<Task<()>>,
}

struct Shared(Entity<Hotkeys>);

impl Global for Shared {}

/// The keys of the current game. They are read at the first call and follow every change.
pub fn shared(cx: &mut App) -> Entity<Hotkeys> {
    if let Some(shared) = cx.try_global::<Shared>() {
        return shared.0.clone();
    }
    let hotkeys = cx.new(Hotkeys::new);
    cx.set_global(Shared(hotkeys.clone()));
    hotkeys
}

impl Hotkeys {
    fn new(cx: &mut Context<Self>) -> Self {
        cx.subscribe(&cx.session(), |this, _, event, cx| {
            if *event == SessionEvent::GameSwitched {
                (this.rows, this.refused) = (None, None);
                this.read(cx);
            }
        })
        .detach();
        for topic in [&HOTKEYS_CHANGED, &PRESETS_CHANGED] {
            cx.spawn(async move |this, cx| {
                let mut changes = topic.stream();
                while changes.latest().await.is_some() {
                    if this.update(cx, |this, cx| this.read(cx)).is_err() {
                        break;
                    }
                }
            })
            .detach();
        }
        let mut this = Self::default();
        this.read(cx);
        this
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        self.reading = Some(cx.spawn(async |this, cx| {
            let rows = task::attempt(|| Ok(api::hotkey_rows())).await;
            let _ = this.update(cx, |this, cx| {
                if let Ok(rows) = rows {
                    this.rows = Some(Rc::new(rows));
                }
                cx.notify();
            });
        }));
    }

    /// Nothing until they were read.
    pub fn rows(&self) -> Option<&Rc<HotkeyRows>> {
        self.rows.as_ref()
    }

    fn find(&self, action: &HotkeyAction) -> Option<&HotkeyRow> {
        let rows = self.rows.as_ref()?;
        rows.general.iter().chain(&rows.presets).chain(&rows.sets).find(|row| row.action == *action)
    }

    /// Why a key was not taken, or does nothing.
    fn problem(&self, row: &HotkeyRow) -> Option<SharedString> {
        let refused = self.refused.as_ref().filter(|(action, _)| *action == row.action).map(|(_, text)| text.clone());
        refused.or_else(|| row.problem.clone().map(Into::into))
    }

    fn set(&mut self, action: HotkeyAction, keys: Option<String>, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        (self.saving, self.refused) = (true, None);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let wanted = action.clone();
            let result = task::attempt(move || api::set_hotkey(&wanted, keys.as_deref())).await;
            let _ = this.update(cx, |this, cx| {
                this.saving = false;
                this.refused = result.err().map(|error| (action, error.to_string().into()));
                cx.notify();
            });
        })
        .detach();
    }
}

/// Shows the key of something and records another one.
fn capture(row: &HotkeyRow, cx: &mut App) -> KeyCapture {
    let hotkeys = shared(cx);
    let (record, clear) = (hotkeys.clone(), hotkeys.clone());
    let (recorded, cleared) = (row.action.clone(), row.action.clone());
    let capture = KeyCapture::new(SharedString::from(format!("key-{}", row.action.id())), &row.keys)
        .busy(hotkeys.read(cx).saving)
        .on_change(move |chord: &Chord, _, cx| {
            let keys = Some(chord.accelerator().to_string());
            record.update(cx, |hotkeys, cx| hotkeys.set(recorded.clone(), keys, cx));
        });
    if row.keys.is_empty() {
        return capture;
    }
    capture.on_clear(move |_, cx| clear.update(cx, |hotkeys, cx| hotkeys.set(cleared.clone(), None, cx)))
}

/// A row of settings for something that can have a key.
pub fn setting(row: &HotkeyRow, cx: &mut App) -> SettingRow {
    let hint = match &row.action {
        HotkeyAction::NextVersion => Some(t!("desktop.ark.hotkeys.nextVersionHint")),
        HotkeyAction::NextTurn => Some(t!("desktop.ark.hotkeys.nextTurnHint")),
        _ => row.operator.clone(),
    };
    let problem = shared(cx).read(cx).problem(row);
    let mut setting = SettingRow::new(SharedString::from(row.action.id()), row.title.clone()).control(capture(row, cx));
    if let Some(hint) = hint {
        setting = setting.description(hint);
    }
    if let Some(problem) = problem {
        setting = setting.note(Tone::Warning, problem);
    }
    setting
}

/// The groups of a page about keys: what works in every game with the presets, and the sets of
/// Arknights. Empty while they are read.
pub fn groups(cx: &mut App) -> Vec<SettingGroup> {
    let Some(rows) = shared(cx).read(cx).rows().cloned() else { return Vec::new() };
    let mut groups = vec![
        SettingGroup::new(t!("desktop.ark.hotkeys.global"))
            .description(t!("desktop.ark.hotkeys.globalHint"))
            .children(rows.general.iter().map(|row| setting(row, cx)).collect::<Vec<_>>()),
    ];
    for (title, rows) in [("desktop.rail.presets", &rows.presets), ("desktop.ark.sets.title", &rows.sets)] {
        if !rows.is_empty() {
            let rows: Vec<_> = rows.iter().map(|row| setting(row, cx)).collect();
            groups.push(SettingGroup::new(t!(title)).children(rows));
        }
    }
    groups
}

/// The key of one thing, in a small dialog.
struct Ask(HotkeyAction);

impl Render for Ask {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let row = shared(cx).read(cx).find(&self.0).cloned();
        let tokens = cx.tokens().clone();
        let place = div().flex().flex_col().gap(px(10.));
        match row {
            Some(row) => {
                let problem = shared(cx).read(cx).problem(&row);
                place.child(div().flex().child(capture(&row, cx))).children(
                    problem.map(|text| div().text_size(text::SMALL).text_color(tokens.warning).child(text)),
                )
            }
            None => place.child(Skeleton::new().width(px(150.)).height(height::CONTROL)),
        }
    }
}

/// Asks for the key of a preset, which is also set on the page of keys.
pub fn ask(action: HotkeyAction, name: &str, window: &mut Window, cx: &mut App) {
    let hotkeys = shared(cx);
    hotkeys.update(cx, |hotkeys, _| hotkeys.refused = None);
    let view = cx.new(|cx| {
        cx.observe(&hotkeys, |_, _, cx| cx.notify()).detach();
        Ask(action)
    });
    Dialog::new(t!("desktop.ark.hotkeys.ask", name = name))
        .subtitle(t!("desktop.ark.hotkeys.globalHint"))
        .small()
        .body(view)
        .buttons(|_, _| vec![DialogButton::close()])
        .open(window, cx);
}
