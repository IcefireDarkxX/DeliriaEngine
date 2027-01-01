# DeliriaEngine

DeliriaEngine is a custom, native 3D game-engine foundation written in Rust with embedded Lua gameplay scripting. It uses a hand-written `wgpu` renderer and `winit` window/event loop; it does not wrap Bevy or another game engine.

## Current capabilities

- Cross-platform GPU surface setup and resize handling.
- Instanced 3D cube rendering with a depth buffer, perspective camera, directional diffuse lighting, and configurable multisample antialiasing.
- A small scene world with stable entity IDs and transforms.
- Fixed-timestep gravity, oriented-box collision detection, iterative contact solving, mass-weighted impulses, angular inertia, configurable restitution/friction, sweep-and-prune broadphase, and swept-SAT continuous collision detection for linear motion.
- Kira-backed audio output with cached sound assets, non-spatial playback, 3D emitters, distance attenuation, and a movable/orientable listener.
- Embedded Lua 5.4 scripts that spawn colored cubes and update their rotations.
- Error propagation for invalid scene commands, script errors, window setup, and GPU failures.

This is a working engine foundation, not a claim of feature parity with mature engines. Physics is limited to unit-cube rigid bodies. Continuous collision detection sweeps translation over each fixed step; rotation during a sweep is approximated by conservative broadphase bounds and is not solved with rotational time-of-impact. The broadphase uses sweep-and-prune on one axis, so densely overlapping scenes can still require quadratic work. Arbitrary collider shapes, angular damping, and torque-driven angular acceleration are not implemented. Asset/model loading, a general-purpose ECS, editor, input mapping, and production PBR/shadowing are not implemented yet.

## Requirements

- Rust 1.88 or newer.
- A graphics adapter and driver supported by `wgpu`.
- On Linux, the system development libraries required by `winit` (X11 or Wayland).
- On Linux, ALSA development files are required to build Kira's native audio backend, and a supported output device is required at runtime.

Lua 5.4 is built from the vendored source by `mlua`; a separate Lua installation is not required.

## Run

```sh
cargo run
```

The demo loads `assets/scripts/main.lua`, which creates and animates a blue cube. Edit that file to change the scene.

## Antialiasing

The renderer uses multisample antialiasing (MSAA) with a default request of 4 samples. Configure the requested quality through `EngineConfig`:

```rust
let config = EngineConfig {
    msaa_sample_count: 8,
    ..EngineConfig::default()
};
run(config)?;
```

Valid requests are `1` (off), `2`, `4`, `8`, or `16`. At startup, the renderer checks the surface color and depth formats and selects the highest common supported sample count that does not exceed the request; it falls back to single-sample rendering when MSAA resolve or compatible depth sampling is unavailable. The multisample color/depth targets are recreated on window resize.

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

## Physics API

Spawned cubes are static by default. Change body type to `"dynamic"` to enable gravity and collision response; static bodies do not move. Dynamic cube bodies have unit mass by default. Physics advances at a fixed 60 Hz with a bounded number of catch-up steps per frame and iterates contact resolution to improve stack stability. Collisions can spin bodies; cubes use the unit-cube inertia tensor scaled by mass.

- `engine.set_body_type(id, "static" | "dynamic")` selects whether a cube is immovable or simulated.
- `engine.set_velocity(id, x, y, z)` sets the velocity in world units per second; the entity must be dynamic.
- `engine.set_angular_velocity(id, x, y, z)` sets the angular velocity in radians per second; the entity must be dynamic.
- `engine.set_physics_material(id, mass, restitution, friction)` sets a positive mass and restitution/friction coefficients in the inclusive range `0..=1`.

The demo creates a static floor and a dynamic cube that falls onto it.

## Audio API

The engine uses Kira with its native `cpal` output backend. It creates one listener at the origin. Buffered sounds are decoded and cached in memory by canonical file path; streamed sounds keep a path and decode during playback. Audio paths are resolved relative to the process working directory, and playback/listener/emitter commands are applied on the main engine thread.

```lua
engine.load_sound("bell", "assets/audio/bell.wav")
engine.create_audio_bus("music", -6, "reverb", 0.4)
engine.load_streaming_sound("theme", "assets/audio/theme.ogg")
engine.play_streaming_on_bus("theme", "music")
engine.create_audio_emitter(1, 0, 0, -4)
engine.play_spatial_sound(1, "bell")
engine.play_audio_sequence("music", 120, {
    { sound = "bell", beat = 0 },
    { sound = "bell", beat = 4 }
})

return {
    update = function(dt)
        -- Position in world units; yaw, pitch, and roll are radians.
        engine.set_audio_listener(0, 0, 0, 0, 0, 0)
        engine.set_audio_emitter_position(1, 0, 0, -4)
    end
}
```

- `engine.load_sound(name, path)` decodes and caches a WAV, Ogg Vorbis, or MP3 sound.
- `engine.play_sound(name)` plays a cached sound without spatialization.
- `engine.load_streaming_sound(name, path)` registers a path-backed WAV, Ogg Vorbis, or MP3 asset; `engine.play_streaming_on_bus(name, bus)` streams it through a bus.
- `engine.reload_sound(name)` reloads a registered asset. Buffered aliases share the refreshed cache entry.
- `engine.unload_sound(name)` removes an alias and releases its decoded buffer when no other alias uses that file.
- `engine.create_audio_bus(name, volume_db, effect, amount)` creates a mixer bus. Effects are `none`, `reverb` (feedback `0..=0.95`), `delay` (seconds `0.01..=2`), or `low_pass` (cutoff Hz `20..=20000`).
- `engine.set_audio_bus_volume(name, volume_db)` changes bus gain (`-80..=24` dB); `engine.pause_audio_bus(name)` and `engine.resume_audio_bus(name)` suspend or resume that bus.
- `engine.play_sound_on_bus(sound, bus)` routes a buffered sound to a bus.
- `engine.play_audio_sequence(bus, bpm, events)` schedules registered sounds on beat boundaries. Each event is `{ sound = "asset_name", beat = integer }`; events may reference buffered or streamed sounds.
- `engine.create_audio_emitter(id, x, y, z)` creates a spatial audio source.
- `engine.set_audio_emitter_position(id, x, y, z)` moves an emitter.
- `engine.play_spatial_sound(id, name)` plays a cached sound through an emitter.
- `engine.set_audio_listener(x, y, z, yaw, pitch, roll)` updates the listener; the default forward direction is negative Z and up is positive Y.

Unknown sound names or emitter IDs and audio-device initialization failures are reported as errors rather than silently ignored.

## Verify

```sh
cargo fmt --check
cargo test
cargo clippy --all-targets -- -D warnings
```
