//! HID input and motor reports. The Steam Controller layout matches EFMR's Triton mapping.
//! Packet layouts: SDL's hidapi/steam/controller_structs.h and SDL_hidapi_ps5.c.

use vigem_client::{XButtons as Key, XGamepad};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Device {
    Steam,
    DualSense,
    Edge,
}

impl Device {
    pub fn identify(vendor: u16, product: u16, page: u16, usage: u16, path: &str) -> Option<Self> {
        match (vendor, product, page, usage) {
            // One Puck exposes four pad channels and a management interface on MI_06.
            (0x28de, 0x1304, 0xff00, 1) => {
                let path = path.to_ascii_lowercase();
                (2..=5).any(|i| path.contains(&format!("&mi_0{i}&col03#"))).then_some(Self::Steam)
            }
            (0x28de, 0x1302, 0xff00, 1) => Some(Self::Steam),
            (0x054c, 0x0ce6, 1, 5) => Some(Self::DualSense),
            (0x054c, 0x0df2, 1, 5) => Some(Self::Edge),
            _ => None,
        }
    }
}

#[derive(Default)]
pub(super) struct Mapping {
    touch: Option<(i16, i16)>,
    speed: [f32; 2],
}

#[derive(Debug, Eq, PartialEq)]
pub(super) enum Report {
    State(XGamepad),
    Disconnected,
    Other,
}

impl Mapping {
    pub fn read(&mut self, device: Device, report: &[u8]) -> Report {
        match device {
            Device::Steam => match report {
                [0x46 | 0x79, 1, ..] => Report::Disconnected,
                [0x42, ..] if report.len() >= 54 => self.triton(report, 18),
                [0x45, ..] if report.len() >= 46 => self.triton(report, 18),
                [0x47, ..] if report.len() >= 46 => self.triton(report, 20),
                _ => Report::Other,
            },
            Device::DualSense | Device::Edge => match report {
                // The short Bluetooth state can be padded by the Windows HID stack.
                [1, data @ ..] if matches!(report.len(), 10 | 78) => sony(data, 4, 7),
                [1, data @ ..] if report.len() == 64 => sony(data, 7, 4),
                [0x31, _, data @ ..] if report.len() == 78 => sony(data, 7, 4),
                _ => Report::Other,
            },
        }
    }

    fn triton(&mut self, data: &[u8], pads: usize) -> Report {
        let buttons = u32::from_le_bytes([data[2], data[3], data[4], data[5]]);
        let down = |bit: u32| buttons & (1 << bit) != 0;
        let axis = |i: usize| i16::from_le_bytes([data[i], data[i + 1]]);
        let mut pad = XGamepad {
            // L5/R5 are full trigger pulls.
            left_trigger: if down(18) { 255 } else { (axis(6).max(0) >> 7) as u8 },
            right_trigger: if down(8) { 255 } else { (axis(8).max(0) >> 7) as u8 },
            thumb_lx: axis(10),
            thumb_ly: axis(12),
            thumb_rx: axis(14),
            thumb_ry: axis(16),
            ..Default::default()
        };
        for (bit, button) in [
            (0, Key::A),
            (1, Key::B),
            (2, Key::X),
            (3, Key::Y),
            (5, Key::RTHUMB),
            (6, Key::BACK),
            (7, Key::RTHUMB),
            (9, Key::RB),
            (10, Key::DOWN),
            (11, Key::RIGHT),
            (12, Key::LEFT),
            (13, Key::UP),
            (14, Key::START),
            (15, Key::LTHUMB),
            (17, Key::LTHUMB),
            (19, Key::LB),
            (22, Key::RTHUMB),
            (26, Key::BACK),
        ] {
            if down(bit) {
                pad.buttons.raw |= button;
            }
        }
        // Slide the right pad to turn. Taking the actual stick, or lifting the finger,
        // clears the velocity so the next contact cannot jump across the screen.
        let turn = down(21) && pad.thumb_rx.unsigned_abs() < 8689 && pad.thumb_ry.unsigned_abs() < 8689;
        let point = (axis(pads + 6), axis(pads + 8));
        if let (true, Some((x, y))) = (turn, self.touch) {
            let speed = |last: &mut f32, from: i16, to: i16| {
                *last = *last * 0.75 + (to as f32 - from as f32) * 8.;
                if last.abs() < 1200. { 0 } else { (*last + 8500_f32.copysign(*last)).clamp(-32767., 32767.) as i16 }
            };
            pad.thumb_rx = speed(&mut self.speed[0], x, point.0);
            pad.thumb_ry = speed(&mut self.speed[1], y, point.1);
        } else {
            self.speed = [0.; 2];
        }
        self.touch = turn.then_some(point);
        Report::State(pad)
    }
}

