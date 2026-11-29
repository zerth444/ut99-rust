use std::collections::HashMap;
use std::{io, path::Path, sync::Arc};

use crate::map::{Face, Vec3};
use crate::package::{Package, Reader};
use crate::texture::Texture;

pub struct LightIndex {
    offset: i32,
    pan: [f32; 2],
    width: usize,
    height: usize,
    scale: [f32; 2],
    actors: i32,
}

impl LightIndex {
    pub fn read(reader: &mut Reader<'_>) -> io::Result<Self> {
        let offset = reader.u32()? as i32;
        let pan = [reader.f32()?, reader.f32()?];
        reader.f32()?; // Reserved Z component.
        Ok(Self {
            offset,
            pan,
            width: reader.index()?,
            height: reader.index()?,
            scale: [reader.f32()?, reader.f32()?],
            actors: reader.u32()? as i32,
        })
    }
}

pub struct Light {
    pub(crate) id: i32,
    position: Vec3,
    color: [f32; 3],
    radius: f32,
    flicker: bool,
    trigger: Option<TriggerLight>,
}

struct TriggerLight {
    tag: Option<usize>,
    change_time: f32,
    toggle: bool,
    alpha: f32,
    target: f32,
}

impl Light {
    pub(crate) fn position(&self) -> Vec3 {
        self.position
    }
    pub(crate) fn reaches(&self, point: Vec3) -> bool {
        let offset = self.position - point;
        offset.dot(offset) < self.radius * self.radius
    }

    fn animated(&self) -> bool {
        self.flicker || self.trigger.is_some()
    }

    pub(crate) fn gain(&self, time: f32) -> Option<u8> {
        if let Some(trigger) = &self.trigger {
            return Some((trigger.alpha.sqrt() * 255.0).round() as u8);
        }
        self.flicker.then(|| {
            // Each lamp changes independently on the level clock.
            let tick = (time * 25.0) as u32;
            let seed = tick.wrapping_mul(0x9e3779b9).wrapping_add(self.id as u32);
            let hash = (seed ^ (seed >> 16)).wrapping_mul(0x85ebca6b);
            if hash >> 31 == 0 { 0 } else { 255 }
        })
    }

    #[cfg(windows)]
    pub(crate) fn scene_event(&mut self, event: usize) {
        if let Some(trigger) = &mut self.trigger
            && trigger.tag == Some(event)
        {
            trigger.target = if trigger.toggle {
                1.0 - trigger.target
            } else {
                1.0
            };
        }
    }

    #[cfg(windows)]
    pub(crate) fn tick(&mut self, dt: f32) {
        if let Some(trigger) = &mut self.trigger {
            let step = if trigger.change_time > 0.0 {
                dt / trigger.change_time
            } else {
                1.0
            };
            trigger.alpha += (trigger.target - trigger.alpha).clamp(-step, step);
        }
    }
}

pub struct Corona {
    pub position: Vec3,
    pub tag: Option<usize>,
    pub attach_tag: Option<usize>,
    pub scale: f32,
    pub color: [f32; 3],
    pub texture: Arc<Texture>,
}

pub fn read_coronas(package: &Package<'_>, path: &Path) -> io::Result<Vec<Corona>> {
    let mut pending = Vec::new();
    for actor in &package.exports {
        if !matches!(
            package.object_name(actor.class),
            Some("Light" | "TriggerLight" | "Spotlight")
        ) {
            continue;
        }
        let mut props = package.properties(actor)?;
        let (mut corona, mut skin, mut position, mut scale, mut hue, mut saturation) =
            (false, 0, Vec3::default(), 1.0, 0, 255);
        let mut tag = None;
        let mut attach_tag = None;
        while let Some(prop) = props.next_tag()? {
            let mut value = prop.value;
            match prop.name {
                "bCorona" => corona = prop.boolean.unwrap_or(false),
                "Skin" => skin = value.compact()?,
                "Location" => position = Vec3::read(&mut value)?,
                "Tag" => tag = Some(value.index()?),
                "AttachTag" => attach_tag = Some(value.index()?),
                "DrawScale" => scale = value.f32()?,
                "LightHue" => hue = value.byte()?,
                "LightSaturation" => saturation = value.byte()?,
                _ => {}
            }
        }
        if corona && skin != 0 && scale > 0.0 {
            pending.push((
                position,
                scale,
                hue_color(hue, saturation, 255).map(|channel| channel / 1.85),
                skin,
                tag,
                attach_tag,
            ));
        }
    }
    let textures =
        crate::texture::load_materials(package, path, pending.iter().map(|entry| entry.3), false);
    Ok(pending
        .into_iter()
        .filter_map(|(position, scale, color, skin, tag, attach_tag)| {
            Some(Corona {
                position,
                tag,
                attach_tag,
                scale,
                color,
                texture: textures.get(&skin)?.clone(),
            })
        })
        .collect())
}

