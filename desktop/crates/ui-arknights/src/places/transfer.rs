//! Versions to and from AMR on a phone in the same network: which phone, then what each side has
//! that the other has not.

use std::{
    collections::HashSet,
    rc::Rc,
    sync::Arc,
};

use gpui_kit::component::input::InputEvent;
use qaqr_core::{
    api::{
        arknights::ModName,
        arknights_transfer::{
            self as transfer, Connection, Entry, Failed, Hello, PHONES, Phone, Search, Side, TRANSFERRING, WRONG_CODE,
            arknights_phone_compare, arknights_phone_connect, arknights_phone_receive, arknights_phone_receive_presets,
            arknights_phone_send, arknights_phone_send_presets, total_size,
        },
    },
    error::{Error, Result, error_code, is_canceled},
    task,
    view::{
        downloads::file_size,
        search::{Searchable, normalize},
    },
};
use qaqr_ui::{label::tooltip, prelude::*};
use qaqr_ui_library::presets;

use super::Place;
use crate::page::{Links, Target};

const ROW: Pixels = px(50.);
const HEADING: Pixels = px(34.);
/// The width of what is asked before there is a connection.
const FORM: Pixels = px(440.);

/// A line of the comparison with what a search finds it by.
struct Line {
    entry: Entry,
    search: Searchable,
}

struct Connected {
    connection: Connection,
    hello: Hello,
    /// Nothing until the first comparison was made.
    lines: Option<Rc<Vec<Line>>>,
    /// The comparison is being made.
    reading: bool,
}

/// What of the comparison is listed.
#[derive(Default)]
struct Shown {
    /// Positions of lines, by group.
    rows: Vec<usize>,
    groups: Vec<(SharedString, usize)>,
}

pub struct TransferPage {
    links: Links,
    /// Looks for phones while the page is open and has none.
    search: Option<Search>,
    phones: Vec<Phone>,
    address: Entity<InputState>,
    code: Entity<InputState>,
    connecting: bool,
    error: Option<SharedString>,
    phone: Option<Connected>,
    side: Side,
    query: SharedString,
    shown: Rc<Shown>,
    /// Lines that are ticked, by their ids.
    chosen: HashSet<String>,
    list: VirtualState,
    /// A transfer runs, perhaps one that was begun on an earlier page.
    busy: bool,
}

