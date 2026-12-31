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
const MAX_CCD_EVENTS: u32 = 32;
const MAX_CCD_FALLBACK_STEPS: u32 = 64;
const CCD_TIME_EPSILON: f32 = 1.0e-6;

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
    angular_velocity: Vec3,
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

    fn inverse_inertia(&self) -> f32 {
        match self.body_type {
            BodyType::Static => 0.0,
            BodyType::Dynamic => 6.0 / self.mass,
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
            angular_velocity: Vec3::ZERO,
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
            cube.angular_velocity = Vec3::ZERO;
        }
        Ok(())
    }

    pub fn set_angular_velocity(&mut self, id: u32, angular_velocity: Vec3) -> Result<()> {
        if !angular_velocity.is_finite() {
            bail!("entity angular velocity must contain only finite values");
        }
        let cube = self.cube_mut(id)?;
        if cube.body_type != BodyType::Dynamic {
            bail!("cannot set angular velocity on static entity {id}");
        }
        cube.angular_velocity = angular_velocity;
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
            }
        }

        self.solve_discrete_contacts();

        let mut remaining = delta;
        for _ in 0..MAX_CCD_EVENTS {
            if remaining <= CCD_TIME_EPSILON {
                return;
            }

            let pairs = broadphase_pairs(&self.cubes, remaining);
            let impact = pairs
                .into_iter()
                .filter_map(|(first, second)| {
                    sweep_obb_toi(&self.cubes[first], &self.cubes[second], remaining)
                        .map(|(time, normal)| (time, first, second, normal))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0));

            let Some((time, first, second, normal)) = impact else {
                self.advance_bodies(remaining);
                return;
            };

            if time > 0.0 {
                self.advance_bodies(time);
                remaining -= time;
            }

            let (left, right) = self.cubes.split_at_mut(second);
            let point = contact_point(&left[first], &right[0], normal);
            resolve_impact(&mut left[first], &mut right[0], normal, point);

            if time <= CCD_TIME_EPSILON {
                let nudge = remaining.min(CCD_TIME_EPSILON);
                self.advance_bodies(nudge);
                remaining -= nudge;
            }
        }

        if remaining > 0.0 {
            let fallback_step = remaining / MAX_CCD_FALLBACK_STEPS as f32;
            for _ in 0..MAX_CCD_FALLBACK_STEPS {
                self.advance_bodies(fallback_step);
                self.solve_discrete_contacts();
            }
        }
    }

    fn solve_discrete_contacts(&mut self) {
        for _ in 0..SOLVER_ITERATIONS {
            let pairs = broadphase_pairs(&self.cubes, 0.0);
            for (first, second) in pairs {
                let (left, right) = self.cubes.split_at_mut(second);
                resolve_cube_pair(&mut left[first], &mut right[0]);
            }
        }
    }

    fn advance_bodies(&mut self, delta: f32) {
        for cube in &mut self.cubes {
            if cube.body_type != BodyType::Dynamic {
                continue;
            }

            cube.transform.translation += cube.velocity * delta;
            let angular_speed = cube.angular_velocity.length();
            if angular_speed > f32::EPSILON {
                let rotation_step = Quat::from_axis_angle(
                    cube.angular_velocity / angular_speed,
                    angular_speed * delta,
                );
                cube.transform.rotation = (rotation_step * cube.transform.rotation).normalize();
            }
        }
    }

    pub fn cubes(&self) -> &[Cube] {
        &self.cubes
    }
}

