//! For authors: the meshes in the scene with their slots, materials and pictures, and a manifest to start from. It works
//! while the game runs and a page asks; developers find it in the navigation.

use std::{
    collections::HashSet,
    sync::Arc,
    time::{Duration, Instant},
};

use qaqr_core::{
    api::spf::{self, Component, Components, Slot, Slots},
    task,
};
use qaqr_ui::{label::Badge, prelude::*};

use super::state::{Spf, text};
use crate::registry::{Head, SettingsPart, groups};

const COMMAND: &str = "inspect";
/// While the game is searched, and for a list that stands.
const SCANNING: Duration = Duration::from_millis(700);
const LOOK: Duration = Duration::from_secs(6);
/// SPF ends a mark that is not renewed within 10 seconds.
const RENEW: Duration = Duration::from_secs(5);
/// Rows that are drawn at once.
const MANY: usize = 80;

/// A component, or one slot of it.
type Part = (u32, Option<u32>);

pub struct InspectPage {
    spf: Entity<Spf>,
    components: Option<Arc<Components>>,
    error: Option<SharedString>,
    query: SharedString,
    open: Option<u32>,
    slots: Option<(u32, Slots)>,
    marked: HashSet<Part>,
    shown: bool,
    looking: bool,
}

impl InspectPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let spf = Spf::of(window, cx);
        cx.observe(&spf, |page: &mut Self, spf, cx| {
            if page.shown && spf.read(cx).can(COMMAND) {
                page.look(cx);
            }
        })
        .detach();
        Self {
            spf,
            components: None,
            error: None,
            query: SharedString::default(),
            open: None,
            slots: None,
            marked: HashSet::new(),
            shown: false,
            looking: false,
        }
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.looking, true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                let started = Instant::now();
                let answer = task::attempt(spf::components).await;
                let next = this.update(cx, |this, cx| {
                    let scanning = match answer {
                        Ok(found) => {
                            let scanning = found.scanning;
                            this.error = None;
                            this.components = Some(Arc::new(found));
                            scanning
                        }
                        Err(error) => {
                            this.error = Some(error.to_string().into());
                            this.components = None;
                            false
                        }
                    };
                    this.looking = this.shown && this.components.is_some();
                    cx.notify();
                    this.looking.then_some(if scanning { SCANNING } else { LOOK })
                });
                let Ok(Some(pause)) = next else { break };
                cx.background_executor().timer(pause.saturating_sub(started.elapsed())).await;
            }
        })
        .detach();
    }

    fn turn(&mut self, id: u32, cx: &mut Context<Self>) {
        self.open = (self.open != Some(id)).then_some(id);
        self.slots = None;
        cx.notify();
        if self.open.is_none() {
            return;
        }
        cx.spawn(async move |this, cx| {
            let answer = task::attempt(move || spf::slots(id)).await;
            let _ = this.update(cx, |this, cx| {
                match answer {
                    Ok(slots) if this.open == Some(id) => this.slots = Some((id, slots)),
                    Ok(_) => {}
                    Err(error) => {
                        this.open = None;
                        Toast::error(&error).show(cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Has a part blink until it is clicked again or the page is left.
    fn mark(&mut self, part: Part, cx: &mut Context<Self>) {
        let on = !self.marked.remove(&part);
        if on {
            self.marked.insert(part);
        }
        cx.notify();
        cx.spawn(async move |this, cx| {
            loop {
                let answer = task::attempt(move || spf::mark(part.0, part.1, on)).await;
                let go_on = this.update(cx, |this, cx| {
                    if let Err(error) = answer {
                        this.marked.remove(&part);
                        Toast::error(&error).key("spf-mark").show(cx);
                        cx.notify();
                    }
                    on && this.marked.contains(&part)
                });
                if !go_on.unwrap_or(false) {
                    break;
                }
                cx.background_executor().timer(RENEW).await;
                if !this.update(cx, |this, _| this.marked.contains(&part)).unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
    }

    fn sample(&mut self, id: u32, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let answer = task::attempt(move || spf::sample(id)).await;
            let _ = this.update(cx, |_, cx| match answer {
                Ok(sample) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(sample));
                    Toast::new(text("inspect.sampleCopied")).success().show(cx);
                }
                Err(error) => Toast::error(&error).show(cx),
            });
        })
        .detach();
    }

    fn mark_button(&self, part: Part, cx: &mut Context<Self>) -> IconButton {
        let on = self.marked.contains(&part);
        let label = text(if on { "inspect.unmark" } else { "inspect.mark" });
        IconButton::new(SharedString::from(format!("mark-{part:?}")), Lucide::Crosshair, label)
            .small()
            .active(on)
            .on_click(cx.listener(move |page, _, _, cx| page.mark(part, cx)))
    }

    fn slot(&self, id: u32, slot: &Slot, tokens: &Tokens, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let quiet = |words: String| div().text_size(text::SMALL).text_color(tokens.fg3).child(words);
        let values = |title: &str, values: Vec<(String, String)>| {
            (!values.is_empty()).then(|| {
                div()
                    .flex()
                    .flex_col()
                    .child(quiet(text(&format!("inspect.{title}"))))
                    .children(values.into_iter().map(|(name, value)| InfoRow::new(name, value).mono().copyable()))
            })
        };
        let number = |value: f64| format!("{value:.3}");
        let scalars = slot.scalars.iter().map(|(name, value)| (name.clone(), number(*value))).collect();
        let vectors = slot.vectors.iter().map(|(name, a, b, c, d)| {
            (name.clone(), [*a, *b, *c, *d].map(number).join(", "))
        });
        let textures = slot.textures.iter().map(|(name, path)| (name.clone(), path.clone())).collect();
        let head = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(div().w(px(28.)).flex_none().text_color(tokens.fg3).child(slot.index.to_string()))
            .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(slot.name.clone()))
            .children((!slot.blend.is_empty()).then(|| Badge::new(slot.blend.clone())))
            .children((!slot.shown).then(|| Badge::new(text("inspect.hidden")).tone(Tone::Warning)))
            .child(self.mark_button((id, Some(slot.index)), cx));
        div()
            .py(px(8.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(head)
            .child(
                div()
                    .pl(px(36.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(InfoRow::new(text("inspect.material"), slot.material.clone()).mono().copyable())
                    .when(!slot.parent.is_empty() && slot.parent != slot.material, |rows| {
                        rows.child(InfoRow::new(text("inspect.parent"), slot.parent.clone()).mono().copyable())
                    })
                    .children(values("textures", textures))
                    .children(values("scalars", scalars))
                    .children(values("vectors", vectors.collect())),
            )
    }

    fn component(&self, component: &Component, tokens: &Tokens, cx: &mut Context<Self>) -> Disclosure {
        let id = component.id;
        let name = component.mesh.rsplit('/').next().unwrap_or_default().split('.').next().unwrap_or_default();
        let title = if name.is_empty() { component.actor.clone() } else { name.to_owned() };
        let role = format!("desktop.spf.inspect.roles.{}", component.role);
        let role = if qaqr_core::i18n::exists(&role) { t!(role) } else { component.role.clone() };
        let open = self.open == Some(id);
        let mut entry = Disclosure::new(("component", id as usize), title)
            .detail(role)
            .trailing(self.mark_button((id, None), cx))
            .open(open)
            .on_toggle(cx.listener(move |page, _: &bool, _, cx| page.turn(id, cx)));
        if !open {
            return entry;
        }
        let lod = format!("{} / {}", component.lod, component.lods);
        entry = entry
            .child(InfoRow::new(text("inspect.mesh"), component.mesh.clone()).mono().copyable())
            .child(InfoRow::new(text("inspect.skeleton"), component.skeleton.clone()).mono().copyable())
            .child(InfoRow::new(text("inspect.actor"), component.actor.clone()).mono().copyable())
            .child(InfoRow::new(text("inspect.lod"), lod))
            .when(!component.mods.is_empty(), |entry| entry.child(InfoRow::new("Mod", component.mods.join(", "))));
        let Some((_, slots)) = self.slots.as_ref().filter(|slots| slots.0 == id) else {
            return entry.child(super::super::placeholder_rows(2));
        };
        if slots.bones > 0 {
            entry = entry.child(InfoRow::new(text("inspect.bones"), slots.bones.to_string()));
        }
        if !slots.morphs.is_empty() {
            entry = entry.child(InfoRow::new(text("inspect.morphs"), slots.morphs.join(", ")).mono().copyable());
        }
        let sample = Button::new(("sample", id as usize), text("inspect.sample"))
            .small()
            .icon(Lucide::Copy)
            .on_click(cx.listener(move |page, _, _, cx| page.sample(id, cx)));
        let rows: Vec<_> = slots.slots.iter().map(|slot| self.slot(id, slot, tokens, cx).into_any_element()).collect();
        entry
            .child(
                div()
                    .pt(px(8.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_color(tokens.fg3).child(format!("{} · {}", text("inspect.slots"), slots.slots.len())))
                    .child(sample),
            )
            .children(rows)
    }
}

impl SettingsPart for InspectPage {
    fn head(&mut self, head: Head, _: &mut Window, cx: &mut Context<Self>) -> Head {
        Spf::bar(&self.spf, head, "inspect", cx)
    }

    fn shown(&mut self, shown: bool, _: Option<SharedString>, _: &mut Window, cx: &mut Context<Self>) {
        self.shown = shown;
        self.spf.update(cx, |spf, cx| spf.show(shown, cx));
        if !shown {
            for part in std::mem::take(&mut self.marked) {
                cx.background_spawn(async move { spf::mark(part.0, part.1, false) }).detach();
            }
        }
    }
}

impl Render for InspectPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = cx.tokens().clone();
        let spf = self.spf.read(cx);
        let page = groups();
        if spf.live().is_none() {
            return page.child(EmptyState::new(Lucide::ScanSearch, text("inspect.notRunning")));
        }
        if !spf.can(COMMAND) {
            return page.child(EmptyState::new(Lucide::CircleArrowUp, text("inspect.unsupported")));
        }
        if let Some(error) = &self.error {
            return page.child(Notice::new(Tone::Warning, error.clone()));
        }
        let Some(found) = self.components.clone() else { return page.child(super::super::placeholder_rows(8)) };
        let query = self.query.trim().to_lowercase();
        let matches = |component: &&Component| {
            let words = [&component.actor, &component.mesh, &component.role].into_iter().chain(&component.mods);
            query.is_empty() || words.into_iter().any(|word| word.to_lowercase().contains(&query))
        };
        let listed: Vec<&Component> = found.components.iter().filter(matches).collect();
        let search = SearchField::new("component-search", self.query.clone()).placeholder(text("inspect.search")).on_change(
            cx.listener(|page, query: &SharedString, _, cx| {
                page.query = query.clone();
                cx.notify();
            }),
        );
        let count = t!("desktop.spf.inspect.count", count = listed.len());
        let rows: Vec<_> =
            listed.iter().take(MANY).map(|component| self.component(component, &tokens, cx).into_any_element()).collect();
        let empty = rows.is_empty() && !found.scanning;
        let mut group = SettingGroup::new(text("inspect.components")).description(count);
        if found.scanning {
            group = group.action(Spinner::new());
        }
        page.child(search).child(group.children(rows).when(empty, |group| {
            group.child(EmptyState::new(Lucide::ScanSearch, text("inspect.empty")))
        }))
    }
}
