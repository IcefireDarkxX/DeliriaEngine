use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use anyhow::{Context, Result};
use glam::{EulerRot, Quat, Vec3};
use mlua::{Error as LuaError, Function, Lua, Table, Value};

use crate::{
    audio::{AudioCommand, BusEffect, SequenceEvent},
    scene::{BodyType, World},
};

enum SceneCommand {
    SpawnCube {
        id: u32,
        position: Vec3,
        color: [f32; 4],
    },
    SetRotation {
        id: u32,
        euler: Vec3,
    },
    SetBodyType {
        id: u32,
        body_type: BodyType,
    },
    SetVelocity {
        id: u32,
        velocity: Vec3,
    },
    SetAngularVelocity {
        id: u32,
        angular_velocity: Vec3,
    },
    SetPhysicsMaterial {
        id: u32,
        mass: f32,
        restitution: f32,
        friction: f32,
    },
}

pub(crate) struct ScriptRuntime {
    _lua: Lua,
    update: Function,
    commands: Rc<RefCell<Vec<SceneCommand>>>,
    audio_commands: Rc<RefCell<Vec<AudioCommand>>>,
}

impl ScriptRuntime {
    pub fn new(source: &str) -> Result<Self> {
        let lua = Lua::new();
        let commands = Rc::new(RefCell::new(Vec::new()));
        let audio_commands = Rc::new(RefCell::new(Vec::new()));
        let next_entity_id = Rc::new(Cell::new(0_u32));
        let engine = lua.create_table().map_err(lua_error)?;

        let spawn_commands = Rc::clone(&commands);
        let spawn_id = Rc::clone(&next_entity_id);
        engine
            .set(
                "spawn_cube",
                lua.create_function(
                    move |_, (x, y, z, r, g, b): (f32, f32, f32, f32, f32, f32)| {
                        let id = spawn_id.get();
                        let next_id = id
                            .checked_add(1)
                            .ok_or_else(|| mlua::Error::runtime("entity id space exhausted"))?;
                        spawn_id.set(next_id);
                        spawn_commands.borrow_mut().push(SceneCommand::SpawnCube {
                            id,
                            position: Vec3::new(x, y, z),
                            color: [r, g, b, 1.0],
                        });
                        Ok(id)
                    },
                )
                .map_err(lua_error)?,
            )
            .map_err(lua_error)?;

        let rotation_commands = Rc::clone(&commands);
        engine
            .set(
                "set_rotation",
                lua.create_function(move |_, (id, x, y, z): (u32, f32, f32, f32)| {
                    rotation_commands
                        .borrow_mut()
                        .push(SceneCommand::SetRotation {
                            id,
                            euler: Vec3::new(x, y, z),
                        });
                    Ok(())
                })
                .map_err(lua_error)?,
            )
            .map_err(lua_error)?;

        let body_type_commands = Rc::clone(&commands);
        engine
            .set(
                "set_body_type",
                lua.create_function(move |_, (id, body_type): (u32, String)| {
                    let body_type = match body_type.as_str() {
                        "static" => BodyType::Static,
                        "dynamic" => BodyType::Dynamic,
                        _ => {
                            return Err(LuaError::runtime(
                                "body type must be either 'static' or 'dynamic'",
                            ));
                        }
                    };
                    body_type_commands
                        .borrow_mut()
                        .push(SceneCommand::SetBodyType { id, body_type });
                    Ok(())
                })
                .map_err(lua_error)?,
            )
            .map_err(lua_error)?;

        let velocity_commands = Rc::clone(&commands);
        engine
            .set(
                "set_velocity",
                lua.create_function(move |_, (id, x, y, z): (u32, f32, f32, f32)| {
                    velocity_commands
                        .borrow_mut()
                        .push(SceneCommand::SetVelocity {
                            id,
                            velocity: Vec3::new(x, y, z),
                        });
                    Ok(())
                })
                .map_err(lua_error)?,
            )
            .map_err(lua_error)?;

        let angular_velocity_commands = Rc::clone(&commands);
        engine
            .set(
                "set_angular_velocity",
                lua.create_function(move |_, (id, x, y, z): (u32, f32, f32, f32)| {
                    angular_velocity_commands
                        .borrow_mut()
                        .push(SceneCommand::SetAngularVelocity {
                            id,
                            angular_velocity: Vec3::new(x, y, z),
                        });
                    Ok(())
                })
                .map_err(lua_error)?,
            )
            .map_err(lua_error)?;

        let material_commands = Rc::clone(&commands);
        engine
            .set(
                "set_physics_material",
                lua.create_function(
                    move |_, (id, mass, restitution, friction): (u32, f32, f32, f32)| {
                        material_commands
                            .borrow_mut()
                            .push(SceneCommand::SetPhysicsMaterial {
                                id,
                                mass,
                                restitution,
                                friction,
                            });
                        Ok(())
                    },
                )
                .map_err(lua_error)?,
            )
            .map_err(lua_error)?;

        let load_sound_commands = Rc::clone(&audio_commands);
        engine
            .set(
                "load_sound",
                lua.create_function(move |_, (name, path): (String, String)| {
                    load_sound_commands
                        .borrow_mut()
                        .push(AudioCommand::LoadSound { name, path });
                    Ok(())
                })
                .map_err(lua_error)?,
            )
            .map_err(lua_error)?;

        let play_sound_commands = Rc::clone(&audio_commands);
        engine
            .set(
                "play_sound",
                lua.create_function(move |_, name: String| {
                    play_sound_commands
                        .borrow_mut()
                        .push(AudioCommand::PlaySound { name, bus: None });
                    Ok(())
                })
                .map_err(lua_error)?,
            )
            .map_err(lua_error)?;

        let streaming_asset_commands = Rc::clone(&audio_commands);
        engine
            .set(
                "load_streaming_sound",
                lua.create_function(move |_, (name, path): (String, String)| {
                    streaming_asset_commands
                        .borrow_mut()
                        .push(AudioCommand::LoadStreamingSound { name, path });
                    Ok(())
                })
                .map_err(lua_error)?,
            )
            .map_err(lua_error)?;

        let reload_asset_commands = Rc::clone(&audio_commands);
        engine
            .set(
                "reload_sound",
                lua.create_function(move |_, name: String| {
                    reload_asset_commands
                        .borrow_mut()
                        .push(AudioCommand::ReloadSound { name });
                    Ok(())
                })
                .map_err(lua_error)?,
            )
            .map_err(lua_error)?;

        let unload_asset_commands = Rc::clone(&audio_commands);
        engine
            .set(
                "unload_sound",
                lua.create_function(move |_, name: String| {
                    unload_asset_commands
                        .borrow_mut()
                        .push(AudioCommand::UnloadSound { name });
                    Ok(())
                })
                .map_err(lua_error)?,
            )
            .map_err(lua_error)?;

        let create_bus_commands = Rc::clone(&audio_commands);
        engine
            .set(
                "create_audio_bus",
                lua
                    .create_function(
                        move |_,
                              (name, volume_db, effect, effect_amount): (
                            String,
                            f32,
                            String,
                            f32,
                        )| {
                            let effect = BusEffect::parse(&effect)
                                .map_err(|error| LuaError::runtime(error.to_string()))?;
                            create_bus_commands
                                .borrow_mut()
                                .push(AudioCommand::CreateBus {
                                    name,
                                    volume_db,
                                    effect,
                                    effect_amount,
                                });
                            Ok(())
                        },
                    )
                    .map_err(lua_error)?,
            )
            .map_err(lua_error)?;

        let bus_volume_commands = Rc::clone(&audio_commands);
        engine
            .set(
                "set_audio_bus_volume",
                lua.create_function(move |_, (name, volume_db): (String, f32)| {
                    bus_volume_commands
                        .borrow_mut()
                        .push(AudioCommand::SetBusVolume { name, volume_db });
                    Ok(())
                })
                .map_err(lua_error)?,
            )
            .map_err(lua_error)?;

        let pause_bus_commands = Rc::clone(&audio_commands);
        engine
            .set(
                "pause_audio_bus",
                lua.create_function(move |_, name: String| {
                    pause_bus_commands
                        .borrow_mut()
                        .push(AudioCommand::PauseBus { name });
                    Ok(())
                })
                .map_err(lua_error)?,
            )
            .map_err(lua_error)?;

        let resume_bus_commands = Rc::clone(&audio_commands);
        engine
            .set(
                "resume_audio_bus",
                lua.create_function(move |_, name: String| {
                    resume_bus_commands
                        .borrow_mut()
                        .push(AudioCommand::ResumeBus { name });
                    Ok(())
                })
                .map_err(lua_error)?,
            )
            .map_err(lua_error)?;

        let bus_sound_commands = Rc::clone(&audio_commands);
        engine
            .set(
                "play_sound_on_bus",
                lua.create_function(move |_, (name, bus): (String, String)| {
                    bus_sound_commands
                        .borrow_mut()
                        .push(AudioCommand::PlaySound {
                            name,
                            bus: Some(bus),
                        });
                    Ok(())
                })
                .map_err(lua_error)?,
            )
            .map_err(lua_error)?;

        let streaming_play_commands = Rc::clone(&audio_commands);
        engine
            .set(
                "play_streaming_on_bus",
                lua.create_function(move |_, (name, bus): (String, String)| {
                    streaming_play_commands
                        .borrow_mut()
                        .push(AudioCommand::PlayStreaming { name, bus });
                    Ok(())
                })
                .map_err(lua_error)?,
            )
            .map_err(lua_error)?;

        let sequence_commands = Rc::clone(&audio_commands);
        engine
            .set(
                "play_audio_sequence",
                lua.create_function(move |_, (bus, bpm, sequence): (String, f64, Table)| {
                    let mut events = Vec::new();
                    for item in sequence.sequence_values::<Table>() {
                        let item = item?;
                        events.push(SequenceEvent {
                            sound: item.get("sound")?,
                            beat: item.get("beat")?,
                        });
                    }
                    sequence_commands
                        .borrow_mut()
                        .push(AudioCommand::PlaySequence { bus, bpm, events });
                    Ok(())
                })
                .map_err(lua_error)?,
            )
            .map_err(lua_error)?;

        let create_emitter_commands = Rc::clone(&audio_commands);
        engine
            .set(
                "create_audio_emitter",
                lua.create_function(move |_, (id, x, y, z): (u32, f32, f32, f32)| {
                    create_emitter_commands
                        .borrow_mut()
                        .push(AudioCommand::CreateEmitter {
                            id,
                            position: Vec3::new(x, y, z),
                        });
                    Ok(())
                })
                .map_err(lua_error)?,
            )
            .map_err(lua_error)?;

        let emitter_position_commands = Rc::clone(&audio_commands);
        engine
            .set(
                "set_audio_emitter_position",
                lua.create_function(move |_, (id, x, y, z): (u32, f32, f32, f32)| {
                    emitter_position_commands
                        .borrow_mut()
                        .push(AudioCommand::SetEmitterPosition {
                            id,
                            position: Vec3::new(x, y, z),
                        });
                    Ok(())
                })
                .map_err(lua_error)?,
            )
            .map_err(lua_error)?;

        let spatial_sound_commands = Rc::clone(&audio_commands);
        engine
            .set(
                "play_spatial_sound",
                lua.create_function(move |_, (id, name): (u32, String)| {
                    spatial_sound_commands
                        .borrow_mut()
                        .push(AudioCommand::PlaySpatialSound { id, name });
                    Ok(())
                })
                .map_err(lua_error)?,
            )
            .map_err(lua_error)?;

        let listener_commands = Rc::clone(&audio_commands);
        engine
            .set(
                "set_audio_listener",
                lua.create_function(
                    move |_, (x, y, z, yaw, pitch, roll): (f32, f32, f32, f32, f32, f32)| {
                        listener_commands
                            .borrow_mut()
                            .push(AudioCommand::SetListenerTransform {
                                position: Vec3::new(x, y, z),
                                rotation: Quat::from_euler(EulerRot::YXZ, yaw, pitch, roll),
                            });
                        Ok(())
                    },
                )
                .map_err(lua_error)?,
            )
            .map_err(lua_error)?;

        lua.globals().set("engine", engine).map_err(lua_error)?;
        let game: Table = lua
            .load(source)
            .set_name("assets/scripts/main.lua")
            .eval()
            .map_err(lua_error)
            .context("failed to evaluate Lua game script")?;
        let update: Value = game.get("update").map_err(lua_error)?;
        let update = match update {
            Value::Function(function) => function,
            _ => anyhow::bail!("Lua game script must return a table with an update(dt) function"),
        };

        Ok(Self {
            _lua: lua,
            update,
            commands,
            audio_commands,
        })
    }

