use super::{
    browse::{Input, Run},
    vision::{Frame, Kind, Page, Screen, Target},
};
use crate::error::Result;
use std::cell::Cell;

#[test]
#[ignore = "WW_SHOTS supplies the eight local image paths, never embedded in the executable"]
fn captured_screens() {
    let dir = std::env::var("WW_SHOTS").unwrap();
    let tests = [
        (97, 106, Page::Shop, 12),
        (530, 140, Page::Notices, 8),
        (2100, 177, Page::Unknown, 0),
        (1631, 29, Page::Menu, 2),
        (0, 0, Page::Notices, 6),
        (0, 0, Page::Shop, 7),
        (0, 0, Page::Details, 0),
        // Old filter also covered the purple bottom-right tile in this frame.
        (0, 0, Page::Shop, 5),
    ];
    let mut failures = 0;
    let mut screens = vec![];
    assert_eq!(dir.split('|').count(), tests.len());
    for (i, (path, (x, y, page, count))) in dir.split('|').zip(tests).enumerate() {
        let sample = image::open(path).unwrap().into_rgb8();
        let mut frame = vec![0; 3840 * 2160];
        for (u, v, c) in sample.enumerate_pixels() {
            frame[(v as usize + y) * 3840 + u as usize + x] = u32::from_be_bytes([0, c[0], c[1], c[2]]);
        }
        let view = Frame {
            w: 3840,
            h: 2160,
            data: &frame,
        }
        .scan();
        if view.page != page || view.targets.len() != count {
            failures += 1;
        }
        if page == Page::Menu {
            assert!(
                view.targets
                    .iter()
                    .all(|t| matches!(t.kind, Kind::EnterShop | Kind::EnterNotices))
            );
        }
        if i == 7 {
            assert!(
                !view
                    .targets
                    .iter()
                    .any(|t| (t.dot.0 - 2134).abs() < 40 && (t.dot.1 - 920).abs() < 40)
            );
        }
        screens.push(view);
    }
    assert_eq!(failures, 0);
    // Replay the real UI states without a live desktop or any system input.
    // Keep the single card the user opened, then proceed to the next card.
    let mut first = screens[5].clone();
    first.targets.retain(|t| t.dot.0 < 2300 && (t.dot.1 - 920).abs() < 30);
    first.scroll = None;
    assert_eq!(first.targets.len(), 1);
    let mut second = screens[7].clone();
    second.targets.truncate(1);
    second.scroll = None;
    let mut clear = second.clone();
    clear.targets.clear();
    let mut menu = screens[3].clone();
    menu.targets.remove(0);
    let mut notice = screens[4].clone();
    notice.targets.retain(|t| t.kind == Kind::Article);
    notice.targets.truncate(1);
    notice.scroll = None;
    let mut read = notice.clone();
    read.targets.clear();
    let mut done = menu.clone();
    done.targets.clear();
    let replay = Replay {
        screens: vec![
            screens[3].clone(),
            first,
            screens[6].clone(),
            second,
            screens[6].clone(),
            clear,
            menu,
            notice,
            read,
            done,
        ],
        at: Cell::new(0),
    };
    let mut run = Run::default();
    run.start(&replay).unwrap();
    assert_eq!((replay.at.get(), run.opened, run.left), (9, 3, 0));
}

struct Replay {
    screens: Vec<Screen>,
    at: Cell<usize>,
}
impl Input for Replay {
    fn delay(&self, _: u64) -> Result<()> {
        Ok(())
    }
    fn screen(&self) -> Result<Screen> {
        Ok(self.screens[self.at.get()].clone())
    }
    fn click(&self, page: Page, t: Target) -> Result<()> {
        let i = self.at.get();
        assert_eq!(page, self.screens[i].page);
        let expected = match i {
            0 => Kind::EnterShop,
            1 | 3 => Kind::Product,
            6 => Kind::EnterNotices,
            7 => Kind::Article,
            _ => panic!("Unexpected click on {page:?}"),
        };
        assert_eq!(t.kind, expected);
        self.at.set(i + 1);
        Ok(())
    }
    fn back(&self) -> Result<()> {
        let i = self.at.get();
        assert!(matches!(i, 2 | 4 | 5 | 8));
        self.at.set(i + 1);
        Ok(())
    }
    fn wheel(&self, _: Page, _: i32) -> Result<()> {
        panic!("No scroll in replay")
    }
}
