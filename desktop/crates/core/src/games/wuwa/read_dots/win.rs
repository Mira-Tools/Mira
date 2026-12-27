use super::vision::{Frame, Page, Point, Screen, Target};
use crate::prelude::*;
use std::{
    ptr::null_mut,
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

fn down(key: u16) -> bool {
    unsafe { GetAsyncKeyState(key as i32) < 0 }
}

fn bounds(hwnd: HWND) -> Result<(i32, i32, i32, i32)> {
    unsafe {
        let mut r = RECT::default();
        let mut p = POINT::default();
        if GetClientRect(hwnd, &mut r) == 0 || ClientToScreen(hwnd, &mut p) == 0 {
            return Err(Error::msg(t!("desktop.overlay.readDots.bounds")));
        }
        Ok((p.x, p.y, r.right, r.bottom))
    }
}

pub struct Game {
    cancel: CancelToken,
    hwnd: HWND,
    rect: (i32, i32, i32, i32),
    desktop: HDC,
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    pixels: *const u32,
}

impl Drop for Game {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
            ReleaseDC(null_mut(), self.desktop);
        }
    }
}

fn send(events: &[INPUT]) -> Result<()> {
    if unsafe { SendInput(events.len() as u32, events.as_ptr(), size_of::<INPUT>() as i32) } != events.len() as u32 {
        return Err(Error::msg(t!("desktop.overlay.readDots.input")));
    }
    Ok(())
}

fn mouse(flags: u32, data: i32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dwFlags: flags,
                mouseData: data as u32,
                ..Default::default()
            },
        },
    }
}

impl Game {
    pub fn foreground(cancel: CancelToken, client: &Path) -> Result<Self> {
        unsafe {
            let hwnd = GetForegroundWindow();
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if !crate::system::windows::process_file(pid).is_some_and(|p| paths::same(&p, client)) {
                return Err(Error::msg(t!("desktop.overlay.readDots.game")));
            }
            let rect = bounds(hwnd)?;
            let (_, _, w, h) = rect;
            if h < 720 || (w * 9 - h * 16).abs() > h / 8 {
                return Err(Error::msg(t!("desktop.overlay.readDots.ratio")));
            }
            let desktop = GetDC(null_mut());
            if desktop.is_null() {
                return Err(Error::msg(t!("desktop.overlay.readDots.desktop")));
            }
            let dc = CreateCompatibleDC(desktop);
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = null_mut();
            let bitmap = CreateDIBSection(desktop, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if dc.is_null() || bitmap.is_null() || bits.is_null() {
                DeleteObject(bitmap);
                DeleteDC(dc);
                ReleaseDC(null_mut(), desktop);
                return Err(Error::msg(t!("desktop.overlay.readDots.buffer")));
            }
            let old = SelectObject(dc, bitmap);
            if old.is_null() {
                DeleteObject(bitmap);
                DeleteDC(dc);
                ReleaseDC(null_mut(), desktop);
                return Err(Error::msg(t!("desktop.overlay.readDots.capture")));
            }
            Ok(Self {
                cancel,
                hwnd,
                rect,
                desktop,
                dc,
                bitmap,
                old,
                pixels: bits.cast(),
            })
        }
    }

    fn guard(&self) -> Result<()> {
        if self.cancel.is_canceled() || down(VK_LBUTTON) || down(VK_RBUTTON) {
            return Err(Error::msg(t!("desktop.overlay.readDots.stopped")));
        }
        if unsafe { GetForegroundWindow() } != self.hwnd || bounds(self.hwnd)? != self.rect {
            return Err(Error::msg(t!("desktop.overlay.readDots.focus")));
        }
        Ok(())
    }

    fn move_to(&self, pos: Point) -> Result<Point> {
        use super::browse::Input;
        self.guard()?;
        let (x, y, w, h) = self.rect;
        let (x, y) = (x + pos.0 * w / 3840, y + pos.1 * h / 2160);
        if unsafe { SetCursorPos(x, y) } == 0 {
            return Err(Error::msg(t!("desktop.overlay.readDots.cursor")));
        }
        self.delay(95)?;
        Ok((x, y))
    }

    fn check_pointer(&self, (x, y): Point) -> Result<()> {
        self.guard()?;
        unsafe {
            let mut p = POINT::default();
            if GetCursorPos(&mut p) == 0
                || (p.x - x).abs() > 6
                || (p.y - y).abs() > 6
                || GetAncestor(WindowFromPoint(p), GA_ROOT) != self.hwnd
            {
                return Err(Error::msg(t!("desktop.overlay.readDots.covered")));
            }
        }
        Ok(())
    }
}

impl super::browse::Input for Game {
    fn delay(&self, ms: u64) -> Result<()> {
        let end = Instant::now() + Duration::from_millis(ms);
        loop {
            self.guard()?;
            if Instant::now() >= end {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(16));
        }
    }

    fn screen(&self) -> Result<Screen> {
        self.guard()?;
        let (x, y, w, h) = self.rect;
        unsafe {
            if BitBlt(self.dc, 0, 0, w, h, self.desktop, x, y, SRCCOPY) == 0 || GdiFlush() == 0 {
                return Err(Error::msg(t!("desktop.overlay.readDots.screen")));
            }
            let data = std::slice::from_raw_parts(self.pixels, (w * h) as usize);
            Ok(Frame { w, h, data }.scan())
        }
    }

    fn click(&self, page: Page, t: Target) -> Result<()> {
        // The shop enlarges a hovered card. Re-detect the diamond in the new
        // frame and require the same page and item before sending one click.
        let point = self.move_to(t.click)?;
        let check = self.screen()?;
        if check.page != page || !check.targets.iter().any(|v| v.same(t)) {
            return Err(Error::msg(t!("desktop.overlay.readDots.moved")));
        }
        self.check_pointer(point)?;
        send(&[mouse(MOUSEEVENTF_LEFTDOWN, 0), mouse(MOUSEEVENTF_LEFTUP, 0)])
    }

    fn wheel(&self, page: Page, delta: i32) -> Result<()> {
        let point = self.move_to((1780, 1150))?;
        if self.screen()?.page != page {
            return Err(Error::msg(t!("desktop.overlay.readDots.changed")));
        }
        self.check_pointer(point)?;
        send(&[mouse(MOUSEEVENTF_WHEEL, delta * 120)])
    }

    fn back(&self) -> Result<()> {
        self.guard()?;
        let key = |flags| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_ESCAPE,
                    wScan: 1,
                    dwFlags: flags,
                    ..Default::default()
                },
            },
        };
        send(&[key(0), key(KEYEVENTF_KEYUP)])?;
        thread::sleep(Duration::from_millis(65));
        Ok(())
    }
}
