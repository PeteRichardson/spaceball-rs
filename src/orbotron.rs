//! Orbotron 9001 — a USB adapter that connects a SpaceOrb 360 and shows it to
//! the host as a standard USB HID device (keyboard + mouse + joystick).
//!
//! Only the joystick part is used. Its input report (report ID 3, 11 bytes):
//!
//! | byte  | content                                                    |
//! |-------|------------------------------------------------------------|
//! | 0     | report ID = 3                                              |
//! | 1–2   | 16 button bits, little-endian                              |
//! | 3–10  | six 10-bit axes, 0–1023, centre 512, packed LSB-first,     |
//! |       | HID usages X, Y, Z, Rx, Slider, Rz; then 4 bits of padding |
//!
//! The adapter sends a report only when a value changes. The serial SpaceOrb
//! sends packets all the time while the ball is deflected, and callers
//! integrate `rate × dt` per event. So [`Orbotron::events`] sends the last
//! motion again every [`REPEAT_INTERVAL_MS`] when no new report comes.

use std::ffi::CString;
use std::io;

use crate::{ButtonState, DeviceEvent, Error, NormalizedMotion, SixDofDevice};

/// USB vendor ID (OpenMoko, used by open-hardware projects).
pub const ORBOTRON_VID: u16 = 0x1d50;
/// USB product ID of the Orbotron 9001.
pub const ORBOTRON_PID: u16 = 0x6067;

const JOYSTICK_REPORT_ID: u8 = 3;
const REPORT_LEN: usize = 11;
/// Generic Desktop page, Joystick usage — selects the joystick collection.
const USAGE_PAGE_GENERIC_DESKTOP: u16 = 0x01;
const USAGE_JOYSTICK: u16 = 0x04;

/// How often the last motion is sent again while no new report comes.
pub const REPEAT_INTERVAL_MS: i32 = 16;
/// Raw axis values inside ±DEAD_ZONE are sent as 0. At rest the ball reads ±3.
const DEAD_ZONE: i32 = 5;

/// Report axis (0 = X, 1 = Y, 2 = Z, 3 = Rx, 4 = Slider, 5 = Rz) and sign for
/// each output axis: translation x, y, z, then rotation x, y, z.
///
/// The output matches the frame the serial devices give in practice:
/// +x right, +y up, +z away from the user, and a clockwise twist (seen
/// from the top) is +ry. Checked in asteroids3d, which was tuned with a
/// serial device. Measured on an Orbotron 9001v4:
///
/// | motion                      | strongest report axis |
/// |-----------------------------|-----------------------|
/// | push right                  | X = +400              |
/// | lift                        | Z = −511              |
/// | push away from user         | Y = −511              |
/// | tilt forward (top away)     | Rx = −511             |
/// | twist clockwise (from top)  | Rz = +511             |
/// | roll right (top to right)   | Slider = −511         |
const AXIS_MAP: [(usize, f32); 6] = [
    (0, 1.0),  // tx = +X
    (2, -1.0), // ty = −Z
    (1, -1.0), // tz = −Y
    (3, 1.0),  // rx = +Rx
    (5, 1.0),  // ry = +Rz
    (4, 1.0),  // rz = +Slider
];

// Buttons. The adapter uses A and B as shift keys for C–F: A or B alone
// sends no bit. The 16 report bits are four groups of four (C, D, E, F):
//
//   bits 0–3    C–F alone
//   bits 4–7    A held + C–F
//   bits 8–11   B held + C–F
//   bits 12–15  A+B held + C–F
//
// Measured on an Orbotron 9001v4 (A+C = 4, A+F = 7, B+C = 8, A+B+C = 12).
// The reset button sends no bit: the adapter keeps it.
/// Bit mask of the group that is sent while A is held.
const SHIFT_A_GROUPS: u16 = 0xf0f0;
/// Bit mask of the group that is sent while B is held.
const SHIFT_B_GROUPS: u16 = 0xff00;

/// One decoded joystick report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OrbotronReport {
    /// Raw button bits as sent by the adapter.
    pub buttons: u16,
    /// Axes in report order (X, Y, Z, Rx, Slider, Rz), centred: −512…511.
    pub axes: [i16; 6],
}