pub fn actor_lighting<'a>(
    lights: impl IntoIterator<Item = &'a Light>,
    position: Vec3,
    normal: Vec3,
    time: f32,
) -> [f32; 3] {
    actor_lighting_with_ambient(lights, position, normal, time, [0.22; 3])
}

pub(crate) fn actor_lighting_with_ambient<'a>(
    lights: impl IntoIterator<Item = &'a Light>,
    position: Vec3,
    normal: Vec3,
    time: f32,
    mut color: [f32; 3],
) -> [f32; 3] {
    for light in lights {
        let offset = light.position - position;
        let distance = offset.dot(offset).sqrt();
        if distance < light.radius {
            let facing = if distance > 0.01 {
                normal.dot(offset) / distance
            } else {
                1.0
            };
            let strength = (1.0 - distance / light.radius).powi(2) * (0.2 + 0.8 * facing.max(0.0));
            let gain = f32::from(light.gain(time).unwrap_or(255)) / 255.0;
            for (channel, source) in color.iter_mut().zip(light.color) {
                *channel += source * strength * gain;
            }
        }
    }
    color.map(|channel| channel.min(1.8))
}

pub fn read_lights(package: &Package<'_>, refs: &[i32]) -> io::Result<HashMap<i32, Light>> {
    let mut lights = HashMap::new();
    for &id in refs {
        if id <= 0 || lights.contains_key(&id) {
            continue;
        }
        let Some(actor) = package.exports.get(id as usize - 1) else {
            continue;
        };
        let mut props = package.properties(actor)?;
        let mut position = Vec3::default();
        let mut hue = 0;
        let mut saturation = 255;
        let mut brightness = 64;
        let mut radius = 64;
        let mut active = true;
        let mut flicker = false;
        let mut trigger =
            (package.object_name(actor.class) == Some("TriggerLight")).then_some(TriggerLight {
                tag: None,
                change_time: 0.0,
                toggle: false,
                alpha: 0.0,
                target: 0.0,
            });
        while let Some(prop) = props.next_tag()? {
            let mut value = prop.value;
            match prop.name {
                "Location" => position = Vec3::read(&mut value)?,
                "LightHue" => hue = value.byte()?,
                "LightSaturation" => saturation = value.byte()?,
                "LightBrightness" => brightness = value.byte()?,
                "LightRadius" => radius = value.byte()?,
                "LightType" => {
                    let kind = value.byte()?;
                    active = kind != 0;
                    flicker = kind == 4; // LT_Flicker
                }
                _ => {}
            }
            if let Some(trigger) = &mut trigger {
                match prop.name {
                    "Tag" => trigger.tag = Some(value.index()?),
                    "ChangeTime" => trigger.change_time = value.f32()?,
                    "bInitiallyOn" if prop.boolean == Some(true) => {
                        trigger.alpha = 1.0;
                        trigger.target = 1.0;
                    }
                    "InitialState" => {
                        trigger.toggle = package.name(value.index()?)? == "TriggerToggle"
                    }
                    _ => {}
                }
            }
        }
        let color = hue_color(hue, saturation, brightness);
        lights.insert(
            id,
            Light {
                id,
                position,
                color,
                flicker,
                trigger,
                radius: if active {
                    (f32::from(radius) + 1.0) * 25.0
                } else {
                    0.0
                },
            },
        );
    }
    Ok(lights)
}

pub(crate) fn hue_color(hue: u8, saturation: u8, brightness: u8) -> [f32; 3] {
    let hue = f32::from(hue) / 85.0;
    let fraction = hue.fract();
    let gray = f32::from(saturation) / 255.0;
    let falling = 1.0 - fraction * (1.0 - gray);
    let rising = gray + fraction * (1.0 - gray);
    let value = (f32::from(brightness) / 255.0).sqrt() * 1.85;
    let color = match hue as u8 {
        0 => [falling, rising, gray],
        1 => [gray, falling, rising],
        _ => [rising, gray, falling],
    };
    color.map(|channel| channel * value)
}

