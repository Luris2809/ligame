# rig Engine (v0.1)

A microkernel game engine architecture built around a tiny language-agnostic NDJSON/TCP state bus (`rig-core`), a package/process CLI (`rig`), and single-responsibility external packages.

See [SPEC.md](./SPEC.md) for the full specification.

## Repository Layout

- `core/` — Rust workspace containing `rig-proto`, `rig-core`, and `rig-cli` (`rig` binary)
- `packages/` — Standalone starter packages (Rust, Python, Node.js + Three.js)
  - `clock-fixed` — Emits `sys.tick` at 60Hz
  - `input-kbd` — Converts `sys.key` events into `std.input.axis.v1`
  - `move-3d` — Integrates `std.input.axis.v1` + `sys.tick` into `std.transform.v1`
  - `cam-follow` — Tracks `cam.target` and updates `std.transform.v1` and `std.camera.v1`
  - `view-3d-web` — Browser 3D renderer (Three.js + WebSocket) and keyboard input emitter
- `examples/walk-3d/` — 3D walking demo wiring all 5 starter packages

## Build & Install Core

```bash
cd core
cargo test
cargo install --path rig-core --force
cargo install --path rig-cli --force
```

Pre-build starter package binaries/dependencies:

```bash
(cd packages/clock-fixed && cargo build)
(cd packages/move-3d && cargo build)
(cd packages/view-3d-web && npm install)
```

## Quick Start

```bash
cd examples/walk-3d
rig check
rig up
```

Open `http://localhost:8080` in a browser and move with `W`/`A`/`S`/`D`.

From another terminal:

```bash
rig inspect
rig set player std.transform.v1 '{"pos":[3,0.5,-3],"rot":[0,0,0],"scale":[1,1,1]}'
rig emit sys.key '{"code":"KeyW","down":true}'
```

## CLI Summary

- `rig init [dir]` — Initialize a new `rig.toml` project
- `rig add <source>` — Add a package (`path:<dir>`, `git:<url>[#<ref>]`, or registry name)
- `rig rm <name>` — Remove a package and update `rig.lock`
- `rig ls` — List installed packages, capabilities, and contracts
- `rig check` — Verify capabilities, contract wiring, and runtime commands
- `rig up` — Start `rig-core`, seed initial entities, and launch package processes
- `rig inspect` — Print the live world state JSON
- `rig set <entity> <comp> <json>` — Update a component in the live store
- `rig emit <topic> <json>` — Inject a transient event into the live bus