    pub fn update(&self, delta_seconds: f32, world: &mut World) -> Result<()> {
        self.update
            .call::<()>(delta_seconds)
            .map_err(lua_error)
            .context("Lua update(dt) failed")?;

        let commands = std::mem::take(&mut *self.commands.borrow_mut());
        for command in commands {
            match command {
                SceneCommand::SpawnCube {
                    id,
                    position,
                    color,
                } => {
                    world.spawn_cube(id, position, color)?;
                }
                SceneCommand::SetRotation { id, euler } => {
                    world.set_rotation(id, euler)?;
                }
                SceneCommand::SetBodyType { id, body_type } => {
                    world.set_body_type(id, body_type)?;
                }
                SceneCommand::SetVelocity { id, velocity } => {
                    world.set_velocity(id, velocity)?;
                }
                SceneCommand::SetAngularVelocity {
                    id,
                    angular_velocity,
                } => {
                    world.set_angular_velocity(id, angular_velocity)?;
                }
                SceneCommand::SetPhysicsMaterial {
                    id,
                    mass,
                    restitution,
                    friction,
                } => {
                    world.set_physics_material(id, mass, restitution, friction)?;
                }
            }
        }
        Ok(())
    }

    pub fn take_audio_commands(&self) -> Vec<AudioCommand> {
        std::mem::take(&mut *self.audio_commands.borrow_mut())
    }
}

