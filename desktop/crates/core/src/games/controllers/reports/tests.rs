use super::*;

#[test]
fn a_puck_exposes_pad_slots_but_also_management_mouse_and_keyboard() {
    let identify = |product, path: &str| Device::identify(0x28de, product, 0xff00, 1, path);
    assert_eq!(identify(0x1302, "wired"), Some(Device::Steam));
    for port in 2..=5 {
        let path = format!(r"\\?\hid#vid_28de&pid_1304&MI_0{port}&Col03#0");
        assert_eq!(identify(0x1304, &path), Some(Device::Steam));
    }
    for path in ["&mi_02&col01#", "&mi_06#", "&mi_06&col03#", "&mi_01&col03#"] {
        assert_eq!(identify(0x1304, path), None);
    }
    assert_eq!(Device::identify(0x054c, 0x0ce6, 1, 5, ""), Some(Device::DualSense));
    assert_eq!(Device::identify(0x054c, 0x0df2, 1, 5, ""), Some(Device::Edge));
    assert_eq!(Device::identify(0x054c, 0x0df2, 1, 6, ""), None);
    assert_eq!(Device::identify(0x054c, 0x09cc, 1, 5, ""), None);
}

#[test]
fn all_three_triton_reports_match_the_efmr_controls() {
    let mut mapping = Mapping::default();
    for (id, len, offset) in [(0x42, 54, 24), (0x45, 46, 24), (0x47, 46, 26)] {
        let mut data = vec![0; len];
        data[..18].copy_from_slice(&[
            id, 1, 0x41, 0x20, 0x02, 0x06, 0, 0x40, 0xff, 0x7f, 0, 0x80, 0xff, 0x7f, 1, 0, 0xff, 0xff,
        ]);
        let mut read = |r: &[u8]| mapping.read(Device::Steam, r);
        assert_eq!(read(&data[..len - 1]), Report::Other);
        let Report::State(pad) = read(&data) else { panic!() };
        assert_eq!(pad.buttons.raw, Key::A | Key::UP | Key::BACK | Key::LTHUMB);
        assert_eq!((pad.left_trigger, pad.right_trigger), (128, 255));
        assert_eq!((pad.thumb_lx, pad.thumb_ly, pad.thumb_rx, pad.thumb_ry), (-32768, 32767, 1, -1));
        data[2..6].copy_from_slice(&[0x80, 1, 0x24, 4]);
        let Report::State(first) = read(&data) else { panic!() };
        assert_eq!(first.buttons.raw, Key::RTHUMB | Key::BACK);
        assert_eq!((first.left_trigger, first.right_trigger, first.thumb_rx), (255, 255, 1));
        data[offset..offset + 2].copy_from_slice(&(-4000i16).to_le_bytes());
        let Report::State(moved) = read(&data) else { panic!() };
        assert!(moved.thumb_rx < -8689);
        data[14..16].copy_from_slice(&23000i16.to_le_bytes());
        let Report::State(stick) = read(&data) else { panic!() };
        assert_eq!(stick.thumb_rx, 23000);
    }
    assert_eq!(mapping.read(Device::Steam, &[0x43; 64]), Report::Other);
    assert_eq!(mapping.read(Device::Steam, &[0x46, 1]), Report::Disconnected);
    assert_eq!(mapping.read(Device::Steam, &[0x79, 1]), Report::Disconnected);
}

#[test]
fn usb_and_both_bluetooth_formats_keep_the_same_sony_layout() {
    let mut mapping = Mapping::default();
    let simple = [1, 0, 0, 255, 255, 0x21, 0x63, 2, 74, 201];
    let mut usb = [0; 64];
    usb[..11].copy_from_slice(&[1, 0, 0, 255, 255, 74, 201, 0, 0x21, 0x63, 2]);
    let mut bluetooth = [0; 78];
    bluetooth[0] = 0x31;
    bluetooth[2..65].copy_from_slice(&usb[1..]);
    let mut padded = [0; 78];
    padded[..10].copy_from_slice(&simple);
    for device in [Device::DualSense, Device::Edge] {
        for packet in [&simple[..], &padded, &usb, &bluetooth] {
            let Report::State(pad) = mapping.read(device, packet) else { panic!() };
            assert_eq!(
                pad.buttons.raw,
                Key::A | Key::UP | Key::RIGHT | Key::LB | Key::RB | Key::LTHUMB | Key::START | Key::BACK
            );
            assert_eq!((pad.left_trigger, pad.right_trigger), (74, 201));
            assert_eq!((pad.thumb_lx, pad.thumb_ly, pad.thumb_rx, pad.thumb_ry), (-32768, 32767, 32767, -32768));
        }
        assert_eq!(mapping.read(device, &[1, 127, 128, 128, 127, 8, 0, 0, 0, 0]), Report::State(XGamepad::default()));
        assert_eq!(mapping.read(device, &usb[..9]), Report::Other);
        assert_eq!(mapping.read(device, &[0x42; 54]), Report::Other);
    }
}