fn sony(data: &[u8], hat: usize, triggers: usize) -> Report {
    let face = data[hat];
    let keys = data[hat + 1];
    let special = data[hat + 2];
    const HAT: [u16; 8] = [
        Key::UP,
        Key::UP | Key::RIGHT,
        Key::RIGHT,
        Key::RIGHT | Key::DOWN,
        Key::DOWN,
        Key::DOWN | Key::LEFT,
        Key::LEFT,
        Key::LEFT | Key::UP,
    ];
    let mut buttons = HAT.get((face & 15) as usize).copied().unwrap_or(0);
    for (held, button) in [
        (face & 0x10, Key::X),
        (face & 0x20, Key::A),
        (face & 0x40, Key::B),
        (face & 0x80, Key::Y),
        (keys & 1, Key::LB),
        (keys & 2, Key::RB),
        (keys & 0x10, Key::BACK),
        (keys & 0x20, Key::START),
        (keys & 0x40, Key::LTHUMB),
        (keys & 0x80, Key::RTHUMB),
        (special & 2, Key::BACK),
    ] {
        if held != 0 {
            buttons |= button;
        }
    }
    // Keep both 127 and 128 neutral. HID's Y axis grows downwards.
    let stick = |value: u8| match value {
        0..=126 => ((i32::from(value) - 127) * 32768 / 127) as i16,
        127 | 128 => 0,
        _ => ((i32::from(value) - 128) * 32767 / 127) as i16,
    };
    Report::State(XGamepad {
        buttons: buttons.into(),
        left_trigger: data[triggers],
        right_trigger: data[triggers + 1],
        thumb_lx: stick(data[0]),
        thumb_ly: stick(255 - data[1]),
        thumb_rx: stick(data[2]),
        thumb_ry: stick(255 - data[3]),
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Motors {
    pub low: u8,
    pub high: u8,
}

impl Motors {
    pub fn packet(self, device: Device, bluetooth: bool, sequence: u8, bytes: &mut [u8; 78]) -> &[u8] {
        bytes.fill(0);
        if device == Device::Steam {
            bytes[0] = 0x80;
            bytes[4..6].fill(self.low);
            bytes[7..9].fill(self.high);
            return &bytes[..10];
        }
        let at = if bluetooth {
            bytes[..3].copy_from_slice(&[0x31, sequence << 4, 0x10]);
            3
        } else {
            bytes[0] = 2;
            1
        };
        // DualSense compatibility rumble only. The other output fields (light, speaker,
        // microphone and triggers) have independent enable bits which stay clear.
        bytes[at..at + 4].copy_from_slice(&[3, 0, self.high >> 1, self.low >> 1]);
        if bluetooth {
            let mut crc = crc32fast::Hasher::new();
            crc.update(&[0xa2]);
            crc.update(&bytes[..74]);
            bytes[74..].copy_from_slice(&crc.finalize().to_le_bytes());
            bytes
        } else {
            // hidapi pads to the output length declared by the USB interface, including 64-byte Edge.
            &bytes[..48]
        }
    }
}

#[cfg(test)]
mod tests;
