use anyhow::{Result, bail};
use glam::{EulerRot, Mat4, Quat, Vec3};

const GRAVITY: Vec3 = Vec3::new(0.0, -9.81, 0.0);
const CUBE_HALF_EXTENT: f32 = 0.5;
const POSITION_CORRECTION_PERCENT: f32 = 0.8;
const POSITION_CORRECTION_SLOP: f32 = 0.001;
const FIXED_TIMESTEP: f32 = 1.0 / 60.0;
const MAX_PHYSICS_SUBSTEPS: u32 = 8;
const SOLVER_ITERATIONS: u32 = 6;
const RESTITUTION_VELOCITY_THRESHOLD: f32 = 1.0;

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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum BodyType {
    #[default]
    Static,
    Dynamic,
}

#[derive(Debug)]
pub(crate) struct Cube {
    pub id: u32,
    pub transform: Transform,
    pub color: [f32; 4],
    body_type: BodyType,
    velocity: Vec3,
    pub(crate) mass: f32,
    pub(crate) restitution: f32,
    pub(crate) friction: f32,
}

impl Cube {
    fn inverse_mass(&self) -> f32 {
        match self.body_type {
            BodyType::Static => 0.0,
            BodyType::Dynamic => self.mass.recip(),
        }
    }
}

#[derive(Default)]
pub(crate) struct World {
    cubes: Vec<Cube>,
    physics_accumulator: f32,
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
            body_type: BodyType::Static,
            velocity: Vec3::ZERO,
            mass: 1.0,
            restitution: 0.0,
            friction: 0.6,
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

    pub fn set_body_type(&mut self, id: u32, body_type: BodyType) -> Result<()> {
        let cube = self.cube_mut(id)?;
        cube.body_type = body_type;
        if body_type == BodyType::Static {
            cube.velocity = Vec3::ZERO;
        }
        Ok(())
    }

    pub fn set_velocity(&mut self, id: u32, velocity: Vec3) -> Result<()> {
        if !velocity.is_finite() {
            bail!("entity velocity must contain only finite values");
        }
        let cube = self.cube_mut(id)?;
        if cube.body_type != BodyType::Dynamic {
            bail!("cannot set velocity on static entity {id}");
        }
        cube.velocity = velocity;
        Ok(())
    }

    pub fn set_physics_material(
        &mut self,
        id: u32,
        mass: f32,
        restitution: f32,
        friction: f32,
    ) -> Result<()> {
        if !mass.is_finite() || mass <= 0.0 {
            bail!("physics mass must be finite and greater than zero");
        }
        if !restitution.is_finite() || !(0.0..=1.0).contains(&restitution) {
            bail!("restitution must be finite and between zero and one");
        }
        if !friction.is_finite() || !(0.0..=1.0).contains(&friction) {
            bail!("friction must be finite and between zero and one");
        }

        let cube = self.cube_mut(id)?;
        cube.mass = mass;
        cube.restitution = restitution;
        cube.friction = friction;
        Ok(())
    }

    fn cube_mut(&mut self, id: u32) -> Result<&mut Cube> {
        self.cubes
            .get_mut(id as usize)
            .filter(|cube| cube.id == id)
            .ok_or_else(|| anyhow::anyhow!("cannot access missing entity {id}"))
    }

    pub fn step_physics(&mut self, frame_delta: f32) {
        if !frame_delta.is_finite() || frame_delta <= 0.0 {
            return;
        }

        self.physics_accumulator = (self.physics_accumulator + frame_delta)
            .min(FIXED_TIMESTEP * MAX_PHYSICS_SUBSTEPS as f32);
        let mut substeps = 0;
        while self.physics_accumulator >= FIXED_TIMESTEP && substeps < MAX_PHYSICS_SUBSTEPS {
            self.integrate_physics(FIXED_TIMESTEP);
            self.physics_accumulator -= FIXED_TIMESTEP;
            substeps += 1;
        }
    }

    fn integrate_physics(&mut self, delta: f32) {
        for cube in &mut self.cubes {
            if cube.body_type == BodyType::Dynamic {
                cube.velocity += GRAVITY * delta;
                cube.transform.translation += cube.velocity * delta;
            }
        }

        for _ in 0..SOLVER_ITERATIONS {
            let pairs = broadphase_pairs(&self.cubes);
            for (first, second) in pairs {
                let (left, right) = self.cubes.split_at_mut(second);
                resolve_cube_pair(&mut left[first], &mut right[0]);
            }
        }
    }

