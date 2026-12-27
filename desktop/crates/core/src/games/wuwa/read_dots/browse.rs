use super::vision::{Kind, Page, Screen, Target};
use crate::prelude::*;

pub trait Input {
    fn screen(&self) -> Result<Screen>;
    fn delay(&self, ms: u64) -> Result<()>;
    fn click(&self, page: Page, t: Target) -> Result<()>;
    fn wheel(&self, page: Page, delta: i32) -> Result<()>;
    fn back(&self) -> Result<()>;
}

fn wait_for(game: &impl Input, expected: Page) -> Result<Screen> {
    for _ in 0..25 {
        game.delay(125)?;
        let s = game.screen()?;
        if s.page == expected {
            game.delay(180)?;
            let check = game.screen()?;
            if check.page == expected {
                return Ok(check);
            }
        }
    }
    Err(Error::msg(t!("desktop.overlay.readDots.back")))
}

#[derive(Default)]
struct Visit {
    // A tab belongs to its sidebar category. A card's position only identifies
    // it until the next scroll. Always obtain new coordinates before clicking.
    sides: Vec<i32>,
    tabs: Vec<Target>,
    stalled: Vec<Target>,
    tried_next: bool,
    started: bool,
    no_scroll: bool,
    scrolls: usize,
}

impl Visit {
    fn entry(&self, s: &Screen) -> Option<Target> {
        s.targets
            .iter()
            .copied()
            .find(|t| matches!(t.kind, Kind::Product | Kind::Article) && !self.stalled.iter().any(|a| a.same(*t)))
    }

    fn navigation(&self, s: &Screen) -> Option<Target> {
        s.targets
            .iter()
            .copied()
            .filter(|t| match t.kind {
                Kind::Side(i) => Some(i) != s.selected && !self.sides.contains(&i),
                Kind::Tab => !self.tabs.iter().any(|a| a.same(*t)),
                Kind::Next => !self.tried_next,
                _ => false,
            })
            .min_by_key(|t| match t.kind {
                Kind::Tab => 0,
                Kind::Next => 1,
                Kind::Side(2) => 2,
                Kind::Side(0) => 4,
                _ => 3,
            })
    }

    fn switched(&mut self, t: Target) {
        match t.kind {
            Kind::Side(i) => {
                self.sides.push(i);
                self.tabs.clear();
            }
            Kind::Tab => self.tabs.push(t),
            Kind::Next => {
                self.tried_next = true;
                self.tabs.clear();
            }
            _ => {}
        }
        self.stalled.clear();
        self.no_scroll = false;
        self.scrolls = 0;
        self.started = false;
    }
}

#[derive(Default)]
pub struct Run {
    pub opened: usize,
    pub left: usize,
    actions: usize,
}

impl Run {
    pub fn start(&mut self, game: &impl Input) -> Result<()> {
        let mut s = game.screen()?;
        match s.page {
            Page::Shop | Page::Notices => self.list(game, s),
            Page::Menu => {
                for (kind, page) in [(Kind::EnterShop, Page::Shop), (Kind::EnterNotices, Page::Notices)] {
                    if let Some(t) = s.targets.iter().copied().find(|t| t.kind == kind) {
                        game.click(Page::Menu, t)?;
                        game.delay(450)?;
                        let list = wait_for(game, page)?;
                        self.list(game, list)?;
                        if game.screen()?.page != page {
                            return Err(Error::msg(t!("desktop.overlay.readDots.changed")));
                        }
                        game.back()?;
                        game.delay(425)?;
                        s = wait_for(game, Page::Menu)?;
                    }
                }
                self.left = s.targets.len();
                Ok(())
            }
            Page::Details => Err(Error::msg(t!("desktop.overlay.readDots.details"))),
            Page::Unknown => Err(Error::msg(t!("desktop.overlay.readDots.game"))),
        }
    }

