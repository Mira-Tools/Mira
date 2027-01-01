//! Keys of the player's own for the animation and functions of Mods. What can be given a key comes from the running
//! game.

use qaqr_core::{
    api::{
        engine::{self, Applied, BindAction, BindChoice, BindRow, BindScript, BindTarget, Binds},
        games::Chord as CoreChord,
    },
    error::Result,
    task,
};
use qaqr_ui::prelude::*;

use super::state::{text, told};
use crate::status::handler;

const SPEEDS: [f64; 6] = [0.25, 0.5, 0.75, 1.5, 2., 4.];

/// A key as the core holds it.
pub fn core_chord(chord: &Chord) -> CoreChord {
    CoreChord { ctrl: chord.ctrl, alt: chord.alt, shift: chord.shift, key: chord.code.to_string() }
}

fn action_name(action: BindAction) -> String {
    match action {
        BindAction::Speed(speed) => t!("desktop.engine.binds.atSpeed", speed = speed),
        action => text(&format!("binds.actions.{}", action.name())),
    }
}

/// What can be done to a choice, the usual first.
fn actions(choice: &BindChoice) -> Vec<BindAction> {
    match (&choice.target, choice.cycles) {
        (BindTarget::Track(_), _) => [BindAction::Toggle, BindAction::Play, BindAction::Pause, BindAction::Stop]
            .into_iter()
            .chain(SPEEDS.map(BindAction::Speed))
            .collect(),
        (BindTarget::Section(_), true) => vec![BindAction::Press, BindAction::Back],
        (BindTarget::Section(_), false) => vec![BindAction::Press],
    }
}

/// What is being added.
#[derive(Clone, Debug, Default)]
struct Draft {
    /// The place of the choice in the list.
    choice: Option<usize>,
    /// The place of the action among those of the choice.
    action: usize,
    chord: Option<Chord>,
}

pub struct BindsPart {
    game_id: String,
    binds: Option<Binds>,
    error: Option<SharedString>,
    draft: Option<Draft>,
    saving: bool,
}

impl BindsPart {
    pub fn new(game_id: String) -> Self {
        Self { game_id, binds: None, error: None, draft: None, saving: false }
    }