#[test]
fn motor_reports_leave_speaker_trigger_and_light_flags_alone() {
    let motors = Output { motors: Motors { low: 200, high: 50 }, ..Default::default() };
    let mut out = [255; 78];
    assert_eq!(motors.packet(Device::Steam, false, 0, &mut out), [0x80, 0, 0, 0, 200, 200, 0, 50, 50, 0]);
    let usb = motors.packet(Device::Edge, false, 0, &mut out);
    assert_eq!(&usb[..5], &[2, 3, 0, 25, 100]);
    assert!(usb[5..].iter().all(|&byte| byte == 0));
    let bt = motors.packet(Device::DualSense, true, 0x13, &mut out);
    assert_eq!(&bt[..7], &[0x31, 0x30, 0x10, 3, 0, 25, 100]);
    assert_eq!(bt[74..], crc32fast::hash(&[&[0xa2], &bt[..74]].concat()).to_le_bytes());
}

#[test]
fn only_the_full_report_of_an_edge_has_back_buttons() {
    let mut mapping = Mapping::default();
    let mut read = |device, report: &[u8]| {
        let Report::State(pad) = mapping.read(device, report) else { panic!() };
        pad.buttons.raw
    };
    let mut usb = [0; 64];
    usb[..11].copy_from_slice(&[1, 128, 128, 128, 128, 0, 0, 0, 8, 0, 0x40]);
    assert_eq!((read(Device::Edge, &usb), read(Device::DualSense, &usb)), (Key::LTHUMB, 0));
    usb[10] = 0x80;
    assert_eq!(read(Device::Edge, &usb), Key::RTHUMB);
    // The short report counts its packets there.
    assert_eq!(read(Device::Edge, &[1, 128, 128, 128, 128, 8, 0, 0xc4, 0, 0]), 0);
}

#[test]
fn trigger_effects_and_the_light_go_to_their_places() {
    let slope = Trigger::Slope { start: 2, from: 1, end: 6, to: 5 };
    let shake = Trigger::Vibration { position: 8, amplitude: 3, frequency: 40 };
    let output = Output { triggers: Some([slope, shake]), light: Some([1, 2, 3]), ..Default::default() };
    let mut out = [0; 78];
    let usb = output.packet(Device::DualSense, false, 0, &mut out).to_vec();
    assert_eq!(&usb[..5], &[2, 0x0f, 4, 0, 0]);
    // Right first. Zones 8 and 9 with strength 3, stored as 2, and the frequency at the end.
    assert_eq!(usb[11..22], [0x26, 0, 3, 0, 0, 0, 0x12, 0, 0, 40, 0]);
    // Zones 2 to 9 with strengths 1, 2, 3, 4, 5, 5, 5, 5.
    let strengths = [0, 1, 2, 3, 4, 4, 4, 4].iter().enumerate().fold(0_u32, |all, (i, s)| all | s << (3 * (i + 2)));
    assert_eq!(usb[22..25], [0x21, 0xfc, 3]);
    assert_eq!(usb[25..29], strengths.to_le_bytes());
    assert_eq!(usb[45..48], [1, 2, 3]);
    let bluetooth = output.packet(Device::Edge, true, 1, &mut out);
    assert_eq!(bluetooth[3..50], usb[1..]);

    for off in [Trigger::Off, Trigger::Feedback { position: 0, strength: 0 }] {
        assert_eq!(off.encode(), [5, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    }
    assert_eq!(output.rest(), Output { triggers: Some([Trigger::Off; 2]), ..Default::default() });
    assert_eq!(Output::default().rest(), Output::default());
}