    pub fn cubes(&self) -> &[Cube] {
        &self.cubes
    }
}

fn broadphase_pairs(cubes: &[Cube]) -> Vec<(usize, usize)> {
    let mut sorted: Vec<_> = (0..cubes.len())
        .filter(|&index| cubes[index].body_type == BodyType::Dynamic)
        .collect();
    sorted.sort_unstable_by(|&a, &b| {
        let a_min = cubes[a].transform.translation.x - CUBE_HALF_EXTENT;
        let b_min = cubes[b].transform.translation.x - CUBE_HALF_EXTENT;
        a_min.total_cmp(&b_min)
    });

    let mut pairs = Vec::new();
    for (offset, &first) in sorted.iter().enumerate() {
        let first_max = cubes[first].transform.translation.x + CUBE_HALF_EXTENT;
        for &second in &sorted[offset + 1..] {
            let second_min = cubes[second].transform.translation.x - CUBE_HALF_EXTENT;
            if second_min >= first_max {
                break;
            }
            if first < second {
                pairs.push((first, second));
            } else {
                pairs.push((second, first));
            }
        }

        for (static_index, cube) in cubes.iter().enumerate() {
            if cube.body_type != BodyType::Static {
                continue;
            }
            let static_min = cube.transform.translation.x - CUBE_HALF_EXTENT;
            let static_max = cube.transform.translation.x + CUBE_HALF_EXTENT;
            if static_min < first_max
                && cubes[first].transform.translation.x - CUBE_HALF_EXTENT < static_max
            {
                if first < static_index {
                    pairs.push((first, static_index));
                } else {
                    pairs.push((static_index, first));
                }
            }
        }
    }
    pairs
}

