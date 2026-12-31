//! HID input reports, and what goes back: motors, adaptive triggers and light. The Steam Controller layout matches EFMR's Triton mapping.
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
                [1, data @ ..] if matches!(report.len(), 10 | 78) => sony(data, 4, 7, false),
                [1, data @ ..] if report.len() == 64 => sony(data, 7, 4, device == Device::Edge),
                [0x31, _, data @ ..] if report.len() == 78 => sony(data, 7, 4, device == Device::Edge),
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

/// `paddles` for a report that has the back buttons of an Edge. The short one counts packets in their bits.
fn sony(data: &[u8], hat: usize, triggers: usize, paddles: bool) -> Report {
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
        (special & if paddles { 0x40 } else { 0 }, Key::LTHUMB),
        (special & if paddles { 0x80 } else { 0 }, Key::RTHUMB),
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

/// An effect of an adaptive trigger. Positions run from 0 to 9, strengths and amplitudes from 0 to 8.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Trigger {
    #[default]
    Off,
    /// The same resistance from a position on.
    Feedback { position: u8, strength: u8 },
    /// Resistance that changes on the way from `start` to `end` and stays.
    Slope { start: u8, from: u8, end: u8, to: u8 },
    Vibration { position: u8, amplitude: u8, frequency: u8 },
}

impl Trigger {
    /// The controller's own form: a mode and ten bytes. Each of the ten zones has a bit that turns it on and, in three
    /// bits, one less than its strength.
    fn encode(self) -> [u8; 11] {
        let zones = |mode: u8, strength: &dyn Fn(u8) -> u8| {
            let (mut on, mut strengths) = (0_u16, 0_u32);
            for zone in 0..10 {
                let strength = strength(zone).min(8);
                if strength > 0 {
                    on |= 1 << zone;
                    strengths |= u32::from(strength - 1) << (3 * zone);
                }
            }
            let mut bytes = [0; 11];
            if on == 0 {
                bytes[0] = 5;
                return bytes;
            }
            bytes[0] = mode;
            bytes[1..3].copy_from_slice(&on.to_le_bytes());
            bytes[3..7].copy_from_slice(&strengths.to_le_bytes());
            bytes
        };
        match self {
            Self::Off => zones(5, &|_| 0),
            Self::Feedback { position, strength } => zones(0x21, &|zone| if zone < position { 0 } else { strength }),
            Self::Slope { start, from, end, to } => zones(0x21, &|zone| {
                if zone < start {
                    0
                } else if zone >= end {
                    to
                } else {
                    let (part, whole) = (i32::from(zone - start), i32::from(end - start));
                    ((i32::from(from) * (whole - part) + i32::from(to) * part + whole / 2) / whole) as u8
                }
            }),
            Self::Vibration { frequency: 0, .. } => Self::Off.encode(),
            Self::Vibration { position, amplitude, frequency } => {
                let mut bytes = zones(0x26, &|zone| if zone < position { 0 } else { amplitude });
                if bytes[0] == 0x26 {
                    bytes[9] = frequency;
                }
                bytes
            }
        }
    }
}

/// All that a controller is told. What is `None` is left as it was.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Output {
    pub motors: Motors,
    pub triggers: Option<[Trigger; 2]>,
    pub light: Option<[u8; 3]>,
}

impl Output {
    /// At rest, with the triggers let go if they were in use.
    pub fn rest(self) -> Self {
        Self { triggers: self.triggers.map(|_| Default::default()), ..Default::default() }
    }

    pub fn packet(self, device: Device, bluetooth: bool, sequence: u8, bytes: &mut [u8; 78]) -> &[u8] {
        let Self { motors, triggers, light } = self;
        bytes.fill(0);
        if device == Device::Steam {
            bytes[0] = 0x80;
            bytes[4..6].fill(motors.low);
            bytes[7..9].fill(motors.high);
            return &bytes[..10];
        }
        let at = if bluetooth {
            bytes[..3].copy_from_slice(&[0x31, sequence << 4, 0x10]);
            3
        } else {
            bytes[0] = 2;
            1
        };
        // Compatibility rumble. Every other part has an enable bit of its own; those of the speaker, the
        // microphone and the player lights stay clear.
        bytes[at..at + 4].copy_from_slice(&[3, 0, motors.high >> 1, motors.low >> 1]);
        if let Some([left, right]) = triggers {
            bytes[at] |= 0x0c;
            bytes[at + 10..at + 21].copy_from_slice(&right.encode());
            bytes[at + 21..at + 32].copy_from_slice(&left.encode());
        }
        if let Some(light) = light {
            bytes[at + 1] |= 4;
            bytes[at + 44..at + 47].copy_from_slice(&light);
        }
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
