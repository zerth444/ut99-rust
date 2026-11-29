use std::sync::Arc;

use crate::{
    map::Vec3,
    texture::{Texture, TextureImage},
};

#[derive(Clone, Copy)]
pub(crate) enum FlashKind {
    Damage,
    Corroded,
    Drowned,
}

#[derive(Default)]
pub(crate) struct DamageFlash {
    target_darken: f32,
    target_fog: Vec3,
    darken: f32,
    fog: Vec3,
}

impl DamageFlash {
    pub(crate) fn hit(&mut self, damage: u16, kind: FlashKind) {
        let damage = f32::from(damage.clamp(20, 60));
        let (darken, fog) = match kind {
            FlashKind::Damage => (0.019 * damage, Vec3(26.5, 4.5, 4.5) * damage),
            FlashKind::Corroded => (0.01171875 * damage, Vec3(9.375, 14.0625, 4.6875) * damage),
            FlashKind::Drowned => (0.390, Vec3(312.5, 468.75, 468.75)),
        };
        self.target_darken = darken;
        self.target_fog = fog * 0.001;
    }

    pub(crate) fn advance(&mut self, dt: f32) {
        let dt = dt.clamp(0.0, 0.1);
        self.darken += (self.target_darken - self.darken) * (10.0 * dt);
        self.fog = self.fog + (self.target_fog - self.fog) * (10.0 * dt);
        self.target_darken *= 1.0 - 2.0 * dt;
        self.target_fog = self.target_fog * (1.0 - 2.0 * dt);
        if self.darken < 0.019 {
            self.darken = 0.0;
        }
        let visible = |v: f32| if v < 0.003 { 0.0 } else { v };
        self.fog = Vec3(
            visible(self.fog.0),
            visible(self.fog.1),
            visible(self.fog.2),
        );
    }

    pub(crate) fn view(&self) -> (f32, Vec3) {
        // UE1's EndFlash doubles the scale and clamps it before compositing.
        ((2.0 * (1.0 - self.darken)).clamp(0.0, 1.0), self.fog)
    }
}

#[derive(Default)]
pub(crate) struct BloodArt {
    pub frames: Vec<Vec<Vec3>>,
    pub rate: f32,
    pub drops: Vec<Arc<Texture>>,
    pub puff: Option<Arc<Texture>>,
    pub puff_scale: f32,
    pub puff_lifetime: f32,
    pub splats: Vec<Arc<Texture>>,
    pub splat_scale: f32,
    pub splat_lifetime: f32,
}

impl BloodArt {
    pub fn duration(&self) -> f32 {
        (self.frames.len() as f32 / self.rate.max(1.0)).max(self.puff_lifetime)
    }
}

pub(crate) struct BloodHit {
    pub origin: Vec3,
    pub direction: Vec3,
    pub born: f32,
}

impl BloodHit {
    pub fn draw<'a>(
        &self,
        art: &'a BloodArt,
        time: f32,
        mut particle: impl FnMut(Vec3, &'a TextureImage, f32, bool),
    ) {
        let age = (time - self.born).max(0.0);
        let frame = (age * art.rate) as usize;
        if age < art.puff_lifetime
            && let Some(puff) = &art.puff
        {
            particle(
                self.origin,
                puff.image_once(age / art.puff_lifetime),
                art.puff_scale,
                true,
            );
        }
        if let Some(points) = art.frames.get(frame)
            && !art.drops.is_empty()
        {
            let (right, up) = super::shock::axes(self.direction);
            for (index, &Vec3(x, y, z)) in points.iter().enumerate() {
                let drop = &art.drops[index % art.drops.len()];
                particle(
                    self.origin + self.direction * x + right * y + up * z,
                    drop.image(0.0),
                    0.17,
                    false,
                );
            }
        }
    }
}