fn resolve_cube_pair(first: &mut Cube, second: &mut Cube) {
    let inverse_mass_sum = first.inverse_mass() + second.inverse_mass();
    if inverse_mass_sum == 0.0 {
        return;
    }

    let separation = second.transform.translation - first.transform.translation;
    let overlap = Vec3::splat(CUBE_HALF_EXTENT * 2.0) - separation.abs();
    if overlap.min_element() <= 0.0 {
        return;
    }

    let axis = if overlap.x < overlap.y && overlap.x < overlap.z {
        0
    } else if overlap.y < overlap.z {
        1
    } else {
        2
    };
    let mut normal = Vec3::ZERO;
    normal[axis] = if separation[axis] >= 0.0 { 1.0 } else { -1.0 };
    let penetration = overlap[axis];

    let correction = normal
        * ((penetration - POSITION_CORRECTION_SLOP).max(0.0) * POSITION_CORRECTION_PERCENT
            / inverse_mass_sum);
    first.transform.translation -= correction * first.inverse_mass();
    second.transform.translation += correction * second.inverse_mass();

    let relative_velocity = second.velocity - first.velocity;
    let normal_speed = relative_velocity.dot(normal);
    if normal_speed >= 0.0 {
        return;
    }

    let restitution = if normal_speed < -RESTITUTION_VELOCITY_THRESHOLD {
        first.restitution.max(second.restitution)
    } else {
        0.0
    };
    let impulse_magnitude = -(1.0 + restitution) * normal_speed / inverse_mass_sum;
    let impulse = normal * impulse_magnitude;
    first.velocity -= impulse * first.inverse_mass();
    second.velocity += impulse * second.inverse_mass();

    let relative_velocity = second.velocity - first.velocity;
    let tangent_velocity = relative_velocity - normal * relative_velocity.dot(normal);
    let tangent_length = tangent_velocity.length();
    if tangent_length <= f32::EPSILON {
        return;
    }
    let tangent = tangent_velocity / tangent_length;
    let friction = (first.friction * second.friction).sqrt();
    let friction_magnitude = (-relative_velocity.dot(tangent) / inverse_mass_sum)
        .clamp(-impulse_magnitude * friction, impulse_magnitude * friction);
    let friction_impulse = tangent * friction_magnitude;
    first.velocity -= friction_impulse * first.inverse_mass();
    second.velocity += friction_impulse * second.inverse_mass();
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

    #[test]
    fn dynamic_cube_falls_and_comes_to_rest_on_a_static_cube() {
        let mut world = World::default();
        world
            .spawn_cube(0, Vec3::new(0.0, -1.0, 0.0), [1.0; 4])
            .unwrap();
        world
            .spawn_cube(1, Vec3::new(0.0, 2.0, 0.0), [1.0; 4])
            .unwrap();
        world.set_body_type(1, BodyType::Dynamic).unwrap();

        for _ in 0..240 {
            world.step_physics(FIXED_TIMESTEP);
        }

        let falling_cube = &world.cubes()[1];
        assert!((falling_cube.transform.translation.y - 0.0).abs() < 0.02);
        assert!(falling_cube.velocity.y.abs() < 0.02);
        assert_eq!(world.cubes()[0].transform.translation.y, -1.0);
    }

    #[test]
    fn dynamic_bodies_separate_without_moving_static_bodies() {
        let mut world = World::default();
        world.spawn_cube(0, Vec3::ZERO, [1.0; 4]).unwrap();
        world
            .spawn_cube(1, Vec3::new(0.8, 0.0, 0.0), [1.0; 4])
            .unwrap();
        world.set_body_type(0, BodyType::Dynamic).unwrap();
        world.set_body_type(1, BodyType::Dynamic).unwrap();
        world.set_velocity(0, Vec3::X).unwrap();
        world.set_velocity(1, -Vec3::X).unwrap();

        world.step_physics(FIXED_TIMESTEP);

        assert!(world.cubes()[0].transform.translation.x < 0.0);
        assert!(world.cubes()[1].transform.translation.x > 0.8);
        assert!(world.cubes()[0].velocity.x >= world.cubes()[1].velocity.x);
    }

    #[test]
    fn rejects_velocity_for_static_or_missing_bodies() {
        let mut world = World::default();
        world.spawn_cube(0, Vec3::ZERO, [1.0; 4]).unwrap();

        assert!(world.set_velocity(0, Vec3::X).is_err());
        assert!(world.set_velocity(1, Vec3::X).is_err());
        assert!(world.set_velocity(0, Vec3::splat(f32::INFINITY)).is_err());
    }

    #[test]
    fn broadphase_only_returns_pairs_with_overlapping_x_bounds() {
        let mut world = World::default();
        for id in 0..3 {
            world
                .spawn_cube(id, Vec3::new(id as f32 * 3.0, 0.0, 0.0), [1.0; 4])
                .unwrap();
            world.set_body_type(id, BodyType::Dynamic).unwrap();
        }

        assert!(broadphase_pairs(&world.cubes).is_empty());
    }

    #[test]
    fn collision_response_uses_mass_and_restitution() {
        let mut world = World::default();
        world
            .spawn_cube(0, Vec3::new(-0.45, 0.0, 0.0), [1.0; 4])
            .unwrap();
        world
            .spawn_cube(1, Vec3::new(0.45, 0.0, 0.0), [1.0; 4])
            .unwrap();
        for id in 0..2 {
            world.set_body_type(id, BodyType::Dynamic).unwrap();
            world.set_physics_material(id, 1.0, 1.0, 0.0).unwrap();
        }
        world.set_physics_material(1, 3.0, 1.0, 0.0).unwrap();
        world.set_velocity(0, Vec3::X).unwrap();
        world.set_velocity(1, -Vec3::X).unwrap();

        world.step_physics(FIXED_TIMESTEP);

        assert!(world.cubes()[0].velocity.x < -1.5);
        assert!(world.cubes()[1].velocity.x.abs() < 0.1);
        let first_displacement = (world.cubes()[0].transform.translation.x + 0.45).abs();
        let second_displacement = (world.cubes()[1].transform.translation.x - 0.45).abs();
        assert!(first_displacement > second_displacement * 2.5);
    }

    #[test]
    fn rejects_invalid_physics_materials() {
        let mut world = World::default();
        world.spawn_cube(0, Vec3::ZERO, [1.0; 4]).unwrap();

        assert!(world.set_physics_material(0, 0.0, 0.0, 0.0).is_err());
        assert!(world.set_physics_material(0, 1.0, 1.1, 0.0).is_err());
        assert!(world.set_physics_material(0, 1.0, 0.0, f32::NAN).is_err());
    }
}
