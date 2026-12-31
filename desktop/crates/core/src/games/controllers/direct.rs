//! A per-launch helper for games without EFMR. It reads the controllers while the game is in front and hands them on:
//! to SPF, which is in the game, or as a virtual Xbox device of the ViGEmBus driver. The driver also stands in when
//! the game does not take the controller from SPF.

use std::{
    collections::HashMap,
    ffi::CString,
    os::windows::io::{FromRawHandle, OwnedHandle},
    pin::Pin,
    rc::Rc,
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
    link::Link,
    reports::{Device, Mapping, Motors, Output, Report},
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
/// A controller that is gone this long is gone for the game. Coming back to the game takes less.
const LOST: Duration = Duration::from_secs(3);

/// The helper never opens a manager profile. The path is the game, not the launcher's working directory.
#[derive(Serialize, Deserialize)]
struct Request {
    id: String,
    program: PathBuf,
    pads: Direct,
    /// SPF is in this run and takes the controller.
    native: bool,
}

pub(super) fn start(id: &str, program: &Path, pads: Direct, native: bool) -> Result<()> {
    if !native {
        Client::connect().context(t!("desktop.controllers.driverMissing"))?;
    }
    let request = Request { id: id.into(), program: program.into(), pads, native };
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
    let Request { id, program, mut pads, native } = serde_json::from_str(argument)?;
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
    // Also without SPF taking the controller: it shows the pictures of the one that is connected.
    let link = (id == SILVER_PALACE).then(|| Link::open(game.pid, native)).transpose()?.map(Rc::new);
    let mut ports = HashMap::new();
    let mut lost = None;
    let mut scan = None;
    let mut next_scan = Instant::now();
    let mut next_check = Instant::now();
    loop {
        let now = Instant::now();
        let focused = foreground() == game.pid;
        if let Some(link) = &link {
            link.beat();
        }
        if !focused {
            // Drop sends neutral input, stops the motors and releases any pending HID reads.
            ports.clear();
            scan = None;
            next_scan = now;
            lost = None;
            if let Some(link) = &link {
                link.pause();
            }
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
                    discover(&mut ports, &api, pads, link.as_ref());
                    scan = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                _ => scan = None,
            }
        }
        ports.retain(|_, port| port.poll(Instant::now()).is_ok());
        let active = ports.values().any(|port| port.pad.is_some());
        if let Some(link) = &link {
            if active {
                lost = None;
            } else if now.duration_since(*lost.get_or_insert(now)) >= LOST {
                link.connect(None, false);
            }
            if link.is_ignored(now) && Client::connect().is_ok() {
                warn!("The game does not take the controller from SPF, so the driver does it");
                link.give_up();
                ports.clear();
                next_scan = now;
            }
        }
        thread::sleep(Duration::from_millis(if active { 3 } else { 20 }));
    }
}

fn device(info: &DeviceInfo) -> Option<Device> {
    Device::identify(info.vendor_id(), info.product_id(), info.usage_page(), info.usage(), info.path().to_str().ok()?)
}

