//! A picture of the running game, for the cover of a Mod: without the game's interface where SPF can hide that, and with
//! the in-game window out of the way.

use std::{
    ptr::null_mut,
    time::{Duration, Instant},
};

use image::{RgbImage, imageops::FilterType};
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::*};

use super::{window, window_handles};
use crate::{
    games::{
        endfield::control_pipe::Control,
        pak::spf::{self, pipe::{self, ViewCommand}},
        running_programs::running_game,
    },
    prelude::*,
};

/// How long the game may take to come to the front.
const PATIENCE: Duration = Duration::from_secs(3);
/// The window fades away and the next frames come without the interface.
const SETTLES: Duration = Duration::from_millis(600);
const WIDEST: u32 = 1920;

/// The game's interface is hidden until this is dropped.
struct WithoutInterface(Option<Control>);

impl WithoutInterface {
    fn start() -> Self {
        let control = spf::control();
        let shows = || {
            let has_view = pipe::features(&control).ok()?.has("view");
            let hud = has_view.then(|| pipe::view(&control, &ViewCommand::State).ok())??.hud;
            (hud.available && !hud.hidden).then_some(())?;
            pipe::view(&control, &ViewCommand::HideHud(true)).ok()
        };
        let is_hidden = control.is_running() && shows().is_some();
        Self(is_hidden.then_some(control))
    }
}

impl Drop for WithoutInterface {
    fn drop(&mut self) {
        if let Some(control) = &self.0
            && let Err(error) = pipe::view(control, &ViewCommand::HideHud(false))
        {
            warn!("[SPF] the game's interface stays hidden: {error}");
        }
    }
}

fn is_of(window: HWND, process: u32) -> bool {
    let mut pid = 0;
    // SAFETY: the output is live for the call, which fails for a window that is gone.
    unsafe { GetWindowThreadProcessId(window, &mut pid) };
    pid == process
}

/// What the screen shows where the window is.
fn grab(window: HWND) -> Result<RgbImage> {
    let failed = || Error::msg(t!("desktop.overlay.cover.failed"));
    // SAFETY: every handle is checked and given back below, and the pixels are copied before their bitmap goes.
    unsafe {
        let (mut area, mut corner) = (RECT::default(), POINT::default());
        ensure!(GetClientRect(window, &mut area) != 0 && ClientToScreen(window, &mut corner) != 0, failed());
        let (width, height) = (area.right, area.bottom);
        ensure!(width >= 320 && height >= 240, failed());
        let screen = GetDC(null_mut());
        let memory = CreateCompatibleDC(screen);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = null_mut();
        let bitmap = CreateDIBSection(screen, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        let old = SelectObject(memory, bitmap);
        let is_copied = !bits.is_null() && BitBlt(memory, 0, 0, width, height, screen, corner.x, corner.y, SRCCOPY) != 0;
        let picture = is_copied.then(|| {
            GdiFlush();
            let pixels = std::slice::from_raw_parts(bits.cast::<[u8; 4]>(), (width * height) as usize);
            let bytes = pixels.iter().flat_map(|[blue, green, red, _]| [*red, *green, *blue]).collect();
            RgbImage::from_raw(width as u32, height as u32, bytes)
        });
        SelectObject(memory, old);
        DeleteObject(bitmap);
        DeleteDC(memory);
        ReleaseDC(null_mut(), screen);
        picture.flatten().ok_or_else(failed)
    }
}

/// A screen that is covered by nothing but black was not meant to be copied.
fn encode(picture: RgbImage) -> Result<Vec<u8>> {
    let is_blank = picture.as_raw().iter().step_by(997).all(|byte| *byte < 6);
    ensure!(!is_blank, t!("desktop.overlay.cover.blank"));
    let (width, height) = picture.dimensions();
    let picture = match width > WIDEST {
        true => image::imageops::resize(&picture, WIDEST, height * WIDEST / width, FilterType::Triangle),
        false => picture,
    };
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 92).encode_image(&picture)?;
    Ok(bytes)
}

/// Puts the in-game window out of the way, or the main one when it was asked from there, waits until the game is in
/// front, and brings the window back after `work`.
pub(super) fn with_game_in_front<T>(process: u32, behind: impl Fn() -> String, work: impl FnOnce(HWND) -> Result<T>) -> Result<T> {
    let (was_visible, was_pinned) = (window::is_visible(), window::is_pinned());
    let front = window_handles::front();
    let main = (!was_visible && window_handles::process_of(front) == std::process::id()).then_some(front);
    if was_visible {
        window::hide();
    } else if main.is_some() {
        window_handles::activate_program(process);
    }
    let answer = (|| {
        let since = Instant::now();
        // SAFETY: the call has no conditions.
        let mut front = unsafe { GetForegroundWindow() };
        while !is_of(front, process) {
            ensure!(since.elapsed() < PATIENCE, behind());
            std::thread::sleep(Duration::from_millis(50));
            // SAFETY: as above.
            front = unsafe { GetForegroundWindow() };
        }
        work(front)
    })();
    if was_visible && !window::is_visible() {
        window::toggle();
        window::set_pinned(was_pinned);
    }
    if let Some(main) = main {
        window_handles::bring_to_front(main);
    }
    answer
}

/// Hides the in-game window for a moment and answers with a JPEG of the game.
pub fn take(game_id: &str) -> Result<Vec<u8>> {
    let game = running_game(game_id)?.with_context(|| t!("overlay.quick.errors.notRunning"))?;
    let _interface = WithoutInterface::start();
    with_game_in_front(game.pid, || t!("desktop.overlay.cover.behind"), |front| {
        std::thread::sleep(SETTLES);
        grab(front).and_then(encode)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cover_is_no_wider_than_it_has_to_be_and_never_black() {
        let picture = RgbImage::from_fn(2560, 1440, |x, _| image::Rgb([(x % 255) as u8, 120, 90]));
        let small = image::load_from_memory(&encode(picture).unwrap()).unwrap();
        assert_eq!((small.width(), small.height()), (1920, 1080));
        assert!(encode(RgbImage::new(640, 480)).is_err());
    }
}