fn broadphase_pairs(cubes: &[Cube], horizon: f32) -> Vec<(usize, usize)> {
    let bounds = |cube: &Cube| {
        let half_extents = if horizon > 0.0 && cube.angular_velocity.length_squared() > 1.0e-8 {
            Vec3::splat(CUBE_HALF_EXTENT * 3.0_f32.sqrt())
        } else {
            aabb_half_extents(cube)
        };
        let start = cube.transform.translation.x;
        let end = start + cube.velocity.x * horizon;
        (
            start.min(end) - half_extents.x,
            start.max(end) + half_extents.x,
        )
    };

    let mut sorted: Vec<_> = (0..cubes.len())
        .filter(|&index| cubes[index].body_type == BodyType::Dynamic)
        .map(|index| (index, bounds(&cubes[index])))
        .collect();
    sorted.sort_unstable_by(|a, b| a.1.0.total_cmp(&b.1.0));

    let mut pairs = Vec::new();
    for (offset, &(first, (_, first_max))) in sorted.iter().enumerate() {
        for &(second, (second_min, _)) in &sorted[offset + 1..] {
            if second_min >= first_max {
                break;
            }
            pairs.push((first.min(second), first.max(second)));
        }

        for (static_index, cube) in cubes.iter().enumerate() {
            if cube.body_type != BodyType::Static {
                continue;
            }
            let (static_min, static_max) = bounds(cube);
            let (dynamic_min, dynamic_max) = bounds(&cubes[first]);
            if static_min < dynamic_max && dynamic_min < static_max {
                pairs.push((first.min(static_index), first.max(static_index)));
            }
        }
    }
    pairs
}

fn box_axes(cube: &Cube) -> [Vec3; 3] {
    [
        cube.transform.rotation * Vec3::X,
        cube.transform.rotation * Vec3::Y,
        cube.transform.rotation * Vec3::Z,
    ]
}

fn aabb_half_extents(cube: &Cube) -> Vec3 {
    let axes = box_axes(cube);
    (axes[0].abs() + axes[1].abs() + axes[2].abs()) * CUBE_HALF_EXTENT
}

fn sat_axes(first: &Cube, second: &Cube) -> ([Vec3; 15], usize) {
    let first_axes = box_axes(first);
    let second_axes = box_axes(second);
    let mut axes = [Vec3::ZERO; 15];
    let mut count = 0;
    for axis in first_axes.into_iter().chain(second_axes) {
        axes[count] = axis;
        count += 1;
    }
    for first_axis in first_axes {
        for second_axis in second_axes {
            let cross = first_axis.cross(second_axis);
            if cross.length_squared() > 1.0e-8 {
                axes[count] = cross.normalize();
                count += 1;
            }
        }
    }
    (axes, count)
}

fn projected_radius(cube: &Cube, axis: Vec3) -> f32 {
    box_axes(cube)
        .into_iter()
        .map(|box_axis| CUBE_HALF_EXTENT * axis.dot(box_axis).abs())
        .sum()
}

#[derive(Clone, Copy)]
struct Contact {
    normal: Vec3,
    penetration: f32,
    point: Vec3,
}

fn obb_contact(first: &Cube, second: &Cube) -> Option<Contact> {
    let (axes, count) = sat_axes(first, second);
    let separation = second.transform.translation - first.transform.translation;
    let mut minimum_overlap = f32::INFINITY;
    let mut normal = Vec3::ZERO;

    for &axis in &axes[..count] {
        let distance = separation.dot(axis);
        let overlap =
            projected_radius(first, axis) + projected_radius(second, axis) - distance.abs();
        if overlap <= 0.0 {
            return None;
        }
        if overlap < minimum_overlap {
            minimum_overlap = overlap;
            normal = axis * if distance >= 0.0 { 1.0 } else { -1.0 };
        }
    }

    Some(Contact {
        normal,
        penetration: minimum_overlap,
        point: contact_point(first, second, normal),
    })
}

fn contact_point(first: &Cube, second: &Cube, normal: Vec3) -> Vec3 {
    let first_radius = projected_radius(first, normal);
    let second_radius = projected_radius(second, normal);
    (first.transform.translation + second.transform.translation) * 0.5
        + normal * ((first_radius - second_radius) * 0.5)
}

