use std::{collections::HashMap, sync::Arc};

use crate::game::{ArmorKind, Practice, Weapon, WeaponAssets};
use crate::render::Frame;
use crate::texture::{Texture, TextureImage};

const BLUE: [f32; 3] = [0.0, 0.0, 254.0 / 255.0];
const TEAM_COLORS: [[f32; 3]; 2] = [[1.0, 0.0, 0.0], BLUE];
const WHITE: [f32; 3] = [1.0; 3];
const GOLD: [f32; 3] = [1.0, 1.0, 0.0];

pub struct State {
    pub hud_scale: f32,
    pub team: Option<usize>,
    pub time: f32,
    pub pickup_time: f32,
    pub score: i16,
    pub health: u16,
    pub armor: [u16; 3],
    pub boots: bool,
    pub amplified: bool,
    pub rocket_locked: bool,
    pub crosshair_visible: bool,
    pub weapon: Weapon,
    pub pending: Weapon,
    pub ammo: Option<u16>,
    pub owned: [bool; Weapon::ALL.len()],
    pub fractions: [Option<f32>; Weapon::ALL.len()],
}

impl State {
    fn tint(&self) -> [f32; 3] {
        TEAM_COLORS
            .get(self.team.unwrap_or(1))
            .copied()
            .unwrap_or(BLUE)
    }

    pub fn practice(game: &Practice, arsenal: &HashMap<Weapon, WeaponAssets>) -> Self {
        let mut owned = [false; Weapon::ALL.len()];
        for weapon in game.owned() {
            owned[weapon as usize] = true;
        }
        Self {
            hud_scale: game.hud_scale,
            team: None,
            time: game.time,
            pickup_time: game.pickup_time,
            score: game.score,
            health: game.health,
            armor: [ArmorKind::Belt, ArmorKind::Chest, ArmorKind::Thigh]
                .map(|kind| game.armor_charge(kind)),
            boots: game.has_jump_boots(),
            amplified: game.damage_amp_active(),
            rocket_locked: game.rocket_locked,
            crosshair_visible: game.death.is_none() && !game.scoped(),
            weapon: game.weapon,
            pending: game.pending_weapon(),
            ammo: game.ammo(),
            owned,
            fractions: Weapon::ALL.map(|weapon| game.ammo_fraction(weapon, arsenal)),
        }
    }
}

#[derive(Default)]
pub struct Art {
    pub elements: Option<Arc<Texture>>,
    pub weapons: Option<Arc<Texture>>,
    pub crosshair: Option<Arc<Texture>>,
    pub doll: Option<Arc<Texture>>,
    pub belt: Option<Arc<Texture>>,
    pub amp: Option<Arc<Texture>>,
    #[cfg(windows)]
    pub announcement_fonts: [Option<crate::frontend::font::MenuFont>; 8],
    #[cfg(windows)]
    pub radio_fonts: [Option<crate::frontend::font::MenuFont>; 4],
}

impl Art {
    #[cfg(windows)]
    pub(crate) fn announcement_font(
        &self,
        width: usize,
        large: bool,
    ) -> Option<&crate::frontend::font::MenuFont> {
        const SIZES: [usize; 8] = [12, 16, 18, 20, 22, 24, 30, 36];
        let ideal = if large { width / 40 } else { (width + 32) / 50 };
        self.announcement_fonts
            .iter()
            .zip(SIZES)
            .filter_map(|(font, size)| Some((font.as_ref()?, size.abs_diff(ideal))))
            .min_by_key(|&(_, difference)| difference)
            .map(|(font, _)| font)
    }

    #[cfg(windows)]
    pub(crate) fn radio_font(&self, width: usize) -> Option<&crate::frontend::font::MenuFont> {
        let slot = match width {
            0..640 => 0,
            640..800 => 1,
            800..1024 => 2,
            _ => 3,
        };
        self.radio_fonts[..=slot]
            .iter()
            .rev()
            .find_map(Option::as_ref)
    }
    pub fn ready(&self) -> bool {
        self.elements.is_some() && self.weapons.is_some()
    }

