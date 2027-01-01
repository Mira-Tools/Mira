//! The pools every page of a window sees, and what adds versions to them.

use std::{collections::HashMap, rc::Rc};

use qaqr_core::{
    api::{
        arknights::ModName,
        arknights_sets::{self as api, Addition, POOLS_CHANGED, Pool},
    },
    error::Result,
    games::arknights::layout::version_label,
    task,
};
use qaqr_ui::prelude::*;

use crate::actions::{quietly, say_reload};

/// The pools of the library with the names of their parts.
#[derive(Default)]
pub struct Pools {
    all: Option<Rc<Vec<Pool>>>,
    parts: Rc<HashMap<String, String>>,
    reading: Option<Task<()>>,
    /// A pool that takes its next entry, or all of them.
    turning: Option<Option<String>>,
}

struct Shared(Entity<Pools>);

impl Global for Shared {}

impl Pools {
    pub fn global(cx: &mut App) -> Entity<Self> {
        if let Some(shared) = cx.try_global::<Shared>() {
            return shared.0.clone();
        }
        let pools = cx.new(|cx: &mut Context<Self>| {
            cx.spawn(async |this, cx| {
                let mut changes = POOLS_CHANGED.stream();
                while changes.latest().await.is_some() {
                    if this.update(cx, |this, cx| this.read_again(cx)).is_err() {
                        break;
                    }
                }
            })
            .detach();
            let mut this = Self::default();
            this.read_again(cx);
            this
        });
        cx.set_global(Shared(pools.clone()));
        pools
    }

    fn read_again(&mut self, cx: &mut Context<Self>) {
        self.reading = Some(cx.spawn(async |this, cx| {
            let found = task::attempt(|| {
                let pools = api::arknights_pools();
                let mut keys: Vec<String> = pools.iter().flat_map(|pool| &pool.parts).cloned().collect();
                keys.sort();
                keys.dedup();
                let names = api::arknights_part_names(&keys);
                Ok((pools, keys.into_iter().zip(names).collect::<HashMap<_, _>>()))
            });
            let found = found.await;
            let _ = this.update(cx, |this, cx| {
                if let Ok((pools, parts)) = found {
                    (this.all, this.parts) = (Some(Rc::new(pools)), Rc::new(parts));
                }
                cx.notify();
            });
        }));
    }

    /// Nothing until they were read.
    pub fn all(&self) -> Option<&Rc<Vec<Pool>>> {
        self.all.as_ref()
    }

    /// What a pool is about, in words.
    pub fn about(&self, pool: &Pool) -> String {
        let names: Vec<_> = pool.parts.iter().map(|key| self.parts.get(key).map_or(key.as_str(), String::as_str)).collect();
        names.join(&t!("common.listSeparator"))
    }

    /// Whether this pool, or with `None` every pool, takes its next entry now.
    pub fn is_turning(&self, id: Option<&str>) -> bool {
        self.turning.as_ref().is_some_and(|turning| turning.as_deref() == id)
    }

    pub fn is_busy(&self) -> bool {
        self.turning.is_some()
    }
}

/// Changes pools and says what went wrong.
pub fn change(work: impl FnOnce() -> Result<()> + Send + 'static, window: &mut Window, cx: &mut App) {
    quietly(work, window, cx);
}

/// Gives a pool its next entry, or every pool that is on.
pub fn turn(id: Option<String>, window: &mut Window, cx: &mut App) {
    let pools = Pools::global(cx);
    if pools.read(cx).is_busy() {
        return;
    }
    pools.update(cx, |pools, cx| {
        pools.turning = Some(id.clone());
        cx.notify();
    });
    window
        .spawn(cx, async move |cx| {
            let done = task::attempt(move || api::arknights_next_turn(id.as_deref())).await;
            let _ = cx.update(|window, cx| {
                pools.update(cx, |pools, cx| {
                    pools.turning = None;
                    cx.notify();
                });
                match done {
                    Ok(done) => {
                        let now = |versions: &[ModName]| match versions.first() {
                            Some(first) => version_label(&first.mod_name).to_owned(),
                            None => t!("arknights.parts.gameVersion"),
                        };
                        let text = match &done.turns[..] {
                            [only] => t!("desktop.ark.rotation.turned", pool = only.pool, name = now(&only.versions)),
                            several => t!("desktop.ark.rotation.turnedAll", count = several.len()),
                        };
                        let toast = Toast::new(text).key("rotation");
                        let left_out = done.left_out.iter().map(|other| {
                            let name = other.version.mod_name.replace('›', " · ");
                            t!("desktop.ark.sets.leftOutLine", name = name, reason = other.reason)
                        });
                        let reload = done.reload_error.iter().map(|error| t!("arknights.reloadToggleFailed", error = error));
                        let problems: Vec<_> = reload.chain(left_out).take(4).collect();
                        if problems.is_empty() { toast.success() } else { toast.warning().detail(problems.join("\n")) }
                            .show_in(window, cx);
                        say_reload(&done.reload, window, cx);
                    }
                    Err(error) => Toast::error(&error).show_in(window, cx),
                }
            });
        })
        .detach();
}

