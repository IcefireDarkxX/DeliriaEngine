use anyhow::{Result, bail};
use glam::{EulerRot, Mat4, Quat, Vec3};

#[derive(Clone, Copy, Debug)]
pub(crate) struct Transform {
    pub translation: Vec3,
    pub rotation: Quat,
}

impl Default for Transform {
    fn default() -> Self {
        Self {
            translation: Vec3::ZERO,
            rotation: Quat::IDENTITY,
        }
    }
}

impl Transform {
    pub fn matrix(self) -> Mat4 {
        Mat4::from_rotation_translation(self.rotation, self.translation)
    }
}

#[derive(Debug)]
pub(crate) struct Cube {
    pub id: u32,
    pub transform: Transform,
    pub color: [f32; 4],
}

#[derive(Default)]
pub(crate) struct World {
    cubes: Vec<Cube>,
}

impl World {
    pub fn spawn_cube(&mut self, id: u32, position: Vec3, color: [f32; 4]) -> Result<()> {
        if id as usize != self.cubes.len() {
            bail!("invalid or duplicate entity id {id}");
        }
        if !position.is_finite() || !color.iter().all(|component| component.is_finite()) {
            bail!("cube position and color must contain only finite values");
        }

        self.cubes.push(Cube {
            id,
            transform: Transform {
                translation: position,
                ..Transform::default()
            },
            color,
        });
        Ok(())
    }

    pub fn set_rotation(&mut self, id: u32, euler: Vec3) -> Result<()> {
        if !euler.is_finite() {
            bail!("entity rotation must contain only finite values");
        }

        let Some(cube) = self.cubes.get_mut(id as usize).filter(|cube| cube.id == id) else {
            bail!("cannot rotate missing entity {id}");
        };

        cube.transform.rotation = Quat::from_euler(EulerRot::XYZ, euler.x, euler.y, euler.z);
        Ok(())
    }

    pub fn cubes(&self) -> &[Cube] {
        &self.cubes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spawned_cube_can_be_rotated_by_its_entity_id() {
        let mut world = World::default();
        world
            .spawn_cube(0, Vec3::new(1.0, 2.0, 3.0), [1.0; 4])
            .unwrap();
        world.set_rotation(0, Vec3::new(0.0, 1.0, 0.0)).unwrap();

        let cube = &world.cubes()[0];
        assert_eq!(cube.transform.translation, Vec3::new(1.0, 2.0, 3.0));
        assert!((cube.transform.rotation * Vec3::X - Vec3::new(0.54, 0.0, -0.84)).length() < 0.01);
    }

    #[test]
    fn rejects_non_finite_scene_data_and_unknown_entities() {
        let mut world = World::default();
        assert!(
            world
                .spawn_cube(0, Vec3::splat(f32::NAN), [1.0; 4])
                .is_err()
        );
        assert!(world.set_rotation(7, Vec3::ZERO).is_err());
    }
}