fn lua_error(error: LuaError) -> anyhow::Error {
    anyhow::anyhow!("{error}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lua_can_spawn_and_update_a_scene_entity() {
        let script = ScriptRuntime::new(
            r#"
            local cube = engine.spawn_cube(0, 1, 2, 0.2, 0.4, 0.8)
            return {
                update = function(dt)
                    engine.set_rotation(cube, 0, dt, 0)
                end
            }
            "#,
        )
        .unwrap();
        let mut world = World::default();

        script.update(0.5, &mut world).unwrap();

        assert_eq!(world.cubes().len(), 1);
        assert_eq!(
            world.cubes()[0].transform.translation,
            Vec3::new(0.0, 1.0, 2.0)
        );
        assert!(
            (world.cubes()[0].transform.rotation * Vec3::X - Vec3::new(0.88, 0.0, -0.48)).length()
                < 0.01
        );
        assert_eq!(world.cubes()[0].color, [0.2, 0.4, 0.8, 1.0]);
    }

    #[test]
    fn reports_invalid_scripts_and_lua_runtime_errors() {
        assert!(ScriptRuntime::new("return {}").is_err());
        let script = ScriptRuntime::new(
            r#"
            return { update = function() error("script failure") end }
            "#,
        )
        .unwrap();
        assert!(script.update(0.0, &mut World::default()).is_err());
    }

    #[test]
    fn lua_can_create_dynamic_bodies_and_set_their_velocity() {
        let script = ScriptRuntime::new(
            r#"
            local cube = engine.spawn_cube(0, 2, 0, 1, 0, 0)
            engine.set_body_type(cube, "dynamic")
            engine.set_velocity(cube, 3, 4, 5)
            return { update = function() end }
            "#,
        )
        .unwrap();
        let mut world = World::default();

        script.update(0.0, &mut world).unwrap();
        world.step_physics(1.0 / 60.0);

        assert!((world.cubes()[0].transform.translation.x - 0.05).abs() < 0.0001);
        assert!((world.cubes()[0].transform.translation.y - 2.063942).abs() < 0.0001);
        assert!((world.cubes()[0].transform.translation.z - 0.083333336).abs() < 0.0001);
    }

    #[test]
    fn lua_rejects_unknown_body_types() {
        assert!(
            ScriptRuntime::new(
                r#"
            local cube = engine.spawn_cube(0, 0, 0, 1, 1, 1)
            engine.set_body_type(cube, "kinematic")
            return { update = function() end }
            "#,
            )
            .is_err()
        );
    }

    #[test]
    fn lua_can_configure_mass_and_surface_response() {
        let script = ScriptRuntime::new(
            r#"
            local cube = engine.spawn_cube(0, 0, 0, 1, 1, 1)
            engine.set_body_type(cube, "dynamic")
            engine.set_physics_material(cube, 2, 0.5, 0.25)
            return { update = function() end }
            "#,
        )
        .unwrap();
        let mut world = World::default();

        script.update(0.0, &mut world).unwrap();
        world.step_physics(1.0 / 60.0);

        assert_eq!(world.cubes()[0].mass, 2.0);
        assert_eq!(world.cubes()[0].restitution, 0.5);
        assert_eq!(world.cubes()[0].friction, 0.25);
    }

    #[test]
    fn lua_can_set_angular_velocity() {
        let script = ScriptRuntime::new(
            r#"
            local cube = engine.spawn_cube(0, 0, 0, 1, 1, 1)
            engine.set_body_type(cube, "dynamic")
            engine.set_angular_velocity(cube, 0, 2, 0)
            return { update = function() end }
            "#,
        )
        .unwrap();
        let mut world = World::default();

        script.update(0.0, &mut world).unwrap();
        world.step_physics(1.0 / 60.0);

        assert!((world.cubes()[0].transform.rotation * Vec3::X - Vec3::X).length() > 0.01);
    }

    #[test]
    fn lua_audio_api_queues_sound_emitter_and_listener_commands() {
        let script = ScriptRuntime::new(
            r#"
            engine.load_sound("wind", "assets/audio/wind.ogg")
            engine.create_audio_emitter(5, 1, 2, 3)
            engine.set_audio_listener(0, 1, 0, 0, 0, 0)
            return {
                update = function()
                    engine.set_audio_emitter_position(5, 2, 2, 3)
                    engine.play_spatial_sound(5, "wind")
                    engine.play_sound("wind")
                end
            }
            "#,
        )
        .unwrap();
        let mut world = World::default();

        script.update(0.0, &mut world).unwrap();
        let commands = script.take_audio_commands();

        assert_eq!(commands.len(), 6);
        assert!(matches!(commands[0], AudioCommand::LoadSound { .. }));
        assert!(matches!(
            commands[1],
            AudioCommand::CreateEmitter { id: 5, .. }
        ));
        assert!(matches!(
            commands[2],
            AudioCommand::SetListenerTransform { .. }
        ));
        assert!(matches!(
            commands[3],
            AudioCommand::SetEmitterPosition { id: 5, .. }
        ));
        assert!(matches!(
            commands[4],
            AudioCommand::PlaySpatialSound { id: 5, .. }
        ));
        assert!(matches!(commands[5], AudioCommand::PlaySound { .. }));
    }

    #[test]
    fn lua_audio_api_queues_bus_streaming_and_sequence_commands() {
        let script = ScriptRuntime::new(
            r#"
            engine.load_streaming_sound("music", "assets/audio/music.ogg")
            engine.create_audio_bus("music", -6, "low_pass", 12000)
            engine.set_audio_bus_volume("music", -3)
            engine.pause_audio_bus("music")
            engine.resume_audio_bus("music")
            engine.play_sound_on_bus("wind", "music")
            engine.play_streaming_on_bus("music", "music")
            engine.play_audio_sequence("music", 120, {
                { sound = "kick", beat = 0 },
                { sound = "snare", beat = 2 }
            })
            engine.reload_sound("music")
            engine.unload_sound("music")
            return { update = function() end }
            "#,
        )
        .unwrap();
        let commands = script.take_audio_commands();

        assert_eq!(commands.len(), 10);
        assert!(matches!(
            &commands[0],
            AudioCommand::LoadStreamingSound { name, .. } if name == "music"
        ));
        assert!(matches!(
            commands[1],
            AudioCommand::CreateBus {
                effect: BusEffect::LowPass,
                ..
            }
        ));
        assert!(matches!(commands[2], AudioCommand::SetBusVolume { .. }));
        assert!(matches!(commands[3], AudioCommand::PauseBus { .. }));
        assert!(matches!(commands[4], AudioCommand::ResumeBus { .. }));
        assert!(matches!(
            &commands[5],
            AudioCommand::PlaySound { bus: Some(bus), .. } if bus == "music"
        ));
        assert!(matches!(commands[6], AudioCommand::PlayStreaming { .. }));
        assert!(matches!(
            &commands[7],
            AudioCommand::PlaySequence { bpm, events, .. }
                if *bpm == 120.0
                    && events == &[
                        SequenceEvent { sound: "kick".to_owned(), beat: 0 },
                        SequenceEvent { sound: "snare".to_owned(), beat: 2 },
                    ]
        ));
        assert!(matches!(commands[8], AudioCommand::ReloadSound { .. }));
        assert!(matches!(commands[9], AudioCommand::UnloadSound { .. }));
    }

    #[test]
    fn lua_rejects_unknown_audio_effect_presets() {
        assert!(
            ScriptRuntime::new(
                r#"
                engine.create_audio_bus("music", 0, "compressor", 1)
                return { update = function() end }
                "#,
            )
            .is_err()
        );
    }
}