    pub fn draw_ctf_info(
        &self,
        frame: &mut Frame,
        icons: [&Texture; 2],
        scores: [i16; 2],
        hud_scale: f32,
    ) {
        let width = frame.width as f32;
        let height = frame.height as f32;
        let scale = hud_scale * width / 1280.0;
        for (team, ((icon, score), tint)) in
            icons.into_iter().zip(scores).zip(TEAM_COLORS).enumerate()
        {
            let y = height - (350.0 + 150.0 * team as f32) * scale;
            let (w, h) = icon.size();
            art(
                frame,
                icon.image(0.0),
                [width - 70.0 * scale, y, w * 2.0 * scale, h * 2.0 * scale],
                [0.0, 0.0, w, h],
                tint,
            );
            if let Some(elements) = &self.elements {
                number(
                    frame,
                    elements.image(0.0),
                    i32::from(score),
                    width - 144.0 * scale,
                    y + 14.0 * scale,
                    scale,
                    tint,
                );
            }
        }
    }

    #[cfg(windows)]
    pub(crate) fn draw_team_scores(
        &self,
        frame: &mut Frame,
        icons: &[Option<Arc<Texture>>; 3],
        scores: [Option<i16>; 2],
        hud_scale: f32,
    ) {
        let width = frame.width as f32;
        let height = frame.height as f32;
        let scale = hud_scale * width / 1280.0;
        let font = match frame.width {
            ..512 => self.radio_fonts[0].as_ref(),
            512..640 => self.announcement_fonts[1].as_ref(),
            640..800 => self.announcement_fonts[3].as_ref(),
            800..1024 => self.announcement_fonts[4].as_ref(),
            _ => self.announcement_fonts[6].as_ref(),
        };
        for (team, (score, color)) in scores
            .into_iter()
            .zip([[1.0, 0.0, 0.0], [0.0, 0.5, 1.0]])
            .enumerate()
        {
            let Some(score) = score else { continue };
            let y = height - (336.0 + 128.0 * team as f32) * scale;
            if let Some(icon) = &icons[team] {
                let (w, h) = icon.size();
                art(
                    frame,
                    icon.image(0.0),
                    [width - 64.0 * scale, y, w * scale, h * scale],
                    [0.0, 0.0, w, h],
                    color,
                );
            }
            let right = width - 66.0 * scale;
            if let Some(font) = font {
                let label = score.to_string();
                let x = right - font.width(&label) as f32;
                let y = y + (64.0 * scale - font.line_height() as f32) * 0.5;
                font.draw_glyphs(frame, x, y, 1.0, &label, Some(color));
            } else if let Some(elements) = &self.elements {
                number(
                    frame,
                    elements.image(0.0),
                    i32::from(score),
                    right - 70.0 * scale,
                    y + 16.0 * scale,
                    scale,
                    color,
                );
            }
        }
    }

    pub fn draw(&self, frame: &mut Frame, game: &State, arsenal: &HashMap<Weapon, WeaponAssets>) {
        let width = frame.width as f32;
        let height = frame.height as f32;
        let scale = game.hud_scale * width / 1280.0;
        if let (Some(elements), Some(weapons)) = (&self.elements, &self.weapons) {
            self.status(frame, game, elements.image(0.0), width, scale);
            let bar_fraction = (game.hud_scale * if width < 400.0 { 1.0 } else { 0.8 }).min(1.0);
            let weapon_scale = bar_fraction * width / 1280.0;
            let row_width = bar_fraction * width;
            let ammo_y = height
                - if row_width <= width - 255.0 * scale {
                    63.5
                } else {
                    127.5
                } * scale;
            let ammo_x = width - 128.0 * scale;
            let elements = elements.image(0.0);
            art(
                frame,
                elements,
                [ammo_x, ammo_y, 128.0 * scale, 64.0 * scale],
                [128.0, 192.0, 128.0, 64.0],
                game.tint(),
            );
            if let Some(ammo) = game.ammo {
                number(
                    frame,
                    elements,
                    i32::from(ammo),
                    ammo_x + 4.0 * scale,
                    ammo_y + 16.0 * scale,
                    scale,
                    WHITE,
                );
            }
            weapon_bar(
                frame,
                game,
                arsenal,
                elements,
                weapons.image(0.0),
                row_width,
                weapon_scale,
            );
            art(
                frame,
                elements,
                [0.0, ammo_y, 128.0 * scale, 64.0 * scale],
                [0.0, 128.0, 128.0, 64.0],
                game.tint(),
            );
            number(
                frame,
                elements,
                i32::from(game.score),
                40.0 * scale,
                ammo_y + 16.0 * scale,
                scale,
                WHITE,
            );
        }

        let crosshair = if game.rocket_locked {
            arsenal
                .get(&Weapon::Rocket)
                .and_then(|weapon| weapon.lock_reticle.as_ref())
                .or(self.crosshair.as_ref())
        } else {
            self.crosshair.as_ref()
        };
        if game.crosshair_visible
            && let Some(crosshair) = crosshair
        {
            let (w, h) = crosshair.size();
            let crosshair_scale = if width < 512.0 {
                0.5
            } else {
                (0.1 + width / 640.0).floor().clamp(1.0, 2.0)
            };
            let age = game.time - game.pickup_time;
            let pickup_pulse = 1.0 + (1.0 - (age * 5.0 - 1.0).abs()).max(0.0);
            let (dw, dh) = (
                w * crosshair_scale * pickup_pulse,
                h * crosshair_scale * pickup_pulse,
            );
            art(
                frame,
                crosshair.image(0.0),
                [(width - dw) * 0.5, (height - dh) * 0.5, dw, dh],
                [0.0, 0.0, w, h],
                [0.0, 240.0 / 255.0, 0.0],
            );
        }
    }