    fn list(&mut self, game: &impl Input, mut s: Screen) -> Result<()> {
        let page = s.page;
        let mut visit = Visit::default();
        if let Some(i) = s.selected {
            visit.sides.push(i);
        }
        loop {
            if s.page != page {
                return Err(Error::msg(t!("desktop.overlay.readDots.changed")));
            }
            if self.actions >= 180 {
                return Err(Error::msg(t!("desktop.overlay.readDots.limit")));
            }
            self.actions += 1;
            if !visit.started {
                // A menu may reopen at the last scroll position.
                visit.started = true;
                for _ in 0..8 {
                    let Some((top, _)) = s.scroll else { break };
                    if top < 490 {
                        break;
                    }
                    game.wheel(page, 6)?;
                    game.delay(510)?;
                    s = game.screen()?;
                    if s.page != page {
                        return Err(Error::msg(t!("desktop.overlay.readDots.changed")));
                    }
                    if s.scroll.is_none_or(|(new, _)| new >= top - 10) {
                        break;
                    }
                }
            }
            if let Some(t) = visit.entry(&s) {
                game.click(page, t)?;
                let (next, opened) = return_from_item(game, page, t)?;
                if opened {
                    self.opened += 1;
                }
                if next.targets.iter().any(|a| a.same(t)) {
                    visit.stalled.push(t);
                }
                s = next;
                continue;
            }
            if let Some((top, bottom)) = s.scroll {
                let end = if page == Page::Shop { 1998 } else { 1910 };
                if !visit.no_scroll && bottom < end - 24 && visit.scrolls < 28 {
                    game.wheel(page, -3)?;
                    game.delay(490)?;
                    let next = game.screen()?;
                    visit.no_scroll = next
                        .scroll
                        .is_none_or(|(a, b)| (top - a).abs() < 10 && (bottom - b).abs() < 10);
                    if !visit.no_scroll {
                        visit.stalled.clear();
                    }
                    visit.scrolls += 1;
                    s = next;
                    continue;
                }
            }
            if let Some(t) = visit.navigation(&s) {
                game.click(page, t)?;
                visit.switched(t);
                game.delay(535)?;
                s = wait_for(game, page)?;
                continue;
            }
            // Check once after the transition before leaving. A late-loading
            // target still goes through the normal hover and page checks.
            game.delay(325)?;
            let final_screen = game.screen()?;
            if final_screen.page != page {
                return Err(Error::msg(t!("desktop.overlay.readDots.changed")));
            }
            if visit.entry(&final_screen).is_some() || visit.navigation(&final_screen).is_some() {
                s = final_screen;
                continue;
            }
            self.left = final_screen.targets.len();
            return Ok(());
        }
    }
}

fn return_from_item(game: &impl Input, page: Page, target: Target) -> Result<(Screen, bool)> {
    // Viewing the sheet already registers the read. The only action sent to a
    // sheet is Escape. Never click a confirm, claim, recharge or payment button.
    for tick in 1..=29 {
        game.delay(95)?;
        let next = game.screen()?;
        if next.page == Page::Details && page == Page::Shop {
            game.back()?;
            return Ok((wait_for(game, page)?, true));
        }
        if next.page == page {
            let remains = next.targets.iter().any(|a| a.same(target));
            if tick >= 6 && !remains {
                return Ok((next, true));
            }
            if tick >= 14 {
                return Ok((next, false));
            }
        } else if next.page == Page::Unknown && tick >= 10 {
            // A notice article or a different full-screen preview. Only go
            // back once after our own click, then require the original page.
            game.back()?;
            return Ok((wait_for(game, page)?, true));
        }
    }
    Err(Error::msg(t!("desktop.overlay.readDots.return")))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn visit_contents_before_changing_sections() {
        let target = |kind, x| Target {
            kind,
            dot: (x, 400),
            click: (x - 80, 440),
        };
        let item = target(Kind::Product, 1000);
        let side = target(Kind::Side(3), 100);
        let tab = target(Kind::Tab, 1100);
        let s = Screen {
            page: Page::Shop,
            targets: vec![side, tab, item, target(Kind::Side(2), 100)],
            selected: Some(2),
            scroll: None,
        };
        let mut v = Visit::default();
        assert!(v.entry(&s).unwrap().same(item));
        v.stalled.push(item);
        assert!(v.entry(&s).is_none());
        assert!(v.navigation(&s).unwrap().same(tab));
        v.switched(tab);
        assert!(v.navigation(&s).unwrap().same(side));
    }
}
