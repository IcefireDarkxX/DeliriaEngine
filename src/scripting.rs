use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use anyhow::{Context, Result};
use glam::Vec3;
use mlua::{Error as LuaError, Function, Lua, Table, Value};

use crate::scene::World;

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
}

pub(crate) struct ScriptRuntime {
    _lua: Lua,
    update: Function,
    commands: Rc<RefCell<Vec<SceneCommand>>>,
}

impl ScriptRuntime {
    pub fn new(source: &str) -> Result<Self> {
        let lua = Lua::new();
        let commands = Rc::new(RefCell::new(Vec::new()));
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
            }
        }
        Ok(())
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
}