/// Lets a version take turns. When its package has versions for other parts of the operator the
/// user is asked whether they move together.
fn add(owner: ModName, part: String, pool: Option<String>, window: &mut Window, cx: &mut App) {
    window
        .spawn(cx, async move |cx| {
            let version = owner.clone();
            let others = task::attempt(move || api::arknights_companions(&version)).await.unwrap_or_default();
            let mut together = false;
            if !others.is_empty() {
                let names = others.iter().map(|other| other.mod_name.replace('›', " · ")).take(8);
                let lines: Vec<_> = names.collect();
                let asked = cx.update(|window, cx| {
                    Question::new(t!("desktop.ark.rotation.together", count = others.len()))
                        .detail(t!("desktop.ark.rotation.togetherDetail"))
                        .lines(lines)
                        .icon(Lucide::Shuffle, Tone::Accent)
                        .button(t!("desktop.ark.rotation.alone"))
                        .action(t!("desktop.ark.rotation.all"))
                        .ask(window, cx)
                })?;
                match asked.await.button {
                    0 => return anyhow::Ok(()),
                    button => together = button == 2,
                }
            }
            let addition = Addition { pool, version: owner, part, together };
            let added = task::attempt(move || api::arknights_add_to_pool(&addition)).await;
            cx.update(|window, cx| said(added, window, cx))
        })
        .detach();
}

fn said(added: Result<Pool>, window: &mut Window, cx: &mut App) {
    match added {
        Ok(pool) => Toast::new(t!("desktop.ark.rotation.added", pool = pool.name)).success().show_in(window, cx),
        Err(error) => Toast::error(&error).show_in(window, cx),
    }
}

/// 「加入轮换」 for the menu of a version: the pools of its part, and a new one.
pub fn add_menu(owner: ModName, part_key: String, cx: &mut App) -> MenuItem {
    let pools = Pools::global(cx);
    MenuItem::new(t!("desktop.ark.rotation.add")).icon(Lucide::Shuffle).submenu(move |_, cx| {
        let known = pools.read(cx).all().cloned().unwrap_or_default();
        let own = known.iter().filter(|pool| pool.parts.contains(&part_key)).map(|pool| {
            let is_in = pool.entries.iter().any(|entry| entry.versions.contains(&owner));
            let (owner, part, pool) = (owner.clone(), part_key.clone(), pool.clone());
            MenuItem::choice(pool.name.clone(), is_in).on_click(move |_, window, cx| {
                if is_in {
                    let mut pool = pool.clone();
                    pool.entries.retain(|entry| !entry.versions.contains(&owner));
                    change(move || api::arknights_save_pool(pool).map(drop), window, cx);
                } else {
                    add(owner.clone(), part.clone(), Some(pool.id.clone()), window, cx);
                }
            })
        });
        let (owner, part, whole) = (owner.clone(), part_key.clone(), part_key.clone());
        let new = MenuItem::new(t!("desktop.ark.rotation.new"))
            .icon(Lucide::Plus)
            .on_click(move |_, window, cx| add(owner.clone(), part.clone(), None, window, cx));
        Menu::new().items(own).separator().item(new).item(part_item(whole, t!("desktop.ark.rotation.wholePart")))
    })
}

/// A new pool with every version of a part, for a menu about the part.
pub fn part_item(part_key: String, label: String) -> MenuItem {
    MenuItem::new(label).icon(Lucide::Shuffle).on_click(move |_, window, cx| {
        let part = part_key.clone();
        window
            .spawn(cx, async move |cx| {
                let added = task::attempt(move || api::arknights_pool_of_part(&part)).await;
                let _ = cx.update(|window, cx| said(added, window, cx));
            })
            .detach();
    })
}
