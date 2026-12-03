# spaceball-rs

> _Rust library for Spaceball and SpaceOrb 360 six-degrees-of-freedom input devices._

`spaceball-rs` gives Rust applications one device-agnostic interface to the vintage Spaceball 1003/2003/3003 and SpaceOrb 360 3D controllers. Connect a device through a USB-serial adapter, or connect a SpaceOrb 360 through an Orbotron 9001 USB adapter. Call `first()`, `probe(path)` or `list_devices()`, then read a stream of normalized `DeviceEvent` values. The same code works with all of these devices. Motion is pre-scaled to `[-1.0, 1.0]` per second, so you can integrate position in one line: `pos += motion.translation * dt`. The library is tested on macOS only.

> **Status:** Experimental / proof-of-concept — use at your own risk. APIs can change at any time.

---

## Table of Contents

- [Features](#features)
- [Prerequisites](#prerequisites)
- [Installation](#installation)
- [Quick Start](#quick-start)
- [API](#api)
- [Examples](#examples)
- [Known Limitations](#known-limitations)
- [Contributing](#contributing)
- [License](#license)

---

## Features

- **Unified `SixDofDevice` trait** — the same event loop works for Spaceball, SpaceOrb and Orbotron. You can change the hardware and keep the application code.
- **Auto-detection** — `probe(path)` identifies the device type. `first()` and `find()` scan all serial ports.
- **Device menus** — `list_devices()` returns every serial device and (with the `hid` feature) every Orbotron as a `DeviceInfo`. Each `DeviceInfo` has a `label()` for a menu line and an `open()` method.
- **Normalized motion** — all devices give `NormalizedMotion { translation: [f32;3], rotation: [f32;3] }` in `[-1.0, 1.0]` per second, in one shared axis frame.
- **Generic buttons** — `DeviceEvent::Button` carries a `ButtonState` with `pressed(i)`, `count()` and `any_pressed()`.
- **`InputMode` scaling** — `process(&motion, &mode)` applies the `ObjectManipulation` or `CameraControl` sensitivity presets and gives a `ScaledMotion` that is ready to integrate.
- **Raw packet access** — `packets_with_bytes()` on `Spaceball` and `SpaceOrb` gives the decoded packets together with the wire bytes, for diagnostics.
- **Orbotron 9001 USB adapter** (optional `hid` feature) — a SpaceOrb 360 behind an Orbotron 9001 shows as a USB HID joystick. `Orbotron` reads it and gives the same `NormalizedMotion` as the serial SpaceOrb.

---

## Prerequisites

- **Rust**: edition 2024 (stable 1.85 or later)
- **Hardware**, one or more of:
  - Spaceball 1003, 2003 or 3003 through a USB-serial adapter
  - SpaceOrb 360 through a USB-serial adapter
  - SpaceOrb 360 through an Orbotron 9001 USB adapter (VID `0x1d50`, PID `0x6067`; needs the `hid` feature)

You do not need system libraries. `serialport` does the serial I/O, and `hidapi` (with `hid`) uses the HID support of the operating system.

---

## Installation

This crate is not yet published to crates.io. Add it from source:

```toml
# Cargo.toml
[dependencies]
spaceball-rs = { path = "../spaceball-rs" }
```

Or through git:

```toml
[dependencies]
spaceball-rs = { git = "https://github.com/PeteRichardson/spaceball-rs.git" }
```

For a SpaceOrb on an Orbotron 9001 USB adapter, enable the `hid` feature. It adds the `hidapi` dependency:

```toml
[dependencies]
spaceball-rs = { path = "../spaceball-rs", features = ["hid"] }
```

### Build from source

```sh
git clone https://github.com/PeteRichardson/spaceball-rs.git
cd spaceball-rs
cargo build
cargo build --features hid
```

---

## Quick Start

<!-- 🖊 TODO: Add a screenshot or GIF of sbprobe list / sbdump output here.
<p align="center">
  <img src="docs/images/demo.gif" alt="sbprobe watch demo" width="700">
</p>
-->

```rust
use spaceball_rs::{first, DeviceEvent, InputMode, process};
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut device = first()?;           // auto-detect a serial Spaceball or SpaceOrb
    let mode = InputMode::object_manipulation_default();
    let mut last = Instant::now();
    let mut pos = [0.0f32; 3];

    for event in device.events() {
        match event? {
            DeviceEvent::Motion(m) => {
                let dt = last.elapsed().as_secs_f32();
                last = Instant::now();
                let scaled = process(&m, &mode);
                for i in 0..3 {
                    pos[i] += scaled.translation[i] * dt;
                }
                println!("pos: {pos:?}");
            }
            DeviceEvent::Button(b) => {
                if b.any_pressed() {
                    pos = [0.0; 3];
                }
            }
        }
    }
    Ok(())
}
```

To let the user select a device, including an Orbotron:

```rust
let devices = spaceball_rs::list_devices();
for (i, d) in devices.iter().enumerate() {
    println!("{i}: {}", d.label());
}
let mut device = devices[0].open()?;   // Box<dyn SixDofDevice>
```

---

## API

There is no published API documentation. Run `cargo doc --open --features hid` for the local rustdoc.

### Device discovery

| Function | Description |
|----------|-------------|
| `spaceball_rs::probe(path: &str)` | Open one serial port and auto-detect the device type. Returns `Box<dyn SixDofDevice>`. |
| `spaceball_rs::first()` | Scan all USB-serial ports and return the first device that it recognizes |
| `spaceball_rs::find()` | Scan all USB-serial ports and return every device that it recognizes |
| `spaceball_rs::list_devices()` | Every connected device as a `DeviceInfo` (serial, and Orbotron with `hid`). Call `.label()` for a menu line and `.open()` to use it. |
| `Spaceball::probe(path)` / `SpaceOrb::probe(path)` | Open `path` and make sure that the given device type is attached |
| `Spaceball::open(path)` / `SpaceOrb::open(path)` | Open `path` without a probe |
| `Orbotron::list()` / `Orbotron::open(path)` / `Orbotron::first()` | (`hid` feature) Find and open Orbotron 9001 adapters on USB |

`probe`, `first` and `find` do not look at USB HID devices. Use `list_devices()` to see both kinds.

### `SixDofDevice` trait

```rust
pub trait SixDofDevice: Send {
    fn device_id(&self) -> &'static str;   // "Spaceball", "SpaceOrb", ...
    fn events(&mut self) -> Box<dyn Iterator<Item = Result<DeviceEvent, io::Error>> + '_>;
}
```

### Event types

```rust
pub enum DeviceEvent {
    Motion(NormalizedMotion),
    Button(Box<dyn ButtonState + Send>),
}

pub struct NormalizedMotion {
    pub translation: [f32; 3],   // [-1.0, 1.0] per second
    pub rotation:    [f32; 3],   // [-1.0, 1.0] per second
}

pub trait ButtonState {
    fn pressed(&self, index: usize) -> bool;
    fn count(&self) -> usize;
    fn any_pressed(&self) -> bool;
}
```

The axis frame is +x right, +y up, +z away from the user. A clockwise twist (seen from the top) is +y rotation.

### `InputMode` and `process`

```rust
let mode = InputMode::object_manipulation_default(); // translation_scale=3.0, rotation_scale=2.0
let mode = InputMode::camera_control_default();      // translation_scale=5.0, rotation_scale=1.5

let scaled: ScaledMotion = process(&normalized_motion, &mode);
// scaled.translation is in world units/s, scaled.rotation is in rad/s.
// Accumulate as: pos += scaled.translation * dt
```

### Raw packet access

```rust
// Spaceball — CR-terminated packets with ^-escape encoding
for result in device.packets_with_bytes() {
    let rp = result?;   // RawPacket<SpaceballPacket>
    println!("wire: {:?}  packet: {:?}", rp.raw, rp.packet);
}

// SpaceOrb — packets bounded by the next header byte, with an XOR checksum byte
for result in device.packets_with_bytes() {
    let rp = result?;   // RawPacket<SpaceOrbPacket>
    println!("wire: {:?}  packet: {:?}", rp.raw, rp.packet);
}
```

`packets()` gives the decoded packets without the wire bytes.

### Orbotron 9001 (`hid` feature)

- **Repeated motion.** The Orbotron sends a HID report only when a value changes. `Orbotron::events()` sends the last motion again every 16 ms while no new report comes. Thus a held deflection continues to move the caller, the same as with the serial SpaceOrb.
- **Buttons.** The adapter uses buttons A and B as shift keys for C–F. A or B alone sends no button bit. `OrbotronKeyEvent::pressed` decodes the 16 report bits back to buttons A–F.
- **Raw reports.** `Orbotron::reports()` gives the decoded `OrbotronReport` values (16 button bits and six 10-bit axes).
- **macOS.** The device is opened in shared mode, because the Orbotron also has a keyboard interface and macOS does not let an app take exclusive control of a keyboard. hidapi starts on its own thread that does not stop, so you can list and open devices from any thread.

### Threading pattern

Move the device into a background thread and share the state through `Arc<Mutex<_>>`:

```rust
let mut device = spaceball_rs::first()?;
let state = Arc::new(Mutex::new(MyState::default()));
let state_bg = Arc::clone(&state);

std::thread::spawn(move || {
    for event in device.events() { /* update state_bg */ }
});
```

---

## Examples

### `sbprobe` — port scanner and device monitor

```sh
# List all USB-serial ports and identify the attached devices
cargo run --example sbprobe list

# Print a line for each device connect/disconnect (runs until Ctrl-C)
cargo run --example sbprobe watch
```

`list` output columns: Device · Product · Manufacturer · Serial · Port

`watch` output format: `[elapsed_s]  connected/disconnected  device  product  manufacturer  serial  port`

### `sbdump` — timestamped packet and event dump

```sh
# Auto-detect the device on the first port
cargo run --example sbdump

# Show the wire bytes next to each decoded packet
cargo run --example sbdump -- --hex /dev/cu.usbserial-0001

# Show normalized DeviceEvent values in place of packets
cargo run --example sbdump -- --events

# Skip detection: --spaceorb or --spaceball needs a PATH
cargo run --example sbdump -- --spaceorb /dev/cu.usbserial-0001
```

Usage: `sbdump [PATH] [--spaceorb | --spaceball] [--hex] [-e | --events]`

### `packetdump` — decoded packet stream

```sh
# Default: Spaceball on the first available port
cargo run --example packetdump

# SpaceOrb on a specific port
cargo run --example packetdump spaceorb /dev/cu.usbserial-0001
```

### `hexdump` — raw wire bytes

```sh
cargo run --example hexdump
cargo run --example hexdump spaceorb /dev/cu.usbserial-0001
```

### `cube` — 3D cube rendered with `three-d`

```sh
cargo run --example cube
cargo run --example cube /dev/cu.usbserial-0001
```

Rotate and translate a 3D cube in real time. Push button 1 to reset the view.

### Asteroids 3D

The Bevy Asteroids game that was the `asteroids3d` example is now a separate project, `asteroids3d`. It uses this crate with `features = ["hid"]` and has an in-game menu where you select a serial Spaceball/SpaceOrb or an Orbotron.

<!-- 🖊 TODO: Link the asteroids3d repository when it is on GitHub. -->

---

## Known Limitations

- **Tested on macOS only** — `candidate_ports()` removes `/dev/tty.*` (macOS dial-in ports that block on DCD) and keeps `/dev/cu.*` and the Linux `ttyUSB*`/`ttyACM*` ports. The code is not tested on Linux or Windows, and there is no CI.
- **Serial devices need USB-serial adapters** — the auto-scan ignores Bluetooth, PCI and unknown port types.
- **Some adapters ignore RTS/DTR** — `open()` asserts RTS (and DTR for the SpaceOrb, which uses these lines as power). The library accepts adapters that return `EINVAL` for modem control, but the device behavior then depends on the adapter.
- **Orbotron buttons A and B do not work alone** — the adapter uses them only as shift keys for C–F.
- **The Orbotron axis frame was checked against one application** — the signs of z translation and y rotation were tuned in asteroids3d to agree with a serial device.
- **No crates.io release** — install from git or a local path. See [Installation](#installation).

<!-- 🖊 TODO: Review and expand — check open issues for other known limitations. -->

---

## Contributing

Contributions are welcome.

```sh
git clone https://github.com/PeteRichardson/spaceball-rs.git
cd spaceball-rs
cargo test
cargo test --features hid
cargo check --examples
```

Protocol references: `docs/sbprotocol.txt` (Spaceball), `docs/orb_protocol.txt` (SpaceOrb 360).

Please open an issue before you start a large change.

---

## License

Licensed under the **MIT License**. See [LICENSE](LICENSE) for details.