impl OrbotronReport {
    /// Decode a joystick report. Returns `None` for other report IDs or
    /// short reports.
    pub fn parse(buf: &[u8]) -> Option<Self> {
        if buf.len() < REPORT_LEN || buf[0] != JOYSTICK_REPORT_ID {
            return None;
        }
        let buttons = u16::from_le_bytes([buf[1], buf[2]]);
        let bits = u64::from_le_bytes(buf[3..11].try_into().ok()?);
        let axes = std::array::from_fn(|i| ((bits >> (i * 10)) & 0x3ff) as i16 - 512);
        Some(OrbotronReport { buttons, axes })
    }

    /// Scale to [-1, 1] in the same axis frame as the serial SpaceOrb.
    pub fn motion(&self) -> NormalizedMotion {
        let out: [f32; 6] = AXIS_MAP.map(|(src, sign)| {
            let v = self.axes[src] as i32;
            if v.abs() <= DEAD_ZONE { 0.0 } else { (v as f32 / 511.0).clamp(-1.0, 1.0) * sign }
        });
        NormalizedMotion {
            translation: [out[0], out[1], out[2]],
            rotation: [out[3], out[4], out[5]],
        }
    }

    /// Button state in SpaceOrb order (A–F).
    pub fn key_event(&self) -> OrbotronKeyEvent {
        OrbotronKeyEvent { buttons: self.buttons }
    }
}

/// Button state of an Orbotron. Indices 0–5 are SpaceOrb buttons A–F.
///
/// A and B are only visible together with one of C–F: the adapter sends
/// nothing while A or B is the only button held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OrbotronKeyEvent {
    /// Raw button bits as sent by the adapter.
    pub buttons: u16,
}

impl OrbotronKeyEvent {
    pub fn a(&self) -> bool { self.pressed(0) }
    pub fn b(&self) -> bool { self.pressed(1) }
    pub fn c(&self) -> bool { self.pressed(2) }
    pub fn d(&self) -> bool { self.pressed(3) }
    pub fn e(&self) -> bool { self.pressed(4) }
    pub fn f(&self) -> bool { self.pressed(5) }
}

impl ButtonState for OrbotronKeyEvent {
    fn pressed(&self, i: usize) -> bool {
        let b = self.buttons;
        match i {
            0 => b & SHIFT_A_GROUPS != 0,
            1 => b & SHIFT_B_GROUPS != 0,
            // C–F: the same position in any of the four groups.
            2..=5 => b & (0x1111 << (i - 2)) != 0,
            _ => false,
        }
    }
    fn count(&self) -> usize { 6 }
}

/// A connected Orbotron, opened through HID.
pub struct Orbotron {
    dev: hidapi::HidDevice,
}

/// One Orbotron found by [`Orbotron::list`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrbotronInfo {
    /// Platform HID path; pass to [`Orbotron::open`].
    pub path: CString,
    pub serial_number: Option<String>,
}

/// On macOS, the first `HidApi::new()` attaches hidapi's global IOHIDManager
/// to the run loop of the calling thread, and hidapi never detaches it. If
/// that thread exits, the next enumeration crashes in `CFRunLoopAddSource`.
/// So do the first init on a thread that never exits.
#[cfg(target_os = "macos")]
fn init_hidapi_on_persistent_thread() {
    use std::sync::{OnceLock, mpsc};
    static INIT: OnceLock<()> = OnceLock::new();
    INIT.get_or_init(|| {
        let (tx, rx) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("hidapi-runloop".into())
            .spawn(move || {
                // An error here is not fatal: the caller's own `HidApi::new()`
                // tries again and returns the error.
                let _ = hidapi::HidApi::new();
                let _ = tx.send(());
                loop {
                    std::thread::park();
                }
            });
        if spawned.is_ok() {
            let _ = rx.recv();
        }
    });
}

fn hid_api() -> Result<hidapi::HidApi, Error> {
    #[cfg(target_os = "macos")]
    init_hidapi_on_persistent_thread();
    let api = hidapi::HidApi::new()?;
    // On macOS hidapi seizes the device by default. The Orbotron also has a
    // keyboard collection, and macOS refuses to let an app seize a keyboard
    // ("privilege violation"). A shared open is enough to read reports.
    #[cfg(target_os = "macos")]
    api.set_open_exclusive(false);
    Ok(api)
}