impl TransferPage {
    pub fn new(links: Links, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let address = cx.new(|cx| InputState::new(window, cx).default_value(transfer::last_address()));
        let code = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe_in(&address, window, |this, address, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => this.connect(window, cx),
            // A pasted link brings the code along.
            InputEvent::Change => {
                let text = address.read(cx).value();
                let code = transfer::address::parse(&text).ok().and_then(|(_, code)| code);
                if let Some(code) = code {
                    this.code.update(cx, |field, cx| field.set_value(code, window, cx));
                    this.connect(window, cx);
                }
            }
            _ => {}
        })
        .detach();
        cx.subscribe_in(&code, window, |this, code, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => this.connect(window, cx),
            InputEvent::Change => {
                this.error = None;
                if transfer::address::code(&code.read(cx).value()).is_some() {
                    this.connect(window, cx);
                }
                cx.notify();
            }
            _ => {}
        })
        .detach();
        cx.spawn(async |this, cx| {
            let mut found = PHONES.stream();
            while let Some(phones) = found.latest().await {
                let known = this.update(cx, |this, cx| {
                    this.phones = phones;
                    cx.notify();
                });
                if known.is_err() {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async |this, cx| {
            let mut changes = TRANSFERRING.stream();
            while changes.next().await.is_some() {
                let known = this.update(cx, |this, cx| {
                    let was_busy = std::mem::replace(&mut this.busy, transfer::is_running());
                    // What arrived meanwhile is no longer missing.
                    if was_busy && !this.busy {
                        this.compare(cx);
                    }
                    cx.notify();
                });
                if known.is_err() {
                    break;
                }
            }
        })
        .detach();
        let mut this = Self {
            links,
            search: None,
            phones: Vec::new(),
            address,
            code,
            connecting: true,
            error: None,
            phone: None,
            side: Side::Phone,
            query: SharedString::default(),
            shown: Rc::default(),
            chosen: HashSet::new(),
            list: VirtualState::new(cx),
            busy: transfer::is_running(),
        };
        this.reconnect(window, cx);
        this
    }

    // Connecting.

    /// The phone of before is asked first: the page there may have stayed open.
    fn reconnect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let found = task::attempt(|| Ok(transfer::reconnect())).await.ok().flatten();
            let _ = this.update_in(cx, |this, _, cx| match found {
                Some((connection, hello)) => this.connected(connection, hello, cx),
                None => this.look(cx),
            });
        })
        .detach();
    }

    /// Shows the form and looks for phones.
    fn look(&mut self, cx: &mut Context<Self>) {
        self.phone = None;
        self.connecting = false;
        self.search.get_or_insert_with(transfer::search);
        cx.notify();
    }

    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.connecting || self.phone.is_some() {
            return;
        }
        let (address, code) = (self.address.read(cx).value(), self.code.read(cx).value());
        self.connecting = true;
        self.error = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = task::attempt(move || arknights_phone_connect(&address, &code)).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.connecting = false;
                match result {
                    Ok((connection, hello)) => this.connected(connection, hello, cx),
                    Err(error) => this.refused(&error, window, cx),
                }
            });
        })
        .detach();
    }

    fn refused(&mut self, error: &Error, window: &mut Window, cx: &mut Context<Self>) {
        if error_code(error) == Some(WRONG_CODE) {
            self.code.update(cx, |field, cx| {
                field.set_value("", window, cx);
                field.focus(window, cx);
            });
        }
        self.look(cx);
        self.error = Some(error.to_string().into());
    }

    fn connected(&mut self, connection: Connection, hello: Hello, cx: &mut Context<Self>) {
        self.search = None;
        self.connecting = false;
        self.error = None;
        self.chosen.clear();
        self.phone = Some(Connected { connection, hello, lines: None, reading: false });
        self.arrange();
        self.compare(cx);
    }

    fn disconnect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        transfer::forget_connection();
        self.code.update(cx, |field, cx| field.set_value("", window, cx));
        self.look(cx);
    }

    // The comparison.

    fn compare(&mut self, cx: &mut Context<Self>) {
        let Some(phone) = self.phone.as_mut().filter(|phone| !phone.reading) else { return };
        phone.reading = true;
        cx.notify();
        let connection = phone.connection.clone();
        cx.spawn(async move |this, cx| {
            let found = task::attempt(move || {
                let hello = connection.hello()?;
                let line = |entry: Entry| {
                    let terms = [entry.name.as_str(), &entry.part, &entry.author];
                    Line { search: Searchable::new(&entry.group, terms), entry }
                };
                Ok((hello, arknights_phone_compare(&connection)?.into_iter().map(line).collect::<Vec<_>>()))
            })
            .await;
            let _ = this.update(cx, |this, cx| {
                let Some(phone) = &mut this.phone else { return };
                phone.reading = false;
                match found {
                    Ok((hello, lines)) => {
                        phone.hello = hello;
                        phone.lines = Some(Rc::new(lines));
                        this.error = None;
                        this.arrange();
                    }
                    Err(error) if error_code(&error) == Some(WRONG_CODE) => {
                        this.look(cx);
                        this.error = Some(error.to_string().into());
                    }
                    Err(error) => this.error = Some(error.to_string().into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn lines(&self) -> Rc<Vec<Line>> {
        self.phone.as_ref().and_then(|phone| phone.lines.clone()).unwrap_or_default()
    }

    /// Picks what is listed: one side, and what the search finds.
    fn arrange(&mut self) {
        let (lines, query) = (self.lines(), normalize(&self.query));
        let mut shown = Shown::default();
        for (index, line) in lines.iter().enumerate() {
            if line.entry.side != self.side || !line.search.matches(&query) {
                continue;
            }
            match shown.groups.last_mut() {
                Some((group, count)) if group.as_ref() == line.entry.group => *count += 1,
                _ => shown.groups.push((line.entry.group.clone().into(), 1)),
            }
            shown.rows.push(index);
        }
        self.shown = Rc::new(shown);
        let known: HashSet<&str> = lines.iter().filter(|line| is_choosable(&line.entry)).map(|line| line.entry.id.as_str()).collect();
        self.chosen.retain(|id| known.contains(id.as_str()));
    }

    /// The ticked lines of the side that is shown, also those the search hides.
    fn chosen_entries<'a>(&'a self, lines: &'a [Line]) -> impl Iterator<Item = &'a Entry> {
        lines.iter().map(|line| &line.entry).filter(|entry| entry.side == self.side && self.chosen.contains(&entry.id))
    }

    fn choose(&mut self, rows: &[usize], chosen: bool, cx: &mut Context<Self>) {
        let lines = self.lines();
        for entry in rows.iter().filter_map(|row| lines.get(*row)).map(|line| &line.entry).filter(|entry| is_choosable(entry)) {
            if chosen {
                self.chosen.insert(entry.id.clone());
            } else {
                self.chosen.remove(&entry.id);
            }
        }
        cx.notify();
    }

    // The transfer. It goes on when the page is left.

    fn transfer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let lines = self.lines();
        let Some(phone) = self.phone.as_ref().filter(|_| !self.busy) else { return };
        let connection = phone.connection.clone();
        let chosen: Vec<&Entry> = self.chosen_entries(&lines).collect();
        if chosen.is_empty() {
            return;
        }
        match self.side {
            Side::Phone => {
                let wanted: Vec<Arc<_>> = chosen.iter().filter_map(|entry| entry.remote.clone()).collect();
                let work = move || arknights_phone_receive(&connection, wanted);
                carry_out(work, |received| {
                    let done = t!("desktop.ark.transfer.received", count = received.added.len());
                    let known = (received.known > 0).then(|| t!("desktop.ark.transfer.known", count = received.known));
                    (done, known, received.failed)
                }, window, cx);
            }
            Side::Here => {
                let versions: Vec<ModName> = chosen.iter().filter_map(|entry| entry.version.clone()).collect();
                let work = move || arknights_phone_send(&connection, &versions);
                carry_out(work, |sent| {
                    (t!("desktop.ark.transfer.sent", count = sent.files), Some(t!("desktop.ark.transfer.goOnThere")), sent.failed)
                }, window, cx);
            }
            Side::Both => return,
        }
        self.busy = true;
        cx.notify();
    }

    fn receive_presets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(connection) = self.phone.as_ref().map(|phone| phone.connection.clone()) else { return };
        cx.spawn_in(window, async move |_, cx| {
            let plan = task::attempt(move || arknights_phone_receive_presets(&connection)).await;
            let _ = cx.update(|window, cx| match plan {
                Ok(plan) => presets::review(plan, window, cx),
                Err(error) => Toast::error(&error).show_in(window, cx),
            });
        })
        .detach();
    }

    fn send_presets(&mut self, ids: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(connection) = self.phone.as_ref().map(|phone| phone.connection.clone()) else { return };
        let done = |count| (t!("desktop.ark.transfer.presetsSent", count = count), None, Vec::new());
        carry_out(move || arknights_phone_send_presets(&connection, &ids), done, window, cx);
    }

    fn presets_menu(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Menu {
        let menu = Menu::new().item(
            MenuItem::new(t!("desktop.ark.transfer.presetsReceive"))
                .icon(Lucide::ArrowDownToLine)
                .on_click(cx.listener(|this, _, window, cx| this.receive_presets(window, cx))),
        );
        let shared = presets::shared(cx);
        let own: Vec<_> = shared.read(cx).all().iter().filter(|preset| !preset.is_built_in).cloned().collect();
        if own.is_empty() {
            return menu;
        }
        let all: Vec<String> = own.iter().map(|preset| preset.id.clone()).collect();
        let menu = menu.separator().item(
            MenuItem::new(t!("desktop.ark.transfer.presetsSend"))
                .icon(Lucide::ArrowUpFromLine)
                .on_click(cx.listener(move |this, _, window, cx| this.send_presets(all.clone(), window, cx))),
        );
        menu.items(own.into_iter().take(12).map(|preset| {
            MenuItem::new(presets::name(&preset)).on_click(cx.listener(move |this, _, window, cx| {
                this.send_presets(vec![preset.id.clone()], window, cx);
            }))
        }))
    }

    // Drawing.

    /// Which phone, and the code it shows.
    fn form(&self, cx: &mut Context<Self>) -> AnyElement {
        let tokens = cx.tokens().clone();
        let typed = self.address.read(cx).value();
        let phones = self.phones.iter().enumerate().map(|(index, phone)| {
            let address = phone.address.to_string();
            let selected = typed.as_ref() == address;
            div()
                .id(("phone", index))
                .h(px(44.))
                .px(px(12.))
                .flex()
                .items_center()
                .gap(px(10.))
                .rounded(radius::CONTROL)
                .bg(if selected { tokens.accent_soft } else { tokens.control })
                .cursor_pointer()
                .when(!selected, |row| row.hover(|style| style.bg(tokens.control_hover)))
                .child(icon(Lucide::Smartphone, px(16.), if selected { tokens.accent_text } else { tokens.fg2 }))
                .child(div().flex_1().min_w_0().truncate().child(phone.name.clone()))
                .child(div().text_size(text::SMALL).text_color(tokens.fg3).child(address.clone()))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.address.update(cx, |field, cx| field.set_value(address.clone(), window, cx));
                    this.code.update(cx, |field, cx| field.focus(window, cx));
                    this.error = None;
                    cx.notify();
                }))
        });
        let looking = self.phones.is_empty().then(|| {
            div()
                .h(px(44.))
                .px(px(12.))
                .flex()
                .items_center()
                .gap(px(10.))
                .rounded(radius::CONTROL)
                .bg(tokens.control)
                .text_color(tokens.fg3)
                .child(Spinner::new())
                .child(t!("desktop.ark.transfer.looking"))
        });
        let ready = !typed.trim().is_empty() && !self.code.read(cx).value().trim().is_empty();
        div()
            .w_full()
            .flex()
            .justify_center()
            .pt(px(28.))
            .child(
                div()
                    .w(FORM)
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(text::LARGE)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(t!("desktop.ark.transfer.openThere")),
                            )
                            .child(
                                div()
                                    .text_size(text::SMALL)
                                    .text_color(tokens.fg3)
                                    .text_center()
                                    .child(t!("desktop.ark.transfer.ownNetwork")),
                            ),
                    )
                    .child(div().flex().flex_col().gap(px(6.)).children(phones).children(looking))
                    .child(Labeled::new(
                        t!("desktop.ark.transfer.address"),
                        TextField::of(&self.address).placeholder("192.168.1.5:38311").disabled(self.connecting),
                    ))
                    .child(Labeled::new(
                        t!("desktop.ark.transfer.code"),
                        TextField::of(&self.code)
                            .large()
                            .mono()
                            .placeholder("ABCD 2345")
                            .max_length(16)
                            .disabled(self.connecting)
                            .error(self.error.clone()),
                    ))
                    .child(
                        Button::new("connect", t!("desktop.ark.transfer.connect"))
                            .primary()
                            .wide()
                            .loading(self.connecting)
                            .disabled(!ready)
                            .on_click(cx.listener(|this, _, window, cx| this.connect(window, cx))),
                    ),
            )
            .into_any_element()
    }

    /// The choice of a side, the search and the one action.
    fn filters(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let lines = self.lines();
        let count = |side: Side| lines.iter().filter(|line| line.entry.side == side).count().to_string();
        let choosable: Vec<usize> =
            self.shown.rows.iter().copied().filter(|row| is_choosable(&lines[*row].entry)).collect();
        let ticked = choosable.iter().filter(|row| self.chosen.contains(&lines[**row].entry.id)).count();
        let all = choosable.len();
        let chosen: Vec<&Entry> = self.chosen_entries(&lines).collect();
        let (amount, size) = (chosen.len(), size_text(total_size(chosen.iter().copied())));
        let action = match (self.side, amount) {
            (Side::Both, _) => None,
            (Side::Phone, 0) => Some((Lucide::ArrowDownToLine, t!("desktop.ark.transfer.receive"))),
            (Side::Here, 0) => Some((Lucide::ArrowUpFromLine, t!("desktop.ark.transfer.send"))),
            (Side::Phone, _) => {
                Some((Lucide::ArrowDownToLine, t!("desktop.ark.transfer.receiveChosen", count = amount, size = size)))
            }
            (Side::Here, _) => {
                Some((Lucide::ArrowUpFromLine, t!("desktop.ark.transfer.sendChosen", count = amount, size = size)))
            }
        };
        div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(10.))
            .when(self.side != Side::Both, |bar| {
                bar.child(
                    Checkbox::new("all", all > 0 && ticked == all)
                        .mixed(ticked > 0 && ticked < all)
                        .disabled(all == 0)
                        .on_change(cx.listener(move |this, checked: &bool, _, cx| this.choose(&choosable, *checked, cx))),
                )
            })
            .child(
                Segmented::new("side", self.side)
                    .option(Side::Phone, t!("desktop.ark.transfer.onlyPhone"))
                    .count(count(Side::Phone))
                    .option(Side::Here, t!("desktop.ark.transfer.onlyComputer"))
                    .count(count(Side::Here))
                    .option(Side::Both, t!("desktop.ark.transfer.both"))
                    .count(count(Side::Both))
                    .on_change(cx.listener(|this, side: &Side, _, cx| {
                        this.side = *side;
                        this.list.scroll_to_top();
                        this.arrange();
                        cx.notify();
                    })),
            )
            .child(
                SearchField::new("search", self.query.clone())
                    .width(px(220.))
                    .placeholder(t!("desktop.ark.transfer.search"))
                    .on_change(cx.listener(|this, query: &SharedString, _, cx| {
                        this.query = query.clone();
                        this.list.scroll_to_top();
                        this.arrange();
                        cx.notify();
                    })),
            )
            .child(div().flex_1())
            .children(action.map(|(symbol, label)| {
                Button::new("go", label)
                    .primary()
                    .icon(symbol)
                    .loading(self.busy)
                    .disabled(amount == 0)
                    .on_click(cx.listener(|this, _, window, cx| this.transfer(window, cx)))
            }))
    }

    fn heading(&mut self, group: usize, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some((name, count)) = self.shown.groups.get(group) else { return div().into_any_element() };
        div()
            .h_full()
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(name.clone()))
            .child(div().text_size(text::SMALL).text_color(cx.tokens().fg3).child(count.to_string()))
            .into_any_element()
    }

    fn row(&mut self, at: usize, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let tokens = cx.tokens().clone();
        let lines = self.lines();
        let Some((row, line)) = self.shown.rows.get(at).and_then(|row| Some((*row, lines.get(*row)?))) else {
            return div().into_any_element();
        };
        let entry = &line.entry;
        let choosable = is_choosable(entry);
        let chosen = self.chosen.contains(&entry.id);
        let about = if entry.author.is_empty() { entry.part.clone() } else { format!("{} · {}", entry.part, entry.author) };
        let (about, color) = match &entry.problem {
            Some(problem) => (format!("{about} · {problem}"), tokens.fg3),
            None => (about, tokens.fg3),
        };
        let open = entry.version.clone().map(|version| {
            let links = self.links.clone();
            IconButton::new("open", Lucide::SquareArrowOutUpRight, t!("desktop.ark.transfer.show")).small().on_click(
                move |_, window, cx| {
                    let (target, focus): (Target, _) = Target::of_mod(&version, cx);
                    (links.open)(target, focus, window, cx);
                },
            )
        });
        div()
            .id("row")
            .size_full()
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(12.))
            .rounded(radius::CONTROL)
            .when(choosable, |line| {
                line.cursor_pointer()
                    .hover(|style| style.bg(tokens.hover))
                    .on_click(cx.listener(move |this, _, _, cx| this.choose(&[row], !chosen, cx)))
            })
            .when(self.side != Side::Both, |line| {
                line.child(
                    Checkbox::new("check", chosen)
                        .disabled(!choosable)
                        .on_change(cx.listener(move |this, checked: &bool, _, cx| this.choose(&[row], *checked, cx))),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .when(entry.problem.is_some(), |text| text.opacity(0.6))
                    .child(div().truncate().child(entry.name.clone()))
                    .child(
                        div()
                            .id("about")
                            .truncate()
                            .text_size(text::SMALL)
                            .text_color(color)
                            .child(about.clone())
                            .tooltip(tooltip(about)),
                    ),
            )
            .when(entry.in_use, |line| line.child(Badge::new(t!("desktop.ark.transfer.inUse")).tone(Tone::Success)))
            .child(div().flex_none().text_size(text::SMALL).text_color(tokens.fg3).child(size_text(entry.size)))
            .children(open)
            .into_any_element()
    }

    fn empty(&self) -> EmptyState {
        let searched = !self.query.trim().is_empty();
        let text = match self.side {
            _ if searched => t!("desktop.ark.transfer.nothingFound"),
            Side::Phone => t!("desktop.ark.transfer.nothingThere"),
            Side::Here => t!("desktop.ark.transfer.nothingHere"),
            Side::Both => t!("desktop.ark.transfer.nothingShared"),
        };
        EmptyState::new(if searched { Lucide::Search } else { Lucide::Check }, text)
    }
}