fn discover(ports: &mut HashMap<CString, Port>, api: &HidApi, pads: Direct, link: Option<&Rc<Link>>) {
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
                    link: link.cloned(),
                    mapping: Mapping::default(),
                    pad: None,
                    last: None,
                    maintenance: None,
                    output: Output::default(),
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
    link: Option<Rc<Link>>,
    mapping: Mapping,
    pad: Option<Pad>,
    last: Option<Instant>,
    maintenance: Option<Instant>,
    output: Output,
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
                        self.pad = Some(Pad::connect(self.device, self.link.as_ref())?);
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
        // Only effects of the game's own. Without any, triggers and light stay as they are.
        let effects = self.link.as_ref().filter(|_| self.device != Device::Steam).map(|link| link.effects());
        let output = Output {
            motors,
            triggers: effects.and_then(|effects| effects.triggers),
            light: effects.and_then(|effects| effects.light),
        };
        let resend = self.device == Device::Steam
            && motors != Motors::default()
            && self.sent.is_none_or(|at| now.duration_since(at) >= Duration::from_millis(40));
        if output != self.output || resend {
            self.send(output);
            self.sent = Some(now);
        }
        Ok(())
    }

    fn send(&mut self, output: Output) {
        let mut bytes = [0; 78];
        let packet = output.packet(self.device, self.bluetooth, self.sequence, &mut bytes);
        let _ = self.hid.write(packet);
        self.sequence = self.sequence.wrapping_add(1);
        self.output = output;
    }

    fn reset(&mut self) {
        self.pad = None;
        let rest = self.output.rest();
        if self.output != rest {
            self.send(rest);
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

/// What the game sees.
struct Pad {
    way: Way,
    latest: XGamepad,
    sent: XGamepad,
    motors: Motors,
}

enum Way {
    Native(Rc<Link>),
    Driver {
        // Cancel the outstanding notification before unplugging the target.
        feedback: Option<Pin<Box<XRequestNotification>>>,
        target: XTarget,
    },
}

impl Pad {
    fn connect(device: Device, link: Option<&Rc<Link>>) -> Result<Self> {
        let native = link.filter(|link| link.take()).cloned();
        let is_native = native.is_some();
        let way = native.map_or_else(Self::plug_in, |link| Ok(Way::Native(link)))?;
        let mut pad = Self { way, latest: XGamepad::default(), sent: XGamepad::default(), motors: Motors::default() };
        if let Some(link) = link {
            pad.flush()?;
            link.connect(Some(device), is_native);
        }
        Ok(pad)
    }

    fn plug_in() -> Result<Way> {
        let mut target = XTarget::new(Client::connect()?, TargetId::XBOX360_WIRED);
        target.plugin()?;
        target.wait_ready()?;
        let mut feedback = target.request_notification().ok().map(Box::pin);
        if let Some(request) = &mut feedback {
            request.as_mut().request();
        }
        Ok(Way::Driver { feedback, target })
    }

    fn flush(&mut self) -> Result<()> {
        if self.latest != self.sent {
            let target = match &mut self.way {
                Way::Native(link) => {
                    link.write(&self.latest);
                    self.sent = self.latest;
                    return Ok(());
                }
                Way::Driver { target, .. } => target,
            };
            match target.update(&self.latest) {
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
        match &mut self.way {
            Way::Native(link) => self.motors = link.motors(),
            Way::Driver { feedback, .. } => {
                if let Some(request) = feedback {
                    match request.as_mut().poll(false) {
                        Ok(Some(data)) => {
                            self.motors = Motors { low: data.large_motor, high: data.small_motor };
                            request.as_mut().request();
                        }
                        Ok(None) => {}
                        Err(_) => {
                            self.motors = Motors::default();
                            *feedback = None;
                        }
                    }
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
        if let Way::Native(link) = &self.way {
            link.give_back();
        }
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
    #[ignore = "Needs the built SPF component in local-components"]
    fn spf_round_trip() -> Result<()> {
        use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW};
        type Get = unsafe extern "system" fn(u32, *mut XINPUT_STATE) -> u32;
        type Set = unsafe extern "system" fn(u32, *const XINPUT_VIBRATION) -> u32;
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join(r"..\..\..\local-components\spf\xinput1_4.dll").canonicalize()?;
        let file = file.to_string_lossy().trim_start_matches(r"\\?\").to_owned();
        // SAFETY: the two entries have the signatures of <xinput.h>, and the module stays loaded.
        let (get, set) = unsafe {
            let module = LoadLibraryExW(&HSTRING::from(file), None, LOAD_WITH_ALTERED_SEARCH_PATH)?;
            let entry = |ordinal: usize| GetProcAddress(module, windows::core::PCSTR(ordinal as *const u8)).context("Missing entry");
            (std::mem::transmute::<_, Get>(entry(2)?), std::mem::transmute::<_, Set>(entry(3)?))
        };
        let state = |i| {
            let mut out = XINPUT_STATE::default();
            (unsafe { get(i, &mut out) } == 0).then_some(out.Gamepad)
        };
        let vacant = (0..4).find(|&i| state(i).is_none()).context("No available XInput slot")?;
        let link = Rc::new(Link::open(std::process::id(), true)?);
        let mut pad = Pad::connect(Device::Edge, Some(&link))?;
        pad.latest = XGamepad { thumb_lx: 243, thumb_ry: -311, right_trigger: 7, ..Default::default() };
        pad.flush()?;
        let seen = state(vacant).context("The game does not see the controller")?;
        assert_eq!((seen.sThumbLX, seen.sThumbRY, seen.bRightTrigger), (243, -311, 7));
        let vibration = XINPUT_VIBRATION { wLeftMotorSpeed: 0x4444, wRightMotorSpeed: 0x2222 };
        assert_eq!(unsafe { set(vacant, &vibration) }, 0);
        assert_eq!(pad.rumble(), Motors { low: 0x44, high: 0x22 });
        // Leaving the game puts it at rest; unplugging takes it away.
        drop(pad);
        assert_eq!(state(vacant).map(|pad| (pad.sThumbLX, pad.bRightTrigger)), Some((0, 0)));
        link.connect(None, false);
        assert!(state(vacant).is_none());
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
        let mut pad = Pad::connect(Device::DualSense, None)?;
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