impl Orbotron {
    /// List the joystick interface of every connected Orbotron.
    pub fn list() -> Result<Vec<OrbotronInfo>, Error> {
        let api = hid_api()?;
        Ok(api
            .device_list()
            .filter(|d| {
                d.vendor_id() == ORBOTRON_VID
                    && d.product_id() == ORBOTRON_PID
                    && d.usage_page() == USAGE_PAGE_GENERIC_DESKTOP
                    && d.usage() == USAGE_JOYSTICK
            })
            .map(|d| OrbotronInfo {
                path: d.path().to_owned(),
                serial_number: d.serial_number().map(str::to_owned),
            })
            .collect())
    }

    /// Open the Orbotron at the HID `path` given by [`Orbotron::list`].
    pub fn open(path: &std::ffi::CStr) -> Result<Self, Error> {
        let dev = hid_api()?.open_path(path)?;
        Ok(Orbotron { dev })
    }

    /// Open the first Orbotron found.
    pub fn first() -> Result<Self, Error> {
        let info = Self::list()?.into_iter().next().ok_or(Error::NoDeviceFound)?;
        Self::open(&info.path)
    }

    /// Decoded joystick reports. Blocks until a report comes; other report
    /// IDs are skipped.
    pub fn reports(&mut self) -> impl Iterator<Item = Result<OrbotronReport, io::Error>> + '_ {
        let mut buf = [0u8; 64];
        std::iter::from_fn(move || loop {
            match self.dev.read(&mut buf) {
                Err(e) => return Some(Err(io::Error::other(e))),
                Ok(n) => {
                    if let Some(r) = OrbotronReport::parse(&buf[..n]) {
                        return Some(Ok(r));
                    }
                }
            }
        })
    }
}

impl SixDofDevice for Orbotron {
    fn device_id(&self) -> &'static str { "Orbotron" }