/// Whether a line can be transferred to the other side.
fn is_choosable(entry: &Entry) -> bool {
    entry.side != Side::Both && entry.problem.is_none()
}

fn size_text(bytes: u64) -> String {
    file_size(bytes).unwrap_or_default()
}

/// Runs a transfer and says what became of it, wherever the user is by then. `done` gives the
/// message, a second line, and what failed.
fn carry_out<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
    done: impl FnOnce(T) -> (String, Option<String>, Vec<Failed>) + 'static,
    window: &mut Window,
    cx: &mut Context<TransferPage>,
) {
    window
        .spawn(cx, async move |cx| {
            let result = task::attempt(work).await;
            let _ = cx.update(|window, cx| match result {
                Err(error) if is_canceled(&error) => {}
                Err(error) => Toast::error(&error).show_in(window, cx),
                Ok(result) => {
                    let (text, more, failed) = done(result);
                    let toast = Toast::new(text);
                    let toast = match failed.first() {
                        Some(Failed { name, error }) => toast
                            .detail(t!("desktop.ark.transfer.failed", count = failed.len(), name = name, error = error))
                            .warning()
                            .sticky(),
                        None => more.into_iter().fold(toast.success(), Toast::detail),
                    };
                    toast.show_in(window, cx);
                }
            });
        })
        .detach();
}

