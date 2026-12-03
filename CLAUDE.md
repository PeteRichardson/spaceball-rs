# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Commands

```bash
# Build the library
cargo build

# Check without building (fast)
cargo check
cargo check --examples

# Run tests (the hid feature adds the Orbotron module)
cargo test
cargo test --features hid

# Run an example
cargo run --example packetdump [spaceorb] [/dev/cu.usbserial-...]
cargo run --example hexdump    [spaceorb] [/dev/cu.usbserial-...]
cargo run --example cube       [/dev/cu.usbserial-...]
cargo run --example sbprobe list
cargo run --example sbprobe watch
```

## Architecture

`spaceball-rs` is a Rust library supporting two 6DOF input devices over serial port, and the SpaceOrb 360 through an Orbotron 9001 USB adapter (`hid` feature).

**`src/lib.rs`** — thin hub. Defines shared types (`Error`, `NormalizedMotion`, `ButtonState`, `DeviceEvent`) and two traits:
- `SixDofDevice` — object-safe trait with `events()` returning a normalized `DeviceEvent` stream. Both devices implement it. Use `probe(path)`, `find()`, or `first()` to get a `Box<dyn SixDofDevice>` without knowing the device type.
- `Probeable` — gives concrete types `find()` and `first()` for free. Implement one method (`probe(path)`) per device; port scanning comes from the default impls.

Free functions: `probe(path)` auto-detects the device on a specific port; `find()` and `first()` scan all serial ports. `list_devices()` returns `DeviceInfo` values (serial devices, plus Orbotrons with the `hid` feature) with `label()` and `open()` — use it for device menus.

**`src/spaceball.rs`** — Spaceball 1003/2003/3003. CR-terminated packets with `^`-escape encoding. `SpaceballBallEvent` carries 16-bit displacement deltas + period; `SpaceballKeyEvent` has 8 buttons + pick. `open()` sends the initialization sequence.

**`src/spaceorb.rs`** — SpaceOrb 360. Packets bounded by the next header byte (top bit = 0) or `\r`. Each packet ends with an XOR checksum byte. `SpaceOrbBallEvent` carries decoded 10-bit force/torque values (±511); `SpaceOrbKeyEvent` has 6 buttons (A–F, named accessors `.a()`–`.f()`) + rezero. `open()` asserts RTS + DTR (power lines).

**`src/orbotron.rs`** (cargo feature `hid`, uses `hidapi`) — SpaceOrb 360 through an Orbotron 9001 USB adapter (VID 0x1d50, PID 0x6067). Reads the joystick collection: report ID 3, 16 button bits, six 10-bit axes (X, Y, Z, Rx, Slider, Rz; centre 512). `AXIS_MAP` maps them to the serial SpaceOrb frame; Buttons A and B are shift keys in the adapter (alone they send no bit); bits 0–3 are C–F, bits 4–7 A+C–F, 8–11 B+C–F, 12–15 A+B+C–F, decoded in `OrbotronKeyEvent::pressed`. The adapter reports only on change, so `events()` repeats the last motion every 16 ms. On macOS it opens the device non-exclusively (exclusive open fails with "privilege violation" because the adapter also has a keyboard collection).

**Normalization (`SixDofDevice::events()`):** both devices yield `NormalizedMotion { translation: [f32;3], rotation: [f32;3] }` scaled to [-1, 1] per second. Apply as `pos += motion.translation * dt`. Spaceball uses the `period` field to convert deltas to rates; SpaceOrb divides force by 511.

**Threading pattern:** move the `Box<dyn SixDofDevice>` (or concrete device) to a background thread; call `events()` or `packets()` there and share state via `Arc<Mutex<_>>`.

**Examples:**
- `packetdump.rs` / `hexdump.rs` — diagnostic. Pass `spaceorb` as first arg to select device (default: spaceball). Pass port path as second arg.
- `cube.rs` — 3D cube with `three-d`. Calls `probe(path)` or `first()` automatically.

The Asteroids game is now a separate project (`../asteroids3d`) that depends on this crate with `features = ["hid"]`.

**Protocol reference:** `docs/sbprotocol.txt` (Spaceball), `docs/orb_protocol.txt` (SpaceOrb 360).
