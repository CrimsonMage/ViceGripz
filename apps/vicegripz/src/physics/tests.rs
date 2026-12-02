//! The physics module on made-up scenes: a floor, a ball, a box.

use super::*;

fn floor(physics: &mut Physics, owner: Owner) -> ColliderId {
    let ground = ColliderDesc::new(Shape::Cuboid { half_extents: [50.0, 50.0, 0.5] }, Pose::at([0.0, 0.0, -0.5]), groups::STATIC_WORLD);
    physics.add_static(&ground, owner).expect("a box makes a collider")
}

fn ball(physics: &mut Physics, height: f32) -> BodyId {
    let shape = ColliderDesc::new(Shape::Ball { radius: 0.5 }, Pose::IDENTITY, groups::PROP);
    physics.add_body(&BodyDesc::dynamic(Pose::at([0.0, 0.0, height])), &[shape])
}

#[test]
fn a_ball_falls_and_comes_to_rest_on_the_floor() {
    let mut physics = Physics::new();
    floor(&mut physics, Owner::Caller);
    let body = ball(&mut physics, 3.0);
    physics.step_fixed(240, &mut |_, _| {});
    let rest = physics.body_pose(body).unwrap().position[2];
    assert!((rest - 0.5).abs() < 0.05, "resting at {rest}");
}

#[test]
fn advance_takes_fixed_steps_whatever_the_frame_time() {
    let mut physics = Physics::new();
    let mut seen = Vec::new();
    // Three frames of 25 ms: 75 ms holds four 16.7 ms steps.
    for _ in 0..3 {
        physics.advance(0.025, &mut |_, dt| seen.push(dt));
    }
    assert_eq!(seen.len(), 4);
    assert!(seen.iter().all(|&dt| dt == FIXED_DT));
    // A stall is capped, and its excess is not owed later.
    assert_eq!(physics.advance(2.0, &mut |_, _| {}), MAX_STEPS_PER_ADVANCE);
    assert!(physics.advance(0.0, &mut |_, _| {}) <= 1);
}

#[test]
fn a_frozen_world_holds_every_pose_until_stepped_by_hand() {
    let mut physics = Physics::new();
    let body = ball(&mut physics, 3.0);
    physics.set_frozen(true);
    let mut hooked = 0;
    for _ in 0..30 {
        assert_eq!(physics.advance(1.0 / 30.0, &mut |_, _| hooked += 1), 0);
    }
    assert_eq!(hooked, 0);
    assert_eq!(physics.body_pose(body).unwrap().position, [0.0, 0.0, 3.0]);
    physics.step_fixed(10, &mut |_, _| {});
    assert!(physics.body_pose(body).unwrap().position[2] < 3.0);
    assert_eq!(physics.steps(), 10);
}

#[test]
fn a_stated_mass_and_centre_replace_the_colliders() {
    let mut physics = Physics::new();
    let shape = ColliderDesc::new(Shape::Cuboid { half_extents: [1.0, 0.5, 0.25] }, Pose::IDENTITY, groups::PROP);
    let desc = BodyDesc { mass: Some(1500.0), centre_of_mass: Some([0.2, 0.0, -0.1]), ..BodyDesc::dynamic(Pose::IDENTITY) };
    let body = physics.add_body(&desc, &[shape]);
    let props = physics.world.bodies[body.0].mass_properties().local_mprops;
    assert!((props.mass() - 1500.0).abs() < 1e-2, "mass {}", props.mass());
    assert_eq!(props.local_com.to_array(), [0.2, 0.0, -0.1]);
}

#[test]
fn clearing_the_region_keeps_the_callers_bodies_and_stale_ids_answer_none() {
    let mut physics = Physics::new();
    floor(&mut physics, Owner::Region);
    let shape = ColliderDesc::new(Shape::Ball { radius: 0.3 }, Pose::IDENTITY, groups::PROP);
    let prop = physics.add_body(&BodyDesc { owner: Owner::Region, ..BodyDesc::dynamic(Pose::at([0.0, 0.0, 1.0])) }, std::slice::from_ref(&shape));
    let car = physics.add_body(&BodyDesc::dynamic(Pose::at([3.0, 0.0, 1.0])), &[shape]);
    physics.clear_region();
    assert_eq!(physics.region_generation(), 1);
    assert!(physics.body_pose(prop).is_none());
    assert!(physics.body_pose(car).is_some());
    assert_eq!(physics.counts(), (1, 1));
}

#[test]
fn a_ray_meets_the_nearest_collider_of_its_groups() {
    let mut physics = Physics::new();
    floor(&mut physics, Owner::Caller);
    let body = ball(&mut physics, 2.0);
    let down = physics.cast_ray([0.0, 0.0, 10.0], [0.0, 0.0, -1.0], 100.0, groups::ALL, None).unwrap();
    assert_eq!(down.body, Some(body));
    assert!((down.point[2] - 2.5).abs() < 1e-3);
    let ground = physics.cast_ray([0.0, 0.0, 10.0], [0.0, 0.0, -1.0], 100.0, groups::STATIC_WORLD, None).unwrap();
    assert!(ground.body.is_none());
    assert!(ground.point[2].abs() < 1e-3);
    assert!((ground.normal[2] - 1.0).abs() < 1e-3);
}

#[test]
fn a_cylinder_stands_along_z() {
    let mut physics = Physics::new();
    let post = ColliderDesc::new(Shape::Cylinder { half_height: 2.0, radius: 0.25 }, Pose::IDENTITY, groups::STATIC_WORLD);
    physics.add_static(&post, Owner::Caller);
    let top = physics.cast_ray([0.0, 0.0, 10.0], [0.0, 0.0, -1.0], 100.0, groups::ALL, None).unwrap();
    assert!((top.point[2] - 2.0).abs() < 1e-3, "top at {}", top.point[2]);
}

#[test]
fn a_ball_dropped_from_high_lands_on_a_triangle_mesh_far_from_the_origin() {
    let mut physics = Physics::new();
    let vertices = vec![[-50.0, -50.0, 0.0], [50.0, -50.0, 0.0], [50.0, 50.0, 0.0], [-50.0, 50.0, 0.0]];
    let ground = ColliderDesc::new(Shape::TriMesh { vertices, triangles: vec![[0, 1, 2], [0, 2, 3]] }, Pose::at([-2000.0, -3000.0, 10.0]), groups::STATIC_WORLD);
    physics.add_static(&ground, Owner::Region).unwrap();
    let shape = ColliderDesc::new(Shape::Ball { radius: 0.25 }, Pose::IDENTITY, groups::PROP);
    let body = physics.add_body(&BodyDesc::dynamic(Pose::at([-2001.0, -3002.0, 30.0])), &[shape]);
    physics.step_fixed(300, &mut |_, _| {});
    let rest = physics.body_pose(body).unwrap().position[2];
    assert!((rest - 10.25).abs() < 0.1, "resting at {rest}");
}

#[test]
fn a_ray_cast_between_adding_bodies_does_not_stop_them() {
    let mut physics = Physics::new();
    floor(&mut physics, Owner::Caller);
    let first = ball(&mut physics, 5.0);
    physics.cast_ray([0.0, 0.0, 10.0], [0.0, 0.0, -1.0], 100.0, groups::ALL, None);
    let second = ball(&mut physics, 8.0);
    physics.cast_ray([3.0, 0.0, 10.0], [0.0, 0.0, -1.0], 100.0, groups::ALL, None);
    physics.step_fixed(30, &mut |_, _| {});
    assert!(physics.body_pose(first).unwrap().position[2] < 5.0);
    assert!(physics.body_pose(second).unwrap().position[2] < 8.0);
}
