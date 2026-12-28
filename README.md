# DeliriaEngine

DeliriaEngine is a custom, native 3D game-engine foundation written in Rust with embedded Lua gameplay scripting. It uses a hand-written `wgpu` renderer and `winit` window/event loop; it does not wrap Bevy or another game engine.

## Current capabilities

- Cross-platform GPU surface setup and resize handling.
- Instanced 3D cube rendering with a depth buffer, perspective camera, and directional diffuse lighting.
- A small scene world with stable entity IDs and transforms.
- Embedded Lua 5.4 scripts that spawn colored cubes and update their rotations.
- Error propagation for invalid scene commands, script errors, window setup, and GPU failures.

This is a working engine foundation, not a claim of feature parity with mature engines. Asset/model loading, a general-purpose ECS, editor, input mapping, audio, physics, and production PBR/shadowing are not implemented yet.

## Requirements

- Rust 1.88 or newer.
- A graphics adapter and driver supported by `wgpu`.
- On Linux, the system development libraries required by `winit` (X11 or Wayland).

Lua 5.4 is built from the vendored source by `mlua`; a separate Lua installation is not required.

## Run

```sh
cargo run
```

The demo loads `assets/scripts/main.lua`, which creates and animates a blue cube. Edit that file to change the scene.

## Lua API

Scripts run once when the engine starts and must return a table containing `update(dt)`, where `dt` is the frame delta in seconds:

```lua
local cube = engine.spawn_cube(0, 0, 0, 1, 0.2, 0.1)

return {
    update = function(dt)
        engine.set_rotation(cube, 0, dt, 0)
    end
}
```

- `engine.spawn_cube(x, y, z, r, g, b)` creates a unit cube and returns its entity ID.
- `engine.set_rotation(id, x, y, z)` sets its XYZ Euler rotation in radians.

The Lua bridge queues scene changes and applies them on the Rust side once per frame; scripts do not access GPU state or Rust memory directly.

## Verify

```sh
cargo fmt --check
cargo test
cargo clippy --all-targets -- -D warnings
```
