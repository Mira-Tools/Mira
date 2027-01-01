//! Which shape keys of a face show which expression. Newer builds find that out by themselves and the player says what is
//! wrong. Otherwise a number is shown on the character by itself and gets the name of what is seen. Either is written down
//! in `faces.ini`, which has the last word.

use std::collections::BTreeMap;

use qaqr_core::{
    api::engine::{self, COMMON_EXPRESSIONS, EngineField, Expressions, Face, FaceKey, FaceMark, Guess, GuessBy},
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
    /// Keys show on the character now, and what they are called.
    trying: Option<SharedString>,
}

/// The keys of a guess as they are written down. Two are the left and the right side.
fn keys_of(guess: &Guess) -> Vec<FaceKey> {
    guess.keys.iter().map(|(number, weight)| FaceKey { number: *number, weight: *weight }).collect()
}

impl FacesPart {
    pub fn new(engine: Entity<Engine>, cx: &mut Context<Self>) -> Self {
        cx.observe(&engine, |part: &mut Self, engine, cx| {
            if !engine.read(cx).can("motion") {
                (part.faces, part.trying) = (None, None);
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
            trying: None,
        }
    }

    /// The character gets its face back when the page is left.
    pub fn show(&mut self, shown: bool, cx: &mut Context<Self>) {
        if !shown && self.trying.is_some() {
            self.end_trial(cx);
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

    fn end_trial(&mut self, cx: &mut Context<Self>) {
        self.attempt(Vec::new(), "".into(), cx);
    }

    /// Shows these keys on the character, or gives the face back without any.
    fn attempt(&mut self, keys: Vec<FaceKey>, name: SharedString, cx: &mut Context<Self>) {
        let Some(face) = self.chosen().map(|face| face.face.clone()) else { return };
        self.trying = (!keys.is_empty()).then_some(name);
        let game_id = self.engine.read(cx).game_id.clone();
        cx.spawn(async move |_, cx| {
            if let Err(error) = task::attempt(move || engine::try_face(&game_id, &face, &keys)).await {
                cx.update(|cx| Toast::error(&error).key("engine-faces").show(cx));
            }
        })
        .detach();
        cx.notify();
    }

    fn turn_to(&mut self, number: u32, cx: &mut Context<Self>) {
        self.number = number;
        let name = t!("desktop.engine.faces.numbered", number = number);
        self.attempt(vec![FaceKey { number, weight: self.weight }], name.into(), cx);
    }

    fn mark(&mut self, expression: String, mark: FaceMark, cx: &mut Context<Self>) {
        let Some(face) = self.chosen().map(|face| face.face.clone()) else { return };
        let own = self.written.entry(face.clone()).or_default();
        let (said, is_found) = match &mark {
            FaceMark::Keys(keys) => {
                own.insert(expression.clone(), keys.clone());
                ("saved", true)
            }
            FaceMark::Never => {
                own.insert(expression.clone(), Vec::new());
                ("left", false)
            }
            FaceMark::Forget => {
                own.remove(&expression);
                ("forgotten", false)
            }
        };
        let said = t!(format!("desktop.engine.faces.{said}"), name = name_of(&expression));
        // The next one of the list is usually the next one to find.
        if let Some(place) = COMMON_EXPRESSIONS.iter().position(|known| *known == expression).filter(|_| is_found) {
            let free = COMMON_EXPRESSIONS[place..].iter().find(|name| !own.contains_key(**name));
            self.expression = free.map_or_else(|| self.expression.clone(), |name| (*name).into());
        }
        self.engine.update(cx, |engine, cx| {
            let work = move |game_id: &str| engine::set_expression(game_id, &face, &expression, &mark);
            let done = move |applied: engine::Applied, _: &mut App| {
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
            .control(step("next-key", Lucide::ChevronRight, text("motion.next"), Some(self.number + 1).filter(|next| *next <= last), cx));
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
                .on_click(cx.listener(move |part, _, _, cx| part.mark(name.clone(), FaceMark::Keys(vec![own]), cx)))
        };
        let mut row = SettingRow::new("expression-row", text("faces.expression")).control(names);
        if joins {
            let (name, label) = (name.clone(), t!("desktop.engine.faces.addMore", name = name_of(&name)));
            let keys = FaceMark::Keys(known.into_iter().chain([own]).collect());
            row = row.control(
                Button::new("mark-more", label)
                    .small()
                    .on_click(cx.listener(move |part, _, _, cx| part.mark(name.clone(), keys.clone(), cx))),
            );
        }
        vec![trial.into_any_element(), strength.into_any_element(), row.control(save).into_any_element()]
    }

    /// What is written down for the face.
    fn decided(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let marked = self.marked().cloned().unwrap_or_default();
        let rows = marked.into_iter().enumerate().map(|(index, (name, keys))| {
            SettingRow::new(("marked", index), name_of(&name))
                .description(match keys.is_empty() {
                    true => text("faces.never"),
                    false => t!("desktop.engine.faces.keys", keys = keys_text(&keys)),
                })
                .control(IconButton::new(("forget", index), Lucide::Trash, t!("common.actions.delete")).on_click(
                    cx.listener(move |part, _, _, cx| part.mark(name.clone(), FaceMark::Forget, cx)),
                ))
                .into_any_element()
        });
        rows.collect()
    }

    /// What the engine found out by itself, for what the player has not written down.
    fn guesses(&self, face: &Face, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let tokens = cx.tokens().clone();
        let quiet = |words: String| div().py(px(10.)).text_color(tokens.fg3).child(words).into_any_element();
        let Some(guesses) = &face.guesses else {
            return vec![quiet(text(if face.problem.is_some() { "faces.guessFailed" } else { "faces.notGuessed" }))];
        };
        let marked = self.marked();
        let open = guesses.iter().filter(|guess| {
            guess.by != GuessBy::File && !marked.is_some_and(|marked| marked.contains_key(&guess.expression))
        });
        let mut open: Vec<&Guess> = open.collect();
        open.sort_by(|a, b| b.used.cmp(&a.used).then(b.confidence.total_cmp(&a.confidence)));
        if open.is_empty() {
            return vec![quiet(text("faces.allDecided"))];
        }
        let rows = open.into_iter().enumerate().map(|(index, guess)| {
            let (keys, name) = (keys_of(guess), guess.expression.clone());
            let (shown, label) = (keys.clone(), SharedString::from(name_of(&name)));
            let state = match (guess.used, guess.by) {
                (_, GuessBy::Rejected) => Badge::new(text("faces.states.rejected")),
                (true, _) => Badge::new(text("faces.states.used")).tone(Tone::Success),
                (false, _) => Badge::new(text("faces.states.unsure")).tone(Tone::Warning),
            };
            let words = t!(
                "desktop.engine.faces.guessed",
                keys = keys_text(&keys),
                sure = format!("{:.0}", guess.confidence * 100.)
            );
            let (accepted, rejected) = (name.clone(), name);
            SettingRow::new(("guess", index), label.clone())
                .badge(state)
                .description(words)
                .control(IconButton::new(("try", index), Lucide::Eye, text("faces.try")).on_click(
                    cx.listener(move |part, _, _, cx| part.attempt(shown.clone(), label.clone(), cx)),
                ))
                .control(Button::new(("accept", index), text("faces.accept")).small().on_click(
                    cx.listener(move |part, _, _, cx| part.mark(accepted.clone(), FaceMark::Keys(keys.clone()), cx)),
                ))
                .control(Button::new(("reject", index), text("faces.reject")).small().on_click(
                    cx.listener(move |part, _, _, cx| part.mark(rejected.clone(), FaceMark::Never, cx)),
                ))
                .into_any_element()
        });
        rows.collect()
    }
}

impl Render for FacesPart {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let live = self.engine.read(cx).can("motion");
        let held = self.engine.read(cx).held(cx);
        let guesses = held.is_some_and(|held| held.status.takes(EngineField::GuessFaces));
        let guessing = held.is_some_and(|held| held.settings.is_on(EngineField::GuessFaces));
        let label = text(match (&self.faces, guesses) {
            (Some(_), _) => "faces.again",
            (None, true) => "faces.read",
            (None, false) => "faces.start",
        });
        let read = Button::new("read-faces", label)
            .small()
            .icon(Lucide::ScanFace)
            .loading(self.reading)
            .disabled(!live)
            .on_click(cx.listener(|part, _, _, cx| part.read(cx)));
        let hint = text(if guesses { "faces.guessHint" } else { "faces.hint" });
        let switch = guesses.then(|| {
            let engine = self.engine.downgrade();
            SettingRow::new("guess", text("faces.guess")).description(text("faces.guessDetail")).control(
                Switch::new("guess", guessing).on_change(move |on: &bool, _, cx| {
                    let _ = engine.update(cx, |engine, cx| engine.set(EngineField::GuessFaces, *on, cx));
                }),
            )
        });
        let group = SettingGroup::new(text("faces.title")).description(hint).action(read).children(switch);
        let faces = match &self.faces {
            _ if !live => return group.child(div().pt(px(12.)).child(Notice::new(Tone::Neutral, text("faces.notRunning")))),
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
            if part.trying.is_some() {
                part.end_trial(cx);
            }
            (part.face, part.number) = (*face, 0);
            cx.notify();
        }));
        let face = self.chosen().cloned();
        let found = face.as_ref().filter(|_| guesses && guessing).map(|face| self.guesses(face, cx)).unwrap_or_default();
        let trial = self.trying.clone().map(|name| {
            let done = Button::new("end-trial", text("faces.done")).small();
            let notice = Notice::new(Tone::Info, t!("desktop.engine.faces.trying", name = name));
            div().py(px(12.)).child(notice.action(done.on_click(cx.listener(|part, _, _, cx| part.end_trial(cx)))))
        });
        let editor = face.map(|face| self.editor(&face, cx)).unwrap_or_default();
        // By hand only what the engine gets wrong has to be found.
        let editor = match guesses && guessing {
            true => vec![Disclosure::new("by-hand", text("faces.byHand")).children(editor).into_any_element()],
            false => editor,
        };
        let decided = self.decided(cx);
        let (first, last) = if guesses && guessing { (decided, editor) } else { (editor, decided) };
        group
            .when(faces.len() > 1, |group| group.child(div().py(px(8.)).flex().child(choices)))
            .children(trial)
            .children(found)
            .children(first)
            .children(last)
    }
}
