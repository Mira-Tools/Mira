//! A per-launch helper for games without EFMR. No DLLs go into the game.
//! Only a live pad in the foreground game gets a virtual Xbox device.

use std::{
    collections::HashMap,
    ffi::CString,
    os::windows::io::{FromRawHandle, OwnedHandle},
    pin::Pin,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use hidapi::{BusType, DeviceInfo, HidApi, HidDevice};
use vigem_client::{Client, TargetId, XGamepad, XRequestNotification, XTarget};
use windows::{
    Win32::{
        Foundation::{ERROR_ALREADY_EXISTS, ERROR_NO_MORE_ITEMS, GetLastError},
        System::Threading::CreateMutexW,
        UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId},
    },
    core::HSTRING,
};

use super::{
    Direct,
    reports::{Device, Mapping, Motors, Report},
};
use crate::{
    games::{definitions::SILVER_PALACE, running_programs::running_client},
    helpers,
    prelude::*,
    system::launch::Program,
};

pub(crate) const HELPER: &str = "controllers";
const SCAN: Duration = Duration::from_secs(2);
const STALE: Duration = Duration::from_millis(250);

/// The helper never opens a manager profile. The path is the game, not the launcher's working directory.
#[derive(Serialize, Deserialize)]
struct Request {
    id: String,
    program: PathBuf,
    pads: Direct,
}

pub(super) fn start(id: &str, program: &Path, pads: Direct) -> Result<()> {
    Client::connect().context(t!("desktop.controllers.driverMissing"))?;
    let request = Request { id: id.into(), program: program.into(), pads };
    Program::new(std::env::current_exe()?)
        .args([helpers::ARGUMENT, HELPER])
        .arg(serde_json::to_string(&request)?)
        .detach()?;
    Ok(())
}

fn foreground() -> u32 {
    let mut pid = 0;
    // SAFETY: the output lives for the call. A missing foreground window leaves zero.
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid)) };
    pid
}