    fn status(
        &self,
        frame: &mut Frame,
        game: &State,
        elements: &TextureImage,
        width: f32,
        scale: f32,
    ) {
        let show_doll = width >= 400.0 && self.doll.is_some();
        let doll_x = if show_doll {
            width - 128.0 * scale
        } else {
            width
        };
        if let Some(doll) = self.doll.as_ref().filter(|_| show_doll) {
            let doll = doll.image(0.0);
            art(
                frame,
                doll,
                [doll_x, 0.0, 128.0 * scale, 256.0 * scale],
                [0.0, 0.0, 128.0, 256.0],
                game.tint(),
            );
            for (y, amount) in [
                (
                    0.0,
                    f32::from(game.armor[ArmorKind::Chest as usize]) / 100.0,
                ),
                (
                    64.0,
                    f32::from(game.armor[ArmorKind::Thigh as usize]) / 50.0,
                ),
                (128.0, f32::from(game.boots)),
            ] {
                if amount > 0.0 {
                    art(
                        frame,
                        doll,
                        [doll_x, y * scale, 128.0 * scale, 64.0 * scale],
                        [128.0, y, 128.0, 64.0],
                        game.tint().map(|channel| channel * amount.min(1.0)),
                    );
                }
            }
        }
        if show_doll
            && game.armor[ArmorKind::Belt as usize] > 0
            && let Some(belt) = &self.belt
        {
            let (w, h) = belt.size();
            art(
                frame,
                belt.image(0.0),
                [doll_x, 0.0, w * scale, h * scale],
                [0.0, 0.0, w, h],
                GOLD,
            );
        }
        let x = doll_x - 140.0 * scale;
        if game.amplified
            && let Some(amp) = &self.amp
        {
            let (w, h) = amp.size();
            art(
                frame,
                amp.image(0.0),
                [
                    x - w * scale - 12.0 * scale,
                    12.0 * scale,
                    w * scale,
                    h * scale,
                ],
                [0.0, 0.0, w, h],
                WHITE,
            );
        }
        let health_y = 64.0 * scale;
        let blink = if game.health < 50 {
            1.5 * game.time.rem_euclid(0.5)
        } else {
            0.0
        };
        let panel_tint = if game.health < 50 {
            game.tint().map(|color| 1.0 - blink + (color - 1.0) * blink)
        } else {
            game.tint()
        };
        let health_tint = if game.health < 50 {
            panel_tint.map(|color| color * (1.0 - blink) + (1.0 - color) * blink)
        } else {
            WHITE
        };
        art(
            frame,
            elements,
            [x, 0.0, 128.0 * scale, 64.0 * scale],
            [0.0, 192.0, 128.0, 64.0],
            game.tint(),
        );
        art(
            frame,
            elements,
            [x, health_y, 128.0 * scale, 64.0 * scale],
            [128.0, 128.0, 128.0, 64.0],
            panel_tint,
        );
        number(
            frame,
            elements,
            i32::from(game.armor.iter().sum::<u16>().min(150)),
            x + 4.0 * scale,
            16.0 * scale,
            scale,
            WHITE,
        );
        number(
            frame,
            elements,
            i32::from(game.health),
            x + 4.0 * scale,
            health_y + 16.0 * scale,
            scale,
            health_tint,
        );
    }
}

