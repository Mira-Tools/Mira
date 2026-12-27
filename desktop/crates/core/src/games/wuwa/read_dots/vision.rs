//! Coordinates below are in 3840 x 2160 UI units. Detection reads BGRX in memory.
pub type Point = (i32, i32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Menu,
    Shop,
    Notices,
    Details,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    EnterShop,
    EnterNotices,
    Side(i32),
    Tab,
    Next,
    Product,
    Article,
}

#[derive(Debug, Clone, Copy)]
pub struct Target {
    pub kind: Kind,
    pub dot: Point,
    pub click: Point,
}
impl Target {
    pub fn same(self, other: Self) -> bool {
        self.kind == other.kind && (self.dot.0 - other.dot.0).abs() <= 42 && (self.dot.1 - other.dot.1).abs() <= 32
    }
}

#[derive(Debug, Clone)]
pub struct Screen {
    pub page: Page,
    pub targets: Vec<Target>,
    pub selected: Option<i32>,
    pub scroll: Option<(i32, i32)>,
}

pub struct Frame<'a> {
    pub w: i32,
    pub h: i32,
    pub data: &'a [u32],
}

impl Frame<'_> {
    #[inline]
    fn rgb(&self, x: i32, y: i32) -> (i32, i32, i32) {
        if !(0..3840).contains(&x) || !(0..2160).contains(&y) {
            return (0, 0, 0);
        }
        let x = x * self.w / 3840;
        let y = y * self.h / 2160;
        let v = self.data[(y * self.w + x) as usize];
        (((v >> 16) & 255) as i32, ((v >> 8) & 255) as i32, (v & 255) as i32)
    }
    fn light(&self, x: i32, y: i32) -> i32 {
        let (r, g, b) = self.rgb(x, y);
        (r + 2 * g + b) / 4
    }
    fn bright(&self, x: i32, y: i32) -> bool {
        self.light(x, y) > 177
    }
    fn red(&self, x: i32, y: i32) -> bool {
        let (r, g, b) = self.rgb(x, y);
        r > 173 && g < 126 && r - g >= 93 && r - b > 62 && b >= g - 28 && b <= g + 154
    }
    fn center(&self, mut x: i32, mut y: i32) -> Option<Point> {
        let span = |x: i32, y: i32, dx: i32, dy: i32| {
            let mut a = 0;
            let mut b = 0;
            while a < 42 && self.red(x - dx * (a + 1), y - dy * (a + 1)) {
                a += 1;
            }
            while b < 42 && self.red(x + dx * (b + 1), y + dy * (b + 1)) {
                b += 1;
            }
            (b - a, a + b + 1)
        };
        let (shift, w) = span(x, y, 1, 0);
        if !(9..=41).contains(&w) {
            return None;
        }
        x += shift / 2;
        let (shift, h) = span(x, y, 0, 1);
        if !(18..=41).contains(&h) {
            return None;
        }
        y += shift / 2;
        let (shift, w) = span(x, y, 1, 0);
        if !(18..=41).contains(&w) || (w - h).abs() > 7 {
            return None;
        }
        x += shift / 2;
        let mut rim = 0;
        for (dx, dy) in [(1, 1), (-1, 1), (1, -1), (-1, -1)] {
            if !self.red(x + dx * 4, y + dy * 4) || self.red(x + dx * (w * 2 / 5 + 1), y + dy * (w * 2 / 5 + 1)) {
                return None;
            }
            if (7..=15).any(|s| {
                let (r, g, b) = self.rgb(x + dx * s, y + dy * s);
                r.min(g).min(b) > 167 && r.max(g).max(b) - r.min(g).min(b) < 60
            }) {
                rim += 1
            }
        }
        (rim >= 3).then_some((x, y))
    }
    fn dots(&self, x0: i32, y0: i32, x1: i32, y1: i32) -> Vec<Point> {
        let mut out: Vec<Point> = vec![];
        for y in (y0..y1).step_by(6) {
            for x in (x0..x1).step_by(6) {
                if !self.red(x, y) || out.iter().any(|&(a, b)| (a - x).abs() < 25 && (b - y).abs() < 25) {
                    continue;
                }
                if let Some(p) = self.center(x, y) {
                    out.push(p);
                }
            }
        }
        out
    }
    fn cross(&self, x: i32, y: i32, white: bool) -> bool {
        let mid = self.light(x, y);
        let strong = [(-13, -13), (-13, 13), (13, -13), (13, 13)]
            .into_iter()
            .filter(|(u, v)| {
                let c = self.light(x + u, y + v);
                if white {
                    c > 185 && c - mid > 62
                } else {
                    c < 155 && mid - c > 62
                }
            })
            .count();
        strong >= 3
    }
    fn page(&self) -> Page {
        use Page::*;
        // Only this exact two-button detail sheet is eligible for automatic Esc.
        if self.cross(3084, 423, false)
            && [(706, 500), (3100, 500), (1960, 1500), (1530, 1670)]
                .iter()
                .all(|&(x, y)| self.bright(x, y))
            && self.light(935, 1560) < 145
            && self.light(2440, 1560) < 145
        {
            return Details;
        }
        if self.cross(3157, 268, false)
            && [(598, 235), (2740, 358), (667, 1170), (3245, 1260)]
                .iter()
                .all(|&(x, y)| self.bright(x, y))
        {
            return Notices;
        }
        if !self.cross(3618, 127, true) {
            return Unknown;
        }
        if [2160, 2469, 2738, 3008, 3278, 3548]
            .iter()
            .filter(|&&x| {
                (2026..2116)
                    .step_by(5)
                    .any(|y| (-44..45).step_by(6).any(|dx| self.bright(x + dx, y)))
            })
            .count()
            >= 5
            && self.bright(3005, 2047)
            && self.bright(3043, 2060)
            && self.light(3024, 2080) < 145
            && self.light(3065, 2075) < 145
        {
            return Menu;
        }
        let rows = (0..6)
            .filter(|i| {
                let y = 345 + 270 * i;
                let gap = self.light(140, y - 107);
                (101..206).step_by(9).any(|x| {
                    (y - 42..y + 43)
                        .step_by(9)
                        .any(|b| self.light(x, b) > gap + 48 && self.light(x, b) > 163)
                })
            })
            .count();
        if rows >= 4
            && (108..415)
                .step_by(8)
                .filter(|&x| (100..182).step_by(6).any(|y| self.bright(x, y)))
                .count()
                > 12
        {
            Shop
        } else {
            Unknown
        }
    }
    fn scrollbar(&self, page: Page) -> Option<(i32, i32)> {
        let (x, start, end) = if page == Page::Shop {
            (3679, 421, 2005)
        } else {
            (3146, 442, 1917)
        };
        let mut best = (0, 0);
        let mut top = None;
        for y in (start..end).step_by(4) {
            let c = self.light(x, y);
            let l = self.light(x - 17, y);
            let r = self.light(x + 17, y);
            let active = if page == Page::Shop {
                c > 190 && c - l.min(r) > 38
            } else {
                c < 70 && l > 160 && r > 160
            };
            if active {
                let a = *top.get_or_insert(y);
                if y - a > best.1 - best.0 {
                    best = (a, y)
                }
            } else {
                top = None
            }
        }
        (best.1 - best.0 > 50).then_some(best)
    }
    pub fn scan(&self) -> Screen {
        let page = self.page();
        let mut targets = vec![];
        let mut selected = None;
        let mut push = |kind, dot, click| targets.push(Target { kind, dot, click });
        use Kind::*;
        match page {
            Page::Menu => {
                // The cart has two light wheels with a dark gap between them.
                for (x, y) in self.dots(1960, 250, 3500, 375) {
                    if [(-180, 155), (-97, 155), (-140, 124), (-139, 76)]
                        .iter()
                        .all(|&(u, v)| self.bright(x + u, y + v))
                        && !self.bright(x - 137, y + 155)
                    {
                        push(EnterShop, (x, y), (x - 125, y + 100));
                    }
                }
                for p in self.dots(3040, 1992, 3102, 2056) {
                    push(EnterNotices, p, (3007, 2069));
                }
            }
            Page::Shop => {
                for i in 0..6 {
                    let y = 345 + i * 270;
                    if [-75, 0, 75].iter().all(|dy| {
                        self.light(624, y + dy) > 202 && self.light(624, y + dy) > self.light(640, y + dy) + 32
                    }) {
                        selected = Some(i);
                        break;
                    }
                }
                for (x, y) in self.dots(80, 250, 163, 1780) {
                    let row = (y - 296 + 135) / 270;
                    if (0..6).contains(&row) && (y - 296 - row * 270).abs() < 40 {
                        push(Side(row), (x, y), (282, 345 + row * 270));
                    }
                }
                for (x, y) in self.dots(750, 238, 3660, 345) {
                    push(Tab, (x, y), (x - 125, y + 50));
                }
                for (x, y) in self.dots(785, 406, 3650, 1940) {
                    // Stay just inside the top edge of the card and away from
                    // the footer, price ribbons, recharge icon and action buttons.
                    if y < 1928 && !((2300..=3150).contains(&x) && (1430..=1640).contains(&y)) {
                        push(Product, (x, y), (x - 85, y + 42));
                    }
                }
            }
            Page::Notices => {
                for (x, y) in self.dots(740, 166, 2950, 250) {
                    if (x - 2414).abs() < 32 {
                        push(Next, (x, y), (2354, 268));
                    } else if (800..=2980).contains(&x) {
                        push(Tab, (x, y), (x - 166, 264));
                    }
                }
                for (x, y) in self.dots(2860, 441, 3040, 1870) {
                    push(Article, (x, y), (x - 105, y + 35));
                }
            }
            _ => {}
        }
        Screen {
            page,
            targets,
            selected,
            scroll: if matches!(page, Page::Shop | Page::Notices) {
                self.scrollbar(page)
            } else {
                None
            },
        }
    }
}
