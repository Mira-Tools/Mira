//! The memory SPF shares with the helper (`native/spf/src/gamepad/spf_gamepad_link.h`, `docs/gamepad.md`): the state of
//! the controller goes in, what the game wants of its motors, triggers and light comes out. No driver is involved.

use std::{
    cell::Cell,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    ptr::NonNull,
    sync::atomic::{
        AtomicI16, AtomicI32, AtomicI64, AtomicU8, AtomicU16, AtomicU32,
        Ordering::{Acquire, Relaxed, Release, SeqCst},
        fence,
    },
    time::{Duration, Instant},
};

use vigem_client::XGamepad;
use windows::{
    Win32::{
        Foundation::{HANDLE, INVALID_HANDLE_VALUE},
        System::{
            Memory::{
                CreateFileMappingW, FILE_MAP_ALL_ACCESS, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, PAGE_READWRITE,
                UnmapViewOfFile,
            },
            SystemInformation::GetTickCount64,
            Threading::{CreateEventW, SetEvent},
        },
    },
    core::HSTRING,
};

use super::reports::{Device, Motors, Trigger};
use crate::prelude::*;

const MAGIC: u32 = 0x3150_4753;
/// How long the game may leave the controller alone before the driver is tried, counted while it is in front.
/// Loading the game can hold it up for a while.
const PATIENCE: Duration = Duration::from_secs(45);
const NUDGE: Duration = Duration::from_secs(5);

#[repr(C)]
#[derive(Default)]
struct Shared {
    magic: AtomicU32,
    size: AtomicU32,
    polls: AtomicI32,
    served: AtomicI32,
    motors: AtomicU32,
    effects_sequence: AtomicI32,
    sequence: AtomicI32,
    kind: AtomicI32,
    shared: AtomicI32,
    packet: AtomicI32,
    beat: AtomicI64,
    buttons: AtomicU16,
    triggers: [AtomicU8; 2],
    sticks: [AtomicI16; 4],
    provider: AtomicI32,
    effects: [AtomicU8; 24],
    effects_known: AtomicI32,
    reserved: [AtomicU32; 9],
}
const _: () = assert!(size_of::<Shared>() == 128 && std::mem::offset_of!(Shared, effects) == 64);

/// What the game asks of a PlayStation controller now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Effects {
    /// Left and right. Nothing for a game without trigger effects.
    pub triggers: Option<[Trigger; 2]>,
    pub light: Option<[u8; 3]>,
}

pub(super) struct Link {
    view: NonNull<Shared>,
    changed: OwnedHandle,
    _memory: OwnedHandle,
    /// Whether the game may get the controller this way.
    native: Cell<bool>,
    taken: Cell<bool>,
    served: Cell<i32>,
    waiting: Cell<Option<(Instant, Instant)>>,
}

fn name(pid: u32) -> String {
    format!(r"Local\SPF.Gamepad.{pid}")
}

impl Link {
    /// Opens the memory of this game, or makes it for SPF to find.
    pub fn open(pid: u32, native: bool) -> Result<Self> {
        // SAFETY: both named objects are owned once by the handles, and the view stays mapped until `drop`.
        unsafe {
            let size = size_of::<Shared>() as u32;
            let memory = CreateFileMappingW(INVALID_HANDLE_VALUE, None, PAGE_READWRITE, 0, size, &HSTRING::from(name(pid)))?;
            let memory = OwnedHandle::from_raw_handle(memory.0);
            let changed = CreateEventW(None, false, false, &HSTRING::from(name(pid) + ".Changed"))?;
            let changed = OwnedHandle::from_raw_handle(changed.0);
            let view = MapViewOfFile(HANDLE(memory.as_raw_handle()), FILE_MAP_ALL_ACCESS, 0, 0, size as usize);
            let view = NonNull::new(view.Value.cast::<Shared>()).ok_or_else(windows::core::Error::from_thread)?;
            view.as_ref().size.store(size, Relaxed);
            view.as_ref().magic.store(MAGIC, Release);
            Ok(Self {
                view,
                changed,
                _memory: memory,
                native: native.into(),
                taken: false.into(),
                served: 0.into(),
                waiting: None.into(),
            })
        }
    }

    fn shared(&self) -> &Shared {
        // SAFETY: mapped for the life of `self`, and every field is atomic.
        unsafe { self.view.as_ref() }
    }

    /// Whether a further controller can go this way. The memory has room for one.
    pub fn take(&self) -> bool {
        let free = self.native.get() && self.shared().provider.load(Acquire) != 2 && !self.taken.get();
        if free {
            self.taken.set(true);
            self.served.set(self.shared().served.load(Relaxed));
            self.waiting.set(None);
        }
        free
    }

    /// The controller stays connected for the game, at rest.
    pub fn give_back(&self) {
        self.write(&XGamepad::default());
        self.taken.set(false);
    }

    /// Tells the game which controller there is, and whether it comes this way or through the driver.
    pub fn connect(&self, device: Option<Device>, native: bool) {
        let kind = match device {
            None => 0,
            Some(Device::Steam) => 1,
            Some(Device::DualSense | Device::Edge) => 2,
        };
        self.beat();
        let shared = self.shared();
        let was = (shared.kind.swap(kind, SeqCst), shared.shared.swap(native.into(), SeqCst));
        if was != (kind, native.into()) {
            self.notify();
        }
    }

    fn notify(&self) {
        // SAFETY: the event is owned by `self`.
        let _ = unsafe { SetEvent(HANDLE(self.changed.as_raw_handle())) };
    }

    /// The game drops a controller that is not heard of for three seconds.
    pub fn beat(&self) {
        // SAFETY: no arguments.
        self.shared().beat.store(unsafe { GetTickCount64() } as i64, Release);
    }

