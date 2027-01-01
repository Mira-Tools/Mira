//! Which shape key of a face shows which expression. Nobody but the player can tell: a number is shown on the
//! character by itself and gets the name of what is seen.

use std::collections::BTreeMap;

use qaqr_core::{
    api::engine::{self, COMMON_EXPRESSIONS, Expressions, Face, FaceKey},
    i18n, task,
};
use qaqr_ui::prelude::*;

use super::state::{Engine, text, told};

/// What players call an expression. Motions have Japanese names for them.
fn name_of(expression: &str) -> String {
    let key = format!("desktop.engine.faces.names.{expression}");
    if i18n::exists(&key) { t!(key) } else { expression.to_owned() }
}

fn keys_text(keys: &[FaceKey]) -> String {
    let one = |key: &FaceKey| match key.weight {
        1. => key.number.to_string(),
        weight => format!("{} × {weight}", key.number),
    };
    keys.iter().map(one).collect::<Vec<_>>().join(" + ")
}

pub struct FacesPart {
    engine: Entity<Engine>,
    /// Nothing before the game was asked.
    faces: Option<Vec<Face>>,
    face: usize,
    written: BTreeMap<String, Expressions>,
    number: u32,
    weight: f64,
    expression: SharedString,
    reading: bool,
    /// A number shows on the character now.
    trying: bool,
}

impl FacesPart {
    pub fn new(engine: Entity<Engine>, cx: &mut Context<Self>) -> Self {
        cx.observe(&engine, |part: &mut Self, engine, cx| {
            if !engine.read(cx).can("motion") {
                (part.faces, part.trying) = (None, false);
            }
            cx.notify();
        })
        .detach();
        Self {
            engine,
            faces: None,
            face: 0,
            written: BTreeMap::new(),
            number: 0,
            weight: 1.,
            expression: COMMON_EXPRESSIONS[0].into(),
            reading: false,
            trying: false,
        }
    }