pub(crate) fn zone_ambient(package: &Package<'_>, actor: i32) -> io::Result<[f32; 3]> {
    let (mut hue, mut saturation, mut brightness) = (0, 255, 0);
    if let Some(export) = usize::try_from(actor)
        .ok()
        .and_then(|index| index.checked_sub(1))
        .and_then(|index| package.exports.get(index))
    {
        let mut props = package.properties(export)?;
        while let Some((name, mut value)) = props.next()? {
            match name {
                "AmbientHue" => hue = value.byte()?,
                "AmbientSaturation" => saturation = value.byte()?,
                "AmbientBrightness" => brightness = value.byte()?,
                _ => {}
            }
        }
    }
    Ok(hue_color(hue, saturation, brightness))
}

pub(crate) struct BurstLight {
    pub position: Vec3,
    pub radius: f32,
    pub color: [f32; 3],
}

pub struct Lightmap {
    width: usize,
    height: usize,
    pan: [f32; 2],
    scale: [f32; 2],
    colors: Vec<[f32; 3]>,
    animated: Vec<(i32, Vec<[f32; 3]>)>,
}

impl Lightmap {
    pub(crate) fn gpu_data(&self) -> (usize, usize, [f32; 2], [f32; 2], &[[f32; 3]]) {
        (self.width, self.height, self.pan, self.scale, &self.colors)
    }
    pub fn bake(
        face: &Face,
        index: &LightIndex,
        masks: &[u8],
        refs: &[i32],
        lights: &HashMap<i32, Light>,
        ambient: [f32; 3],
        animated_lights: bool,
    ) -> Option<Self> {
        let width = index.width;
        let height = index.height;
        if width == 0 || height == 0 || index.scale.iter().any(|&scale| scale <= 0.0) {
            return None;
        }
        let u_cross = face.v_axis.cross(face.normal);
        let determinant = face.u_axis.dot(u_cross);
        if determinant.abs() < 0.00001 {
            return None;
        }
        let pitch = width.div_ceil(8);
        let stride = pitch.checked_mul(height)?;
        let offset = usize::try_from(index.offset).ok()?;
        let actors = refs.get(usize::try_from(index.actors).ok()?..)?;
        let end = actors.iter().position(|&id| id == 0)?;
        let masks = masks.get(offset..offset.checked_add(stride.checked_mul(end)?)?)?;
        if end == 0 {
            return None;
        }

        let step_u = u_cross * (index.scale[0] / determinant);
        let step_v = face.normal.cross(face.u_axis) * (index.scale[1] / determinant);
        let origin = face.origin
            + u_cross * (index.pan[0] / determinant)
            + face.normal.cross(face.u_axis) * (index.pan[1] / determinant);
        let mut colors = vec![ambient; width.checked_mul(height)?];
        let mut animated = Vec::new();
        for (slot, id) in actors[..end].iter().enumerate() {
            let Some(light) = lights.get(id).filter(|light| light.radius > 0.0) else {
                continue;
            };
            let mask = &masks[slot * stride..(slot + 1) * stride];
            let layer = if animated_lights && light.animated() {
                animated.push((*id, vec![[0.0; 3]; colors.len()]));
                &mut animated.last_mut()?.1
            } else {
                &mut colors
            };
            for y in 0..height {
                for x in 0..width {
                    let point = origin + step_u * x as f32 + step_v * y as f32;
                    let to_light = light.position - point;
                    let distance = to_light.dot(to_light).sqrt();
                    if distance >= light.radius {
                        continue;
                    }
                    let fraction = (distance / light.radius).max(0.01);
                    let attenuation =
                        ((1.0 - fraction).powi(2) * (1.0 + 2.0 * fraction) / fraction).min(1.0);
                    let angle = (to_light.dot(face.normal).abs() / distance.max(1.0)).min(1.0);
                    let mut visibility = 0.0;
                    for (dy, wy) in [(-1, 1.0), (0, 2.0), (1, 1.0)] {
                        let row = y.saturating_add_signed(dy).min(height - 1) * pitch;
                        for (dx, wx) in [(-1, 1.0), (0, 2.0), (1, 1.0)] {
                            let col = x.saturating_add_signed(dx).min(width - 1);
                            if mask[row + col / 8] & (1 << (col % 8)) != 0 {
                                visibility += wx * wy;
                            }
                        }
                    }
                    let amount = visibility * (1.0 / 16.0) * angle * attenuation;
                    for (channel, light) in layer[y * width + x].iter_mut().zip(light.color) {
                        *channel += light * amount;
                    }
                }
            }
        }
        Some(Self {
            width,
            height,
            pan: index.pan,
            scale: index.scale,
            colors,
            animated,
        })
    }