    pub fn read(&mut self, cx: &mut Context<Self>) {
        let game_id = self.game_id.clone();
        cx.spawn(async move |this, cx| {
            let answer = task::attempt(move || engine::binds(&game_id)).await;
            let _ = this.update(cx, |part, cx| {
                match answer {
                    Ok(binds) => (part.binds, part.error) = (Some(binds), None),
                    Err(error) => part.error = Some(error.to_string().into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn change(
        &mut self,
        work: impl FnOnce(&str) -> Result<Applied> + Send + 'static,
        said: Option<&'static str>,
        cx: &mut Context<Self>,
    ) {
        if std::mem::replace(&mut self.saving, true) {
            return;
        }
        let game_id = self.game_id.clone();
        cx.spawn(async move |this, cx| {
            let answer = task::attempt(move || work(&game_id)).await;
            let _ = this.update(cx, |part, cx| {
                part.saving = false;
                match answer {
                    Ok(applied) => {
                        part.draft = None;
                        let toast = match said.filter(|_| applied.note.is_none()) {
                            Some(said) => Toast::new(text(said)).success(),
                            None => told(&applied),
                        };
                        toast.key("engine-binds").show(cx);
                    }
                    Err(error) => Toast::error(&error).key("engine-binds").show(cx),
                }
                part.read(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn row(&self, index: usize, row: &BindRow, cx: &mut Context<Self>) -> SettingRow {
        let (id, removed) = (row.bind.id.clone(), row.bind.id.clone());
        let capture = KeyCapture::new(("bind", index), &row.key)
            .placeholder(t!("common.status.unset"))
            .busy(self.saving)
            .on_change(cx.listener(move |part, chord: &Chord, _, cx| {
                let (id, chord) = (id.clone(), core_chord(chord));
                part.change(move |game_id| engine::set_bind_key(game_id, &id, &chord), None, cx);
            }));
        let remove = IconButton::new(("remove-bind", index), Lucide::Trash, text("binds.remove")).disabled(self.saving).on_click(
            cx.listener(move |part, _, _, cx| {
                let id = removed.clone();
                part.change(move |game_id| engine::remove_bind(game_id, &id), Some("binds.removed"), cx);
            }),
        );
        let element = SettingRow::new(("bind-row", index), row.title.clone());
        let element = match row.bind.action {
            Some(action) => {
                let element = element.description(action_name(action));
                match row.script {
                    BindScript::Ready => element,
                    BindScript::Disabled => element.badge(Badge::new(text("binds.disabled"))),
                    BindScript::Missing => element.note(Tone::Warning, text("binds.missing")),
                }
            }
            None => element.note(Tone::Warning, text("binds.broken")),
        };
        element.control(capture).control(remove)
    }

    fn editor(&self, draft: &Draft, choices: &[BindChoice], cx: &mut Context<Self>) -> Vec<SettingRow> {
        let targets = choices.iter().enumerate().fold(
            Combobox::new("bind-target", draft.choice).placeholder(text("binds.chooseTarget")).width(px(320.)),
            |targets, (index, choice)| targets.option(index, choice.title.clone()),
        );
        let targets = targets.on_change(cx.listener(|part, choice: &usize, _, cx| {
            let chord = part.draft.take().and_then(|draft| draft.chord);
            part.draft = Some(Draft { choice: Some(*choice), action: 0, chord });
            cx.notify();
        }));
        let chosen = draft.choice.and_then(|index| choices.get(index)).cloned();
        let mut rows = vec![SettingRow::new("bind-target-row", text("binds.target")).control(targets)];
        if let Some(choice) = &chosen {
            let uses = actions(choice).into_iter().enumerate().fold(
                Select::new("bind-action", draft.action).width(px(180.)),
                |uses, (index, action)| uses.option(index, action_name(action)),
            );
            let uses = uses.on_change(cx.listener(|part, action: &usize, _, cx| {
                if let Some(draft) = &mut part.draft {
                    draft.action = *action;
                }
                cx.notify();
            }));
            rows.push(SettingRow::new("bind-action-row", text("binds.action")).control(uses));
        }
        let shown = draft.chord.as_ref().map(|chord| chord.names().join(" + ")).unwrap_or_default();
        let key = KeyCapture::new("bind-key", shown).placeholder(t!("common.status.unset")).on_change(cx.listener(
            |part, chord: &Chord, _, cx| {
                if let Some(draft) = &mut part.draft {
                    draft.chord = Some(chord.clone());
                }
                cx.notify();
            },
        ));
        let ready = chosen.clone().zip(draft.chord.as_ref().map(core_chord));
        let action = draft.action;
        let save = Button::new("save-bind", text("binds.add"))
            .primary()
            .small()
            .loading(self.saving)
            .disabled(ready.is_none())
            .on_click(cx.listener(move |part, _, _, cx| {
                let Some((choice, chord)) = ready.clone() else { return };
                let Some(action) = actions(&choice).get(action).copied() else { return };
                part.change(move |game_id| engine::add_bind(game_id, &chord, &choice, action), Some("binds.added"), cx);
            }));
        let cancel = Button::new("cancel-bind", t!("common.actions.cancel")).small().ghost().on_click(cx.listener(|part, _, _, cx| {
            part.draft = None;
            cx.notify();
        }));
        rows.push(SettingRow::new("bind-key-row", text("binds.key")).control(key).control(cancel).control(save));
        rows
    }
}

impl Render for BindsPart {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let group = SettingGroup::new(text("binds.title")).description(text("binds.hint"));
        if let Some(error) = &self.error {
            return group.child(InlineError::new(error.clone()).on_retry(handler(cx, |part, _, cx| part.read(cx))));
        }
        let Some(binds) = self.binds.clone() else { return group.child(super::super::placeholder_rows(1)) };
        let add = Button::new("add-bind", text("binds.add"))
            .small()
            .icon(Lucide::Plus)
            .disabled(binds.choices.is_empty() || self.draft.is_some())
            .on_click(cx.listener(|part, _, _, cx| {
                part.draft = Some(Draft::default());
                cx.notify();
            }));
        let why = match &binds.note {
            Some(note) => Some(note.clone()),
            None if binds.choices.is_empty() => Some(text("binds.noChoices")),
            None => None,
        };
        let add = match why {
            Some(why) => add.tooltip(why),
            None => add,
        };
        let rows: Vec<_> = binds.rows.iter().enumerate().map(|(index, row)| self.row(index, row, cx)).collect();
        let is_empty = rows.is_empty() && self.draft.is_none();
        let editor = self.draft.clone().map(|draft| self.editor(&draft, &binds.choices, cx)).unwrap_or_default();
        group.action(add).children(editor).children(rows).when(is_empty, |group| {
            let empty = EmptyState::new(Lucide::Keyboard, text("binds.none"));
            group.child(match binds.note {
                Some(note) => empty.detail(note),
                None => empty,
            })
        })
    }
}