pub(crate) fn run(argument: &str) -> Result<()> {
    let Request { id, program, mut pads } = serde_json::from_str(argument)?;
    if id != SILVER_PALACE {
        pads.sony = None;
    }
    if !pads.any() || !program.is_absolute() {
        return Ok(());
    }
    let client = || running_client(&id, Some(&program));
    let deadline = Instant::now() + Duration::from_secs(600);
    let game = loop {
        if let Some(game) = client()? {
            break game;
        }
        if Instant::now() >= deadline {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(400));
    };
    // A slow launcher can be requested again before its first client shows up.
    let name = HSTRING::from(format!(r"Local\Mira-Controllers-{}", game.pid));
    // SAFETY: the named object is only a lifetime token. The successful handle is owned once.
    let _session = unsafe {
        let mutex = CreateMutexW(None, false, &name)?;
        let existed = GetLastError() == ERROR_ALREADY_EXISTS;
        let owned = OwnedHandle::from_raw_handle(mutex.0);
        if existed {
            return Ok(());
        }
        owned
    };
    let mut ports = HashMap::new();
    let mut scan = None;
    let mut next_scan = Instant::now();
    let mut next_check = Instant::now();
    loop {
        let now = Instant::now();
        let focused = foreground() == game.pid;
        if !focused {
            // Drop sends neutral input, stops the motors and releases any pending HID reads.
            ports.clear();
            scan = None;
            next_scan = now;
        }
        // A foreground PID cannot have exited. Avoid walking all processes on the input path.
        if !focused && now >= next_check {
            if client()?.as_ref() != Some(&game) {
                return Ok(());
            }
            next_check = now + Duration::from_secs(1);
        }
        if !focused {
            thread::sleep(Duration::from_millis(80));
            continue;
        }
        // Enumerating HID collections can take longer than a frame. Keep it off the input loop.
        if now >= next_scan && scan.is_none() {
            let wanted = [Device::Steam, Device::DualSense, Device::Edge].into_iter().any(|kind| {
                pads.accepts(kind) && !ports.values().any(|port: &Port| port.device == kind && port.pad.is_some())
            });
            if wanted {
                let (tx, rx) = mpsc::channel();
                task::detach("controller-scan", move || {
                    let _ = tx.send(HidApi::new());
                });
                scan = Some(rx);
            }
            next_scan = now + SCAN;
        }
        if let Some(rx) = &scan {
            match rx.try_recv() {
                Ok(Ok(api)) => {
                    discover(&mut ports, &api, pads);
                    scan = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                _ => scan = None,
            }
        }
        ports.retain(|_, port| port.poll(Instant::now()).is_ok());
        let active = ports.values().any(|port| port.pad.is_some());
        thread::sleep(Duration::from_millis(if active { 3 } else { 20 }));
    }
}

fn device(info: &DeviceInfo) -> Option<Device> {
    Device::identify(info.vendor_id(), info.product_id(), info.usage_page(), info.usage(), info.path().to_str().ok()?)
}

fn discover(ports: &mut HashMap<CString, Port>, api: &HidApi, pads: Direct) {
    for info in api.device_list() {
        let Some(device) = device(info).filter(|kind| pads.accepts(*kind)) else { continue };
        if !ports.contains_key(info.path())
            && let Ok(hid) = info.open_device(api)
        {
            ports.insert(
                info.path().to_owned(),
                Port {
                    hid,
                    device,
                    bluetooth: matches!(info.bus_type(), BusType::Bluetooth),
                    mapping: Mapping::default(),
                    pad: None,
                    last: None,
                    maintenance: None,
                    motors: Motors::default(),
                    sent: None,
                    sequence: 0,
                },
            );
        }
    }
}

struct Port {
    hid: HidDevice,
    device: Device,
    bluetooth: bool,
    mapping: Mapping,
    pad: Option<Pad>,
    last: Option<Instant>,
    maintenance: Option<Instant>,
    motors: Motors,
    sent: Option<Instant>,
    sequence: u8,
}

impl Port {
    fn poll(&mut self, now: Instant) -> Result<()> {
        let mut buffer = [0; 128];
        // Each Puck port can be idle. Never wait on one port while another has reports.
        for _ in 0..64 {
            let n = self.hid.read_timeout(&mut buffer, 0)?;
            if n == 0 {
                break;
            }
            match self.mapping.read(self.device, &buffer[..n]) {
                Report::Disconnected => self.reset(),
                Report::State(state) => {
                    if self.pad.is_none() {
                        self.pad = Some(Pad::connect()?);
                    }
                    if let Some(pad) = &mut self.pad {
                        pad.latest = state;
                    }
                    self.last = Some(now);
                }
                Report::Other => {}
            }
        }
        if self.last.is_some_and(|last| now.duration_since(last) >= STALE) {
            self.reset();
        }
        let Some(pad) = &mut self.pad else { return Ok(()) };
        pad.flush()?;
        if self.device == Device::Steam && self.maintenance.is_none_or(|at| at <= now) {
            // Temporarily suspend the firmware's desktop bindings. Its watchdog restores them
            // when we stop renewing this setting on loss of focus, disconnect or exit.
            let _ = self.hid.send_feature_report(&[1, 0x87, 3, 9, 0, 0]);
            self.maintenance = Some(now + Duration::from_secs(3));
        }
        let motors = pad.rumble();
        let resend = self.device == Device::Steam
            && motors != Motors::default()
            && self.sent.is_none_or(|at| now.duration_since(at) >= Duration::from_millis(40));
        if motors != self.motors || resend {
            self.vibrate(motors);
            self.sent = Some(now);
        }
        Ok(())
    }

    fn vibrate(&mut self, motors: Motors) {
        let mut bytes = [0; 78];
        let packet = motors.packet(self.device, self.bluetooth, self.sequence, &mut bytes);
        let _ = self.hid.write(packet);
        self.sequence = self.sequence.wrapping_add(1);
        self.motors = motors;
    }

    fn reset(&mut self) {
        self.pad = None;
        if self.motors != Motors::default() {
            self.vibrate(Motors::default());
        }
        self.last = None;
        self.maintenance = None;
        self.mapping = Mapping::default();
    }
}

impl Drop for Port {
    fn drop(&mut self) {
        self.reset();
    }
}

struct Pad {
    // Cancel the outstanding notification before unplugging the target.
    feedback: Option<Pin<Box<XRequestNotification>>>,
    target: XTarget,
    latest: XGamepad,
    sent: XGamepad,
    motors: Motors,
}

impl Pad {
    fn connect() -> Result<Self> {
        let mut target = XTarget::new(Client::connect()?, TargetId::XBOX360_WIRED);
        target.plugin()?;
        target.wait_ready()?;
        let mut feedback = target.request_notification().ok().map(Box::pin);
        if let Some(request) = &mut feedback {
            request.as_mut().request();
        }
        Ok(Self { feedback, target, latest: XGamepad::default(), sent: XGamepad::default(), motors: Motors::default() })
    }

    fn flush(&mut self) -> Result<()> {
        if self.latest != self.sent {
            match self.target.update(&self.latest) {
                Ok(()) => self.sent = self.latest,
                // ViGEmBus may have no pending USB read, even just after wait_ready.
                // Keep the target and retry the latest state on the next poll.
                Err(vigem_client::Error::WinError(code)) if code == ERROR_NO_MORE_ITEMS.0 => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }

    fn rumble(&mut self) -> Motors {
        if let Some(feedback) = &mut self.feedback {
            match feedback.as_mut().poll(false) {
                Ok(Some(data)) => {
                    self.motors = Motors { low: data.large_motor, high: data.small_motor };
                    feedback.as_mut().request();
                }
                Ok(None) => {}
                Err(_) => {
                    self.motors = Motors::default();
                    self.feedback = None;
                }
            }
        }
        self.motors
    }
}

impl Drop for Pad {
    fn drop(&mut self) {
        self.latest = XGamepad::default();
        let _ = self.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::Input::XboxController::{XINPUT_STATE, XINPUT_VIBRATION, XInputGetState, XInputSetState};

    #[test]
    #[ignore = "Read-only check on a PC with controller hardware"]
    fn attached_controllers() -> Result<()> {
        let api = HidApi::new()?;
        for info in api.device_list().filter(|d| matches!(d.vendor_id(), 0x28de | 0x054c)) {
            let kind = device(info);
            println!(
                "{:04x}:{:04x} {:04x}:{:04x} {kind:?}",
                info.vendor_id(),
                info.product_id(),
                info.usage_page(),
                info.usage()
            );
            if let Some(kind) = kind {
                let hid = info.open_device(&api)?;
                let mut bytes = [0; 128];
                let n = hid.read_timeout(&mut bytes, 100)?;
                let received = matches!(Mapping::default().read(kind, &bytes[..n]), Report::State(_));
                println!("read: {n} bytes, state: {received}");
            }
        }
        Ok(())
    }

    #[test]
    #[ignore = "Temporarily plugs a virtual Xbox pad into the local ViGEmBus"]
    fn xinput_round_trip() -> Result<()> {
        let state = |i| {
            let mut out = XINPUT_STATE::default();
            (unsafe { XInputGetState(i, &mut out) } == 0).then_some(out.Gamepad)
        };
        let vacant: Vec<_> = (0..4).filter(|&i| state(i).is_none()).collect();
        ensure!(!vacant.is_empty(), "No available XInput slot");
        let mut pad = Pad::connect()?;
        // Keep the sample below the dead zone. Only send feedback to our own virtual slot.
        pad.latest = XGamepad { thumb_lx: 243, thumb_ry: -311, ..Default::default() };
        let mut index = None;
        for _ in 0..100 {
            pad.flush()?;
            // The bus reports the LED number, which can differ from the Windows XInput slot.
            index = vacant.iter().copied().find(|&i| {
                state(i).is_some_and(|p| p.sThumbLX == 243 && p.sThumbRY == -311)
            });
            if index.is_some() {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        let i = index.context("Virtual device missing from XInput")?;
        let vibration = XINPUT_VIBRATION { wLeftMotorSpeed: 0x4444, wRightMotorSpeed: 0x2222 };
        assert_eq!(unsafe { XInputSetState(i, &vibration) }, 0);
        let expected = Motors { low: 0x44, high: 0x22 };
        for _ in 0..100 {
            if pad.rumble() == expected {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(pad.motors, expected);
        drop(pad);
        for _ in 0..100 {
            if state(i).is_none() {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(20));
        }
        bail!("The virtual XInput slot was not released")
    }
}