fn weapon_bar(
    frame: &mut Frame,
    game: &State,
    arsenal: &HashMap<Weapon, WeaponAssets>,
    elements: &TextureImage,
    atlas: &TextureImage,
    row_width: f32,
    scale: f32,
) {
    let base = (frame.width as f32 - row_width) * 0.5;
    let y = frame.height as f32 - 63.5 * scale;
    let current = game.weapon;
    let pending = game.pending;
    let mut slots = [None; 10];
    for weapon in Weapon::ALL
        .into_iter()
        .filter(|weapon| game.owned[*weapon as usize])
    {
        let slot = &mut slots[slot_index(weapon)];
        if slot.is_none() || weapon == current || (weapon == pending && *slot != Some(current)) {
            *slot = Some(weapon);
        }
    }
    if pending != current {
        let x = base + slot_index(pending) as f32 * row_width * 0.1;
        art(
            frame,
            atlas,
            [
                x - 64.0 * scale,
                frame.height as f32 - 96.0 * scale,
                256.0 * scale,
                128.0 * scale,
            ],
            [0.0, 128.0, 256.0, 128.0],
            GOLD,
        );
    }
    for (index, weapon) in slots.into_iter().enumerate() {
        let x = base + index as f32 * row_width * 0.1;
        let active = weapon == Some(current);
        let tint = if active || weapon == Some(pending) {
            game.tint()
        } else {
            game.tint().map(|c| c * 0.5)
        };
        let icon = weapon.and_then(|weapon| arsenal.get(&weapon)?.status_icon.as_deref());
        if (active || index == 9)
            && let Some(icon) = icon
        {
            let (w, h) = icon.size();
            frame.tile(
                icon.image(0.0),
                rect([x, y, w * scale, h * scale]),
                [0.0, 0.0, w, h],
                tint,
            );
        } else {
            art(
                frame,
                atlas,
                [x, y, 128.0 * scale, 64.0 * scale],
                [
                    (index % 4) as f32 * 64.0,
                    (index / 4) as f32 * 32.0,
                    64.0,
                    32.0,
                ],
                tint,
            );
        }
        let Some(weapon) = weapon else {
            continue;
        };
        if active {
            art(
                frame,
                atlas,
                [x, y, 128.0 * scale, 64.0 * scale],
                [128.0, 64.0, 128.0, 64.0],
                GOLD,
            );
        }
        let digit = (index + 1) % 10;
        art(
            frame,
            elements,
            [
                x + 4.0 * scale,
                y + 4.0 * scale,
                18.75 * scale,
                48.0 * scale,
            ],
            [digit as f32 * 25.0, 0.0, 25.0, 64.0],
            GOLD,
        );
        if let Some(fraction) = game.fractions[weapon as usize] {
            art(
                frame,
                elements,
                [
                    x + 4.0 * scale,
                    y + 52.0 * scale,
                    88.0 * scale * fraction.clamp(0.0, 1.0),
                    8.0 * scale,
                ],
                [64.0, 64.0, 128.0, 8.0],
                WHITE,
            );
        }
    }
}

fn number(
    frame: &mut Frame,
    texture: &TextureImage,
    value: i32,
    x: f32,
    y: f32,
    scale: f32,
    tint: [f32; 3],
) {
    let digits = value.unsigned_abs().min(9999).to_string();
    let step = (16.0 * scale).floor();
    let mut x = x + (3 - digits.len() as i32) as f32 * step;
    if value < 0 {
        x -= step;
        art(
            frame,
            texture,
            [x, y, 25.0 * scale, 64.0 * scale],
            [0.0, 64.0, 25.0, 64.0],
            tint,
        );
        x += 25.0 * scale;
    }
    for digit in digits.bytes() {
        x -= step * if digit == b'1' { 0.625 } else { 0.25 };
        art(
            frame,
            texture,
            [x, y, 25.0 * scale, 64.0 * scale],
            [f32::from(digit - b'0') * 25.0, 0.0, 25.0, 64.0],
            tint,
        );
        x += 32.0 * scale;
    }
}

fn art(
    frame: &mut Frame,
    texture: &TextureImage,
    dest: [f32; 4],
    source: [f32; 4],
    tint: [f32; 3],
) {
    frame.translucent_tile(texture, rect(dest), source, tint);
}

fn rect([x, y, w, h]: [f32; 4]) -> [i32; 4] {
    let left = x.round() as i32;
    let top = y.round() as i32;
    [
        left,
        top,
        (x + w).round() as i32 - left,
        (y + h).round() as i32 - top,
    ]
}

fn slot_index(weapon: Weapon) -> usize {
    match weapon.slot() {
        0 => 9,
        slot => usize::from(slot - 1),
    }
}