    /// The character gets its face back when the page is left.
    pub fn show(&mut self, shown: bool, cx: &mut Context<Self>) {
        if !shown && self.trying {
            self.attempt(None, cx);
        }
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        self.reading = true;
        let game_id = self.engine.read(cx).game_id.clone();
        cx.spawn(async move |this, cx| {
            let answer = task::attempt(move || Ok((engine::faces(&game_id)?, engine::expressions(&game_id)?))).await;
            let _ = this.update(cx, |part, cx| {
                part.reading = false;
                match answer {
                    Ok((faces, written)) => {
                        part.face = part.face.min(faces.len().saturating_sub(1));
                        (part.faces, part.written) = (Some(faces), written);
                    }
                    Err(error) => Toast::error(&error).key("engine-faces").show(cx),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn chosen(&self) -> Option<&Face> {
        self.faces.as_ref()?.get(self.face)
    }

    fn marked(&self) -> Option<&Expressions> {
        self.written.get(&self.chosen()?.face)
    }

    /// Shows the number on the character, or gives the face back.
    fn attempt(&mut self, key: Option<FaceKey>, cx: &mut Context<Self>) {
        let Some(face) = self.chosen().map(|face| face.face.clone()) else { return };
        self.trying = key.is_some();
        let game_id = self.engine.read(cx).game_id.clone();
        cx.spawn(async move |_, cx| {
            if let Err(error) = task::attempt(move || engine::try_face(&game_id, &face, key)).await {
                cx.update(|cx| Toast::error(&error).key("engine-faces").show(cx));
            }
        })
        .detach();
        cx.notify();
    }

    fn turn_to(&mut self, number: u32, cx: &mut Context<Self>) {
        self.number = number;
        self.attempt(Some(FaceKey { number, weight: self.weight }), cx);
    }

    fn mark(&mut self, expression: String, keys: Vec<FaceKey>, cx: &mut Context<Self>) {
        let Some(face) = self.chosen().map(|face| face.face.clone()) else { return };
        let said = match keys.is_empty() {
            true => t!("desktop.engine.faces.forgotten", name = name_of(&expression)),
            false => t!("desktop.engine.faces.saved", name = name_of(&expression)),
        };
        let own = self.written.entry(face.clone()).or_default();
        if keys.is_empty() {
            own.remove(&expression);
        } else {
            own.insert(expression.clone(), keys.clone());
        }
        // The next one of the list is usually the next one to find.
        if let Some(place) = COMMON_EXPRESSIONS.iter().position(|known| *known == expression).filter(|_| !keys.is_empty()) {
            let free = COMMON_EXPRESSIONS[place..].iter().find(|name| !own.contains_key(**name));
            self.expression = free.map_or_else(|| self.expression.clone(), |name| (*name).into());
        }
        self.engine.update(cx, |engine, cx| {
            let work = move |game_id: &str| engine::set_expression(game_id, &face, &expression, &keys);
            let done = move |applied: engine::Applied, _: &mut Context<Engine>| {
                Some(if applied.note.is_some() { told(&applied) } else { Toast::new(said).success() })
            };
            engine.run(work, done, cx);
        });
        cx.notify();
    }

    fn editor(&self, face: &Face, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let last = face.keys.saturating_sub(1);
        let step = |id: &'static str, icon, label: String, number: Option<u32>, cx: &mut Context<Self>| {
            IconButton::new(id, icon, label).disabled(number.is_none()).on_click(cx.listener(move |part, _, _, cx| {
                if let Some(number) = number {
                    part.turn_to(number, cx);
                }
            }))
        };
        let number = NumberField::new("face-number", f64::from(self.number))
            .range(0., f64::from(last))
            .step(1.)
            .on_commit(cx.listener(|part, number: &f64, _, cx| part.turn_to(*number as u32, cx)));
        let trial = SettingRow::new("number", text("faces.number"))
            .description(text("faces.numberHint"))
            .control(step("previous-key", Lucide::ChevronLeft, text("motion.previous"), self.number.checked_sub(1), cx))
            .control(number)
            .control(step("next-key", Lucide::ChevronRight, text("motion.next"), Some(self.number + 1).filter(|next| *next <= last), cx))
            .when(self.trying, |row| {
                let done = Button::new("end-trial", text("faces.done")).small().on_click(cx.listener(|part, _, _, cx| part.attempt(None, cx)));
                row.note(Tone::Info, t!("desktop.engine.faces.trying", number = self.number)).control(done)
            });
        let strength = Slider::new("face-weight", self.weight).range(0., 1.).step(0.05).field().on_commit(cx.listener(
            |part, weight: &f64, _, cx| {
                part.weight = *weight;
                part.turn_to(part.number, cx);
            },
        ));
        let strength = SettingRow::new("weight", text("faces.strength")).control(div().w(px(280.)).child(strength));
        let marked = self.marked().cloned().unwrap_or_default();
        let others = marked.keys().filter(|name| !COMMON_EXPRESSIONS.contains(&name.as_str())).cloned();
        let names = COMMON_EXPRESSIONS.iter().map(|name| (*name).to_owned()).chain(others).fold(
            Select::new("expression", self.expression.to_string()).width(px(180.)),
            |names, name| {
                let label = name_of(&name);
                let label = if marked.contains_key(&name) { format!("{label} ✓") } else { label };
                names.option(name, label)
            },
        );
        let names = names.on_change(cx.listener(|part, name: &String, _, cx| {
            part.expression = name.clone().into();
            cx.notify();
        }));
        let (own, name) = (FaceKey { number: self.number, weight: self.weight }, self.expression.to_string());
        let known = marked.get(&name).cloned().unwrap_or_default();
        let joins = !known.is_empty() && known.iter().all(|key| key.number != own.number);
        let save = {
            let name = name.clone();
            Button::new("mark", text("faces.add"))
                .primary()
                .small()
                .on_click(cx.listener(move |part, _, _, cx| part.mark(name.clone(), vec![own], cx)))
        };
        let mut row = SettingRow::new("expression-row", text("faces.expression")).control(names);
        if joins {
            let (name, label) = (name.clone(), t!("desktop.engine.faces.addMore", name = name_of(&name)));
            let keys: Vec<FaceKey> = known.into_iter().chain([own]).collect();
            row = row.control(
                Button::new("mark-more", label)
                    .small()
                    .on_click(cx.listener(move |part, _, _, cx| part.mark(name.clone(), keys.clone(), cx))),
            );
        }
        let mut rows = vec![trial.into_any_element(), strength.into_any_element(), row.control(save).into_any_element()];
        rows.extend(marked.into_iter().enumerate().map(|(index, (name, keys))| {
            SettingRow::new(("marked", index), name_of(&name))
                .description(keys_text(&keys))
                .control(IconButton::new(("forget", index), Lucide::Trash, t!("common.actions.delete")).on_click(
                    cx.listener(move |part, _, _, cx| part.mark(name.clone(), Vec::new(), cx)),
                ))
                .into_any_element()
        }));
        rows
    }
}

impl Render for FacesPart {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let live = self.engine.read(cx).can("motion");
        let label = text(if self.faces.is_some() { "faces.again" } else { "faces.start" });
        let read = Button::new("read-faces", label)
            .small()
            .icon(Lucide::ScanFace)
            .loading(self.reading)
            .disabled(!live)
            .on_click(cx.listener(|part, _, _, cx| part.read(cx)));
        let group = SettingGroup::new(text("faces.title")).description(text("faces.hint")).action(read);
        let faces = match &self.faces {
            _ if !live => return group.child(Notice::new(Tone::Neutral, text("faces.notRunning"))),
            None => return group,
            Some(faces) if faces.is_empty() => {
                return group.child(EmptyState::new(Lucide::ScanFace, text("faces.none")));
            }
            Some(faces) => faces.clone(),
        };
        let count = |face: &Face| self.written.get(&face.face).map_or(0, BTreeMap::len);
        let choices = faces.iter().enumerate().fold(Segmented::new("face", self.face), |choices, (index, face)| {
            choices.option(
                index,
                match count(face) {
                    0 => t!("desktop.engine.faces.face", number = index + 1),
                    count => t!("desktop.engine.faces.faceMarked", number = index + 1, count = count),
                },
            )
        });
        let choices = choices.on_change(cx.listener(|part, face: &usize, _, cx| {
            if part.trying {
                part.attempt(None, cx);
            }
            (part.face, part.number) = (*face, 0);
            cx.notify();
        }));
        let rows = self.chosen().cloned().map(|face| self.editor(&face, cx)).unwrap_or_default();
        group.when(faces.len() > 1, |group| group.child(div().py(px(8.)).flex().child(choices))).children(rows)
    }
}