    pub fn write(&self, state: &XGamepad) {
        let shared = self.shared();
        shared.sequence.fetch_add(1, SeqCst);
        shared.buttons.store(state.buttons.raw, Relaxed);
        for (to, from) in shared.triggers.iter().zip([state.left_trigger, state.right_trigger]) {
            to.store(from, Relaxed);
        }
        for (to, from) in shared.sticks.iter().zip([state.thumb_lx, state.thumb_ly, state.thumb_rx, state.thumb_ry]) {
            to.store(from, Relaxed);
        }
        shared.packet.fetch_add(1, Relaxed);
        shared.sequence.fetch_add(1, SeqCst);
    }

    pub fn motors(&self) -> Motors {
        let both = self.shared().motors.load(Acquire);
        Motors { low: (both >> 8) as u8, high: (both >> 24) as u8 }
    }

    pub fn effects(&self) -> Effects {
        let shared = self.shared();
        let mut bytes = [0_u8; 24];
        for _ in 0..16 {
            let before = shared.effects_sequence.load(Acquire);
            for (to, from) in bytes.iter_mut().zip(&shared.effects) {
                *to = from.load(Relaxed);
            }
            fence(Acquire);
            if before & 1 == 0 && shared.effects_sequence.load(Relaxed) == before {
                break;
            }
            std::hint::spin_loop();
        }
        let trigger = |at: usize| match bytes[at..at + 6] {
            [1, position, strength, ..] => Trigger::Feedback { position, strength },
            [2, start, from, end, to, _] => Trigger::Slope { start, from, end, to },
            [3, position, amplitude, _, _, frequency] => Trigger::Vibration { position, amplitude, frequency },
            _ => Trigger::Off,
        };
        Effects {
            triggers: (shared.effects_known.load(Acquire) == 1).then(|| [trigger(0), trigger(8)]),
            light: (bytes[19] != 0).then(|| [bytes[16], bytes[17], bytes[18]]),
        }
    }

    /// Called while the game is in front. True once it leaves a connected controller alone for too long, so that the
    /// driver should take over.
    pub fn is_ignored(&self, now: Instant) -> bool {
        if !self.taken.get() {
            return false;
        }
        if self.shared().provider.load(Acquire) == 2 {
            return true;
        }
        let served = self.shared().served.load(Relaxed);
        if served != self.served.replace(served) {
            self.waiting.set(None);
            return false;
        }
        let (since, nudged) = self.waiting.get().unwrap_or((now, now));
        // Its first look can have come before the window, and the game looks again only when it is told to.
        let nudge = now.duration_since(nudged) >= NUDGE;
        self.waiting.set(Some((since, if nudge { now } else { nudged })));
        if nudge {
            self.notify();
        }
        now.duration_since(since) >= PATIENCE
    }

    /// The time the game was not in front does not count.
    pub fn pause(&self) {
        self.waiting.set(None);
    }

    pub fn give_up(&self) {
        self.native.set(false);
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.connect(None, false);
        // SAFETY: mapped in `open` and used by nobody else.
        let _ = unsafe { UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: self.view.as_ptr().cast() }) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_controller_goes_in_and_what_the_game_wants_comes_out() -> Result<()> {
        let pid = std::process::id() | 0x4000_0000;
        let (ours, game) = (Link::open(pid, true)?, Link::open(pid, false)?);
        assert!(ours.take() && !ours.take() && !game.take());
        ours.connect(Some(Device::Edge), true);
        let state = XGamepad { left_trigger: 9, right_trigger: 200, thumb_lx: -5, thumb_ry: 77, ..Default::default() };
        ours.write(&state);
        let seen = game.shared();
        assert_eq!((seen.kind.load(Relaxed), seen.shared.load(Relaxed), seen.sequence.load(Relaxed)), (2, 1, 2));
        assert_eq!(seen.triggers.each_ref().map(|t| t.load(Relaxed)), [9, 200]);
        assert_eq!(seen.sticks.each_ref().map(|t| t.load(Relaxed)), [-5, 0, 0, 77]);

        seen.motors.store(0xabcd_1234, Relaxed);
        assert_eq!(ours.motors(), Motors { low: 0x12, high: 0xab });
        for (at, byte) in [(0, 2), (1, 1), (2, 3), (3, 8), (4, 7), (8, 3), (9, 2), (10, 5), (13, 40), (16, 1), (18, 3), (19, 1)] {
            seen.effects[at].store(byte, Relaxed);
        }
        assert_eq!(ours.effects(), Effects { triggers: None, light: Some([1, 0, 3]) });
        seen.effects_known.store(1, Relaxed);
        let triggers = [
            Trigger::Slope { start: 1, from: 3, end: 8, to: 7 },
            Trigger::Vibration { position: 2, amplitude: 5, frequency: 40 },
        ];
        assert_eq!(ours.effects().triggers, Some(triggers));

        // The driver takes over only from a controller the game never asks for, however long it is in the background.
        let start = Instant::now();
        let after = |seconds| start + Duration::from_secs(seconds);
        assert!(!ours.is_ignored(after(0)) && !ours.is_ignored(after(44)));
        ours.pause();
        assert!(!ours.is_ignored(after(100)) && !ours.is_ignored(after(144)) && ours.is_ignored(after(145)));
        seen.served.store(3, Relaxed);
        assert!(!ours.is_ignored(after(146)));
        seen.provider.store(2, Relaxed);
        assert!(ours.is_ignored(after(147)));
        ours.give_up();
        ours.give_back();
        assert!(!ours.take());
        drop(ours);
        assert_eq!(seen.kind.load(Relaxed), 0);
        Ok(())
    }
}