fn sweep_obb_toi(first: &Cube, second: &Cube, horizon: f32) -> Option<(f32, Vec3)> {
    let (axes, count) = sat_axes(first, second);
    let separation = second.transform.translation - first.transform.translation;
    let relative_velocity = second.velocity - first.velocity;
    let mut entry_time = f32::NEG_INFINITY;
    let mut exit_time = f32::INFINITY;
    let mut impact_normal = Vec3::ZERO;

    for &axis in &axes[..count] {
        let distance = separation.dot(axis);
        let speed = relative_velocity.dot(axis);
        let radius = projected_radius(first, axis) + projected_radius(second, axis);

        if speed.abs() <= f32::EPSILON {
            if distance.abs() > radius {
                return None;
            }
            continue;
        }

        let first_time = (-radius - distance) / speed;
        let second_time = (radius - distance) / speed;
        let axis_entry = first_time.min(second_time);
        let axis_exit = first_time.max(second_time);
        if axis_entry > entry_time {
            entry_time = axis_entry;
            let impact_distance = distance + speed * axis_entry;
            impact_normal = axis * if impact_distance >= 0.0 { 1.0 } else { -1.0 };
        }
        exit_time = exit_time.min(axis_exit);
        if entry_time > exit_time {
            return None;
        }
    }

    if entry_time < 0.0
        || entry_time > horizon
        || exit_time < 0.0
        || relative_velocity.dot(impact_normal) >= 0.0
    {
        return None;
    }
    Some((entry_time, impact_normal))
}

fn resolve_cube_pair(first: &mut Cube, second: &mut Cube) {
    let inverse_mass_sum = first.inverse_mass() + second.inverse_mass();
    if inverse_mass_sum == 0.0 {
        return;
    }
    let Some(contact) = obb_contact(first, second) else {
        return;
    };

    let correction = contact.normal
        * ((contact.penetration - POSITION_CORRECTION_SLOP).max(0.0) * POSITION_CORRECTION_PERCENT
            / inverse_mass_sum);
    first.transform.translation -= correction * first.inverse_mass();
    second.transform.translation += correction * second.inverse_mass();
    resolve_impact(first, second, contact.normal, contact.point);
}

fn resolve_impact(first: &mut Cube, second: &mut Cube, normal: Vec3, point: Vec3) {
    let inverse_mass_sum = first.inverse_mass() + second.inverse_mass();
    if inverse_mass_sum == 0.0 {
        return;
    }

    let first_arm = point - first.transform.translation;
    let second_arm = point - second.transform.translation;
    let relative_velocity = point_velocity(second, second_arm) - point_velocity(first, first_arm);
    let normal_speed = relative_velocity.dot(normal);
    if normal_speed >= 0.0 {
        return;
    }

    let first_cross = first_arm.cross(normal);
    let second_cross = second_arm.cross(normal);
    let normal_mass = inverse_mass_sum
        + first.inverse_inertia() * first_cross.length_squared()
        + second.inverse_inertia() * second_cross.length_squared();
    let restitution = if normal_speed < -RESTITUTION_VELOCITY_THRESHOLD {
        first.restitution.max(second.restitution)
    } else {
        0.0
    };
    let impulse_magnitude = -(1.0 + restitution) * normal_speed / normal_mass;
    apply_pair_impulse(
        first,
        second,
        first_arm,
        second_arm,
        normal * impulse_magnitude,
    );

    let relative_velocity = point_velocity(second, second_arm) - point_velocity(first, first_arm);
    let tangent_velocity = relative_velocity - normal * relative_velocity.dot(normal);
    let tangent_length = tangent_velocity.length();
    if tangent_length <= f32::EPSILON {
        return;
    }
    let tangent = tangent_velocity / tangent_length;
    let first_cross = first_arm.cross(tangent);
    let second_cross = second_arm.cross(tangent);
    let tangent_mass = inverse_mass_sum
        + first.inverse_inertia() * first_cross.length_squared()
        + second.inverse_inertia() * second_cross.length_squared();
    let friction = (first.friction * second.friction).sqrt();
    let friction_magnitude = (-relative_velocity.dot(tangent) / tangent_mass)
        .clamp(-impulse_magnitude * friction, impulse_magnitude * friction);
    apply_pair_impulse(
        first,
        second,
        first_arm,
        second_arm,
        tangent * friction_magnitude,
    );
}