    pub(crate) fn light_burst(
        &self,
        face: &Face,
        lights: &[BurstLight],
        collision: &crate::collision::Collision,
        base: &[[f32; 3]],
    ) -> Option<Vec<[f32; 3]>> {
        let across_u = face.v_axis.cross(face.normal);
        let across_v = face.normal.cross(face.u_axis);
        let determinant = face.u_axis.dot(across_u);
        if determinant.abs() < 0.00001 {
            return None;
        }
        let u = across_u * (self.scale[0] / determinant);
        let v = across_v * (self.scale[1] / determinant);
        let start = face.origin
            + across_u * (self.pan[0] / determinant)
            + across_v * (self.pan[1] / determinant);
        let end_u = u * (self.width - 1) as f32;
        let end_v = v * (self.height - 1) as f32;
        let center = start + (end_u + end_v) * 0.5;
        let half_diagonal = (end_u.dot(end_u).sqrt() + end_v.dot(end_v).sqrt()) * 0.5;
        let mut result: Option<Vec<[f32; 3]>> = None;
        for light in lights {
            let offset = light.position - center;
            if offset.dot(face.normal) < 0.0
                || offset.dot(offset) > (light.radius + half_diagonal).powi(2)
            {
                continue;
            }
            let relative = light.position - face.origin;
            let closest_x = ((relative.dot(face.u_axis) - self.pan[0]) / self.scale[0])
                .clamp(0.0, (self.width - 1) as f32);
            let closest_y = ((relative.dot(face.v_axis) - self.pan[1]) / self.scale[1])
                .clamp(0.0, (self.height - 1) as f32);
            let closest = start + u * closest_x + v * closest_y + face.normal;
            if collision
                .ray(light.position, closest - light.position)
                .is_some()
            {
                continue;
            }
            for y in 0..self.height {
                for x in 0..self.width {
                    let point = start + u * x as f32 + v * y as f32;
                    let delta = light.position - point;
                    let distance = delta.dot(delta).sqrt();
                    if distance >= light.radius || distance <= 0.01 {
                        continue;
                    }
                    let fraction = (distance / light.radius).max(0.01);
                    let falloff =
                        ((1.0 - fraction).powi(2) * (1.0 + 2.0 * fraction) / fraction).min(1.0);
                    let amount = falloff * delta.dot(face.normal).max(0.0) / distance;
                    let colors = result.get_or_insert_with(|| base.to_vec());
                    for (channel, color) in colors[y * self.width + x].iter_mut().zip(light.color) {
                        *channel += amount * color;
                    }
                }
            }
        }
        result
    }

    pub(crate) fn animated_ids(&self) -> impl Iterator<Item = i32> + '_ {
        self.animated.iter().map(|(id, _)| *id)
    }

    pub(crate) fn combine(&self, gains: &[u8]) -> Vec<[f32; 3]> {
        let mut colors = self.colors.clone();
        for ((_, contribution), &gain) in self.animated.iter().zip(gains) {
            if gain == 0 {
                continue;
            }
            let gain = f32::from(gain) / 255.0;
            for (color, extra) in colors.iter_mut().zip(contribution) {
                for (channel, extra) in color.iter_mut().zip(extra) {
                    *channel += extra * gain;
                }
            }
        }
        colors
    }

    pub fn sample(&self, u: f32, v: f32, colors: Option<&[[f32; 3]]>) -> [f32; 3] {
        let x = ((u - self.pan[0]) / self.scale[0]).clamp(0.0, (self.width - 1) as f32);
        let y = ((v - self.pan[1]) / self.scale[1]).clamp(0.0, (self.height - 1) as f32);
        let x0 = x as usize;
        let y0 = y as usize;
        let x1 = (x0 + 1).min(self.width - 1);
        let y1 = (y0 + 1).min(self.height - 1);
        let colors = colors.unwrap_or(&self.colors);
        let top = colors[y0 * self.width + x0];
        let right = colors[y0 * self.width + x1];
        let bottom = colors[y1 * self.width + x0];
        let corner = colors[y1 * self.width + x1];
        std::array::from_fn(|i| {
            let a = top[i] + (right[i] - top[i]) * x.fract();
            let b = bottom[i] + (corner[i] - bottom[i]) * x.fract();
            a + (b - a) * y.fract()
        })
    }
}