impl Render for TransferPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(phone) = &self.phone else {
            let bar = Place::Transfer.bar(None, Vec::new(), &self.links, cx);
            let page = ScrollPage::new("transfer").bar(bar);
            // The phone of before is being asked; the form would only flash up.
            let waiting = self.connecting && self.search.is_none();
            let page = if waiting { page } else { page.child(self.form(cx)) };
            return Place::Transfer.island(page, cx);
        };
        let reading = phone.reading;
        let note = t!("desktop.ark.transfer.phone", name = phone.hello.device, count = phone.hello.mods);
        let tools = vec![
            Button::new("presets", t!("desktop.ark.transfer.presets"))
                .ghost()
                .icon(Lucide::Layers)
                .menu(view_menu(cx, Self::presets_menu))
                .into_any_element(),
            IconButton::new("refresh", Lucide::RefreshCw, t!("common.actions.refresh"))
                .loading(reading)
                .on_click(cx.listener(|this, _, _, cx| this.compare(cx)))
                .into_any_element(),
            IconButton::new("disconnect", Lucide::Unplug, t!("desktop.ark.transfer.disconnect"))
                .on_click(cx.listener(|this, _, window, cx| this.disconnect(window, cx)))
                .into_any_element(),
        ];
        let is_empty = self.shown.rows.is_empty();
        let is_known = phone.lines.is_some();
        let bar = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(Place::Transfer.bar(Some(note.into()), tools, &self.links, cx))
            .child(self.filters(cx))
            .children(self.error.clone().map(|error| {
                Notice::new(Tone::Danger, error).action(
                    Button::new("again", t!("common.actions.retry"))
                        .small()
                        .on_click(cx.listener(|this, _, _, cx| this.compare(cx))),
                )
            }));
        let page = ScrollPage::new("transfer").bar(bar);
        let page = if !is_known {
            // After a failure only the notice in the bar is left.
            let rows = if reading { 8 } else { 0 };
            page.children((0..rows).map(|_| div().w_full().h(ROW).mb(px(2.)).rounded(radius::CONTROL).bg(cx.tokens().placeholder())))
        } else if is_empty {
            page.child(div().w_full().pt(px(60.)).child(self.empty()))
        } else {
            let (list, count) = (self.list.clone(), self.shown.rows.len());
            let groups: Vec<usize> = self.shown.groups.iter().map(|(_, count)| *count).collect();
            let (row, heading) = (cx.processor(Self::row), cx.processor(Self::heading));
            let (lines, shown) = (self.lines(), self.shown.clone());
            page.body(move |insets, _, _| {
                VirtualList::new("lines", &list, count, row)
                    .item_height(ROW)
                    .top(insets.top)
                    .sections(groups, HEADING, heading)
                    .key(move |at, _, _| shown.rows.get(at).and_then(|row| lines.get(*row)).map(|line| line.entry.id.clone()))
            })
        };
        Place::Transfer.island(page, cx)
    }
}