    fn events(&mut self) -> Box<dyn Iterator<Item = Result<DeviceEvent, io::Error>> + '_> {
        let mut buf = [0u8; 64];
        let mut last: Option<OrbotronReport> = None;
        // A button change gives two events (buttons, then motion); hold the
        // second one here for the next call.
        let mut pending: Option<DeviceEvent> = None;
        // After a read error (for example, the adapter was unplugged) the
        // stream ends, so callers do not spin on a dead device.
        let mut failed = false;
        Box::new(std::iter::from_fn(move || {
            if failed {
                return None;
            }
            if let Some(e) = pending.take() {
                return Some(Ok(e));
            }
            loop {
                let n = match self.dev.read_timeout(&mut buf, REPEAT_INTERVAL_MS) {
                    Ok(n) => n,
                    Err(e) => {
                        failed = true;
                        return Some(Err(io::Error::other(e)));
                    }
                };
                if n == 0 {
                    // No change: repeat the last motion, so that a held
                    // deflection keeps moving the caller.
                    match last {
                        Some(r) => return Some(Ok(DeviceEvent::Motion(r.motion()))),
                        None => continue,
                    }
                }
                let Some(report) = OrbotronReport::parse(&buf[..n]) else { continue };
                let buttons_changed = last.is_none_or(|l| l.buttons != report.buttons);
                last = Some(report);
                let motion = DeviceEvent::Motion(report.motion());
                if buttons_changed {
                    pending = Some(motion);
                    return Some(Ok(DeviceEvent::Button(Box::new(report.key_event()))));
                }
                return Some(Ok(motion));
            }
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a report from centred axis values and button bits.
    fn report(buttons: u16, axes: [i16; 6]) -> [u8; REPORT_LEN] {
        let mut bits: u64 = 0;
        for (i, a) in axes.iter().enumerate() {
            bits |= (((*a as i32 + 512) as u64) & 0x3ff) << (i * 10);
        }
        let mut r = [0u8; REPORT_LEN];
        r[0] = JOYSTICK_REPORT_ID;
        r[1..3].copy_from_slice(&buttons.to_le_bytes());
        r[3..11].copy_from_slice(&bits.to_le_bytes());
        r
    }

    #[test]
    fn parse_captured_report() {
        // Captured from a real Orbotron 9001v4.
        let raw = [0x03, 0x02, 0x00, 0x01, 0x04, 0xf0, 0xbf, 0x83, 0x10, 0xee, 0x08];
        let r = OrbotronReport::parse(&raw).unwrap();
        assert_eq!(r.buttons, 0b10);
        assert_eq!(r.axes, [-511, -511, 511, 14, 16, 59]);
    }

    #[test]
    fn parse_round_trip() {
        let axes = [-512, 511, 0, -1, 1, 300];
        let r = OrbotronReport::parse(&report(0xa5a5, axes)).unwrap();
        assert_eq!(r.buttons, 0xa5a5);
        assert_eq!(r.axes, axes);
    }

    #[test]
    fn parse_rejects_other_report_ids_and_short_reports() {
        let mut r = report(0, [0; 6]);
        r[0] = 2; // mouse report
        assert_eq!(OrbotronReport::parse(&r), None);
        assert_eq!(OrbotronReport::parse(&report(0, [0; 6])[..10]), None);
    }

    #[test]
    fn motion_dead_zone_and_scale() {
        let r = OrbotronReport { buttons: 0, axes: [3, -5, 6, 511, -512, 200] };
        let m = r.motion();
        let all = [m.translation, m.rotation].concat();
        for (i, (src, sign)) in AXIS_MAP.iter().enumerate() {
            let expect = match r.axes[*src] {
                v if (v as i32).abs() <= DEAD_ZONE => 0.0,
                v => (v as f32 / 511.0).clamp(-1.0, 1.0) * sign,
            };
            assert_eq!(all[i], expect, "output axis {i}");
        }
        assert!(all.iter().all(|v| (-1.0..=1.0).contains(v)));
    }

    #[test]
    fn measured_motions_map_to_serial_device_frame() {
        // (report axes for one measured motion, output index, expected sign)
        let cases: [([i16; 6], usize, f32); 6] = [
            ([400, 0, 0, 0, 0, 0], 0, 1.0),   // push right → +tx
            ([0, 0, -511, 0, 0, 0], 1, 1.0),  // lift → +ty
            ([0, -511, 0, 0, 0, 0], 2, 1.0),  // push away → +tz
            ([0, 0, 0, -511, 0, 0], 3, -1.0), // tilt forward → −rx
            ([0, 0, 0, 0, 0, 511], 4, 1.0),   // twist clockwise from top → +ry
            ([0, 0, 0, 0, -511, 0], 5, -1.0), // roll right → −rz
        ];
        for (axes, out, sign) in cases {
            let m = OrbotronReport { buttons: 0, axes }.motion();
            let all = [m.translation, m.rotation].concat();
            assert!(all[out] * sign > 0.5, "output {out}: {all:?}");
        }
    }

    #[test]
    fn button_mapping() {
        let k = |buttons| OrbotronKeyEvent { buttons };
        let pressed = |k: OrbotronKeyEvent| -> Vec<usize> {
            (0..k.count()).filter(|&i| k.pressed(i)).collect()
        };
        assert_eq!(pressed(k(0)), Vec::<usize>::new());
        assert_eq!(pressed(k(1 << 0)), [2]); // C
        assert_eq!(pressed(k(1 << 3)), [5]); // F
        assert_eq!(pressed(k(1 << 4)), [0, 2]); // A + C
        assert_eq!(pressed(k(1 << 5)), [0, 3]); // A + D
        assert_eq!(pressed(k(1 << 8)), [1, 2]); // B + C
        assert_eq!(pressed(k(1 << 10)), [1, 4]); // B + E
        assert_eq!(pressed(k(1 << 15)), [0, 1, 5]); // A + B + F
        assert_eq!(pressed(k((1 << 8) | (1 << 10))), [1, 2, 4]); // B + C + E
        let ac = k(1 << 4);
        assert!(ac.a() && ac.c() && !ac.b() && !ac.d());
    }
}
