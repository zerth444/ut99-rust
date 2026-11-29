use crate::{
    map::{Map, Vec3},
    render::Camera,
};

use super::Command;

pub(super) struct Preview {
    pub(super) camera: Camera,
    pub(super) elapsed: f32,
    armed: bool,
}

impl Preview {
    pub(super) fn new(camera: Camera) -> Self {
        Self {
            camera,
            elapsed: 0.0,
            armed: false,
        }
    }

    pub(super) fn step(&mut self, map: &Map, command: Command, dt: f32) -> bool {
        if command.jump || command.primary || command.alternate {
            if self.armed {
                return true;
            }
        } else {
            self.armed = true;
        }

        self.elapsed += dt;
        self.camera.yaw += command.look[0];
        self.camera.pitch = (self.camera.pitch + command.look[1]).clamp(-1.48, 1.48);
        let [forward, right] = command.movement;
        let down = f32::from(u8::from(command.descend));
        let movement = self.camera.look_direction() * forward + self.camera.right() * right
            - Vec3(0.0, 0.0, down);
        let speed = map.collision.profile.ground_speed * if command.walk { 0.35 } else { 1.1 };
        let delta = movement * (speed * dt / movement.dot(movement).sqrt().max(1.0));
        let start = self.camera.position;
        self.camera.position = if let Some((hit, normal)) = map.collision.ray_surface(start, delta)
        {
            let edge = hit + normal * 1.0;
            let rest = start + delta - hit;
            let slide = rest - normal * rest.dot(normal).min(0.0);
            map.collision
                .ray_surface(edge, slide)
                .map_or(edge + slide, |(hit, normal)| hit + normal * 1.0)
        } else {
            start + delta
        };
        false
    }
}