fn point_velocity(cube: &Cube, arm: Vec3) -> Vec3 {
    cube.velocity + cube.angular_velocity.cross(arm)
}

fn apply_pair_impulse(
    first: &mut Cube,
    second: &mut Cube,
    first_arm: Vec3,
    second_arm: Vec3,
    impulse: Vec3,
) {
    first.velocity -= impulse * first.inverse_mass();
    second.velocity += impulse * second.inverse_mass();
    first.angular_velocity -= first_arm.cross(impulse) * first.inverse_inertia();
    second.angular_velocity += second_arm.cross(impulse) * second.inverse_inertia();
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

        assert!(broadphase_pairs(&world.cubes, 0.0).is_empty());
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

    #[test]
    fn fast_dynamic_cube_cannot_tunnel_through_a_static_wall() {
        let mut world = World::default();
        world.spawn_cube(0, Vec3::ZERO, [1.0; 4]).unwrap();
        world
            .spawn_cube(1, Vec3::new(-10.0, 0.0, 0.0), [1.0; 4])
            .unwrap();
        world.set_body_type(1, BodyType::Dynamic).unwrap();
        world.set_velocity(1, Vec3::X * 1000.0).unwrap();

        world.step_physics(FIXED_TIMESTEP);

        assert!(world.cubes()[1].transform.translation.x < -0.99);
        assert!(world.cubes()[1].velocity.x.abs() < 0.01);
    }

    #[test]
    fn angular_velocity_rotates_dynamic_body_and_static_body_stays_fixed() {
        let mut world = World::default();
        world.spawn_cube(0, Vec3::ZERO, [1.0; 4]).unwrap();
        world.set_body_type(0, BodyType::Dynamic).unwrap();
        world
            .set_angular_velocity(0, Vec3::new(0.0, 2.0, 0.0))
            .unwrap();
        world.spawn_cube(1, Vec3::X * 3.0, [1.0; 4]).unwrap();
        world
            .set_angular_velocity(1, Vec3::Y)
            .expect_err("static bodies must reject angular velocity");

        world.step_physics(FIXED_TIMESTEP);

        let rotated_x = world.cubes()[0].transform.rotation * Vec3::X;
        assert!((rotated_x - Vec3::X).length() > 0.01);
        assert_eq!(world.cubes()[1].transform.rotation, Quat::IDENTITY);
    }

    #[test]
    fn off_center_collision_generates_angular_velocity() {
        let mut world = World::default();
        world
            .spawn_cube(0, Vec3::new(-0.45, 0.3, 0.0), [1.0; 4])
            .unwrap();
        world
            .spawn_cube(1, Vec3::new(0.45, 0.0, 0.0), [1.0; 4])
            .unwrap();
        world.set_body_type(0, BodyType::Dynamic).unwrap();
        world.set_body_type(1, BodyType::Dynamic).unwrap();
        world.set_velocity(0, Vec3::X).unwrap();

        world.step_physics(FIXED_TIMESTEP);

        assert!(world.cubes()[0].angular_velocity.z.abs() > 0.1);
        assert!(world.cubes()[1].angular_velocity.z.abs() > 0.1);
    }

    #[test]
    fn narrowphase_uses_the_cubes_orientations() {
        let mut world = World::default();
        world.spawn_cube(0, Vec3::ZERO, [1.0; 4]).unwrap();
        world
            .spawn_cube(1, Vec3::new(1.1, 0.0, 0.0), [1.0; 4])
            .unwrap();
        world
            .set_rotation(0, Vec3::new(0.0, 45_f32.to_radians(), 0.0))
            .unwrap();

        assert!(obb_contact(&world.cubes[0], &world.cubes[1]).is_some());
    }
}
