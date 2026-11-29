use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::Path,
    sync::Arc,
};

pub(crate) mod characters;

pub(crate) const GIB_FAMILIES: usize = 6;

pub(crate) const COUNTDOWN_SECONDS: [u16; 14] = [300, 180, 60, 30, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1];

use crate::game::ordnance::{self, Kind};
use crate::game::shock;
use crate::game::{ActorClips, Flash, Item, Motion, RocketAnimations, Weapon, WeaponAssets};
use crate::map::{Face, Vec3, material_color, native_data};
use crate::mover::{product, read_rotation, rotate, unit};
use crate::package::{Export, Package, Properties, Reader, invalid};
use crate::sound::Wave;
use crate::texture::{Texture, export_path, import_path};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct Object {
    package: usize,
    export: usize,
}

struct Assets<'a> {
    packages: Vec<Package<'a>>,
    names: HashMap<String, usize>,
    references: HashMap<(usize, i32), Option<Object>>,
}

impl<'a> Assets<'a> {
    fn object(&self, object: Object) -> (&Package<'a>, &Export) {
        let package = &self.packages[object.package];
        (package, &package.exports[object.export])
    }

    fn resolve(&mut self, package: usize, reference: i32) -> Option<Object> {
        if reference > 0 {
            let export = reference as usize - 1;
            return self.packages[package]
                .exports
                .get(export)
                .map(|_| Object { package, export });
        }
        if reference == 0 {
            return None;
        }
        *self
            .references
            .entry((package, reference))
            .or_insert_with(|| {
                let source = &self.packages[package];
                let import = source.imports.get(reference.unsigned_abs() as usize - 1)?;
                let class = source.name(import.class).ok()?;
                let (name, path) = import_path(source, reference)?;
                let package = *self.names.get(&name)?;
                let target = &self.packages[package];
                let export = target.exports.iter().position(|item| {
                    let kind = target.object_name(item.class).unwrap_or("Class");
                    kind.eq_ignore_ascii_case(class)
                        && export_path(target, item).as_ref() == Some(&path)
                })?;
                Some(Object { package, export })
            })
    }
}

#[derive(Clone, Copy, Default)]
struct Appearance {
    hidden: bool,
    unlit: bool,
    environment_map: bool,
    draw_type: u8,
    mesh: Option<Object>,
    player_mesh: Option<Object>,
    pickup_mesh: Option<Object>,
    pickup_scale: Option<f32>,
    held_mesh: Option<Object>,
    held_scale: Option<f32>,
    mass: Option<f32>,
    status_icon: Option<Object>,
    player_offset: Option<Vec3>,
    player_scale: Option<f32>,
    bob_damping: Option<f32>,
    fire_sound: Option<Object>,
    alt_sound: Option<Object>,
    pickup_sound: Option<Object>,
    select_sound: Option<Object>,
    flash_texture: Option<Object>,
    flash_variations: [Option<Object>; 5],
    flash_enabled: Option<bool>,
    flash_scale: Option<f32>,
    flash_y: Option<f32>,
    flash_o: Option<f32>,
    flash_length: Option<f32>,
    flash_size: Option<u32>,
    fire_offset: Option<Vec3>,
    ammo_class: Option<Object>,
    pickup_ammo: Option<u16>,
    ammo_amount: Option<u16>,
    max_ammo: Option<u16>,
    respawn_time: Option<f32>,
    charge: Option<u16>,
    healing_amount: Option<u16>,
    super_heal: Option<bool>,
    collision_radius: Option<f32>,
    collision_height: Option<f32>,
    lifetime: Option<f32>,
    skin: Option<Object>,
    texture: Option<Object>,
    multiskins: [Option<Object>; 8],
    scale: f32,
    ambient_glow: Option<u8>,
    scale_glow: Option<f32>,
}

struct VisualProperties {
    hidden: Option<bool>,
    unlit: Option<bool>,
    environment_map: Option<bool>,
    draw_type: Option<u8>,
    mesh: Option<i32>,
    player_mesh: Option<i32>,
    pickup_mesh: Option<i32>,
    pickup_scale: Option<f32>,
    held_mesh: Option<i32>,
    held_scale: Option<f32>,
    mass: Option<f32>,
    status_icon: Option<i32>,
    player_offset: Option<Vec3>,
    player_scale: Option<f32>,
    bob_damping: Option<f32>,
    fire_sound: Option<i32>,
    alt_sound: Option<i32>,
    pickup_sound: Option<i32>,
    select_sound: Option<i32>,
    flash_texture: Option<i32>,
    flash_variations: [Option<i32>; 5],
    flash_enabled: Option<bool>,
    flash_scale: Option<f32>,
    flash_y: Option<f32>,
    flash_o: Option<f32>,
    flash_length: Option<f32>,
    flash_size: Option<u32>,
    fire_offset: Option<Vec3>,
    ammo_class: Option<i32>,
    pickup_ammo: Option<u16>,
    ammo_amount: Option<u16>,
    max_ammo: Option<u16>,
    respawn_time: Option<f32>,
    charge: Option<u16>,
    healing_amount: Option<u16>,
    super_heal: Option<bool>,
    collision_radius: Option<f32>,
    collision_height: Option<f32>,
    lifetime: Option<f32>,
    skin: Option<i32>,
    texture: Option<i32>,
    multiskins: [Option<i32>; 8],
    scale: Option<f32>,
    location: Vec3,
    rotation: Vec3,
    ambient_glow: Option<u8>,
    scale_glow: Option<f32>,
}

impl VisualProperties {
    fn read(mut props: Properties<'_, '_>) -> io::Result<Self> {
        let mut props_out = Self {
            hidden: None,
            unlit: None,
            environment_map: None,
            draw_type: None,
            mesh: None,
            player_mesh: None,
            pickup_mesh: None,
            pickup_scale: None,
            held_mesh: None,
            held_scale: None,
            mass: None,
            status_icon: None,
            player_offset: None,
            player_scale: None,
            bob_damping: None,
            fire_sound: None,
            alt_sound: None,
            pickup_sound: None,
            select_sound: None,
            flash_texture: None,
            flash_variations: [None; 5],
            flash_enabled: None,
            flash_scale: None,
            flash_y: None,
            flash_o: None,
            flash_length: None,
            flash_size: None,
            fire_offset: None,
            ammo_class: None,
            pickup_ammo: None,
            ammo_amount: None,
            max_ammo: None,
            respawn_time: None,
            charge: None,
            healing_amount: None,
            super_heal: None,
            collision_radius: None,
            collision_height: None,
            lifetime: None,
            skin: None,
            texture: None,
            multiskins: [None; 8],
            scale: None,
            location: Vec3::default(),
            rotation: Vec3::default(),
            ambient_glow: None,
            scale_glow: None,
        };
        while let Some(prop) = props.next_tag()? {
            let mut value = prop.value;
            match prop.name {
                "bHidden" => props_out.hidden = prop.boolean,
                "bUnlit" => props_out.unlit = prop.boolean,
                "bMeshEnviroMap" => props_out.environment_map = prop.boolean,
                "DrawType" => props_out.draw_type = Some(value.byte()?),
                "Mesh" => props_out.mesh = Some(value.compact()?),
                "PlayerViewMesh" => props_out.player_mesh = Some(value.compact()?),
                "PickupViewMesh" => props_out.pickup_mesh = Some(value.compact()?),
                "PickupViewScale" => props_out.pickup_scale = Some(value.f32()?),
                "ThirdPersonMesh" => props_out.held_mesh = Some(value.compact()?),
                "ThirdPersonScale" => props_out.held_scale = Some(value.f32()?),
                "Mass" => props_out.mass = Some(value.f32()?),
                "StatusIcon" => props_out.status_icon = Some(value.compact()?),
                "PlayerViewOffset" => props_out.player_offset = Some(Vec3::read(&mut value)?),
                "PlayerViewScale" => props_out.player_scale = Some(value.f32()?),
                "BobDamping" => props_out.bob_damping = Some(value.f32()?),
                "FireSound" => props_out.fire_sound = Some(value.compact()?),
                "AltFireSound" => props_out.alt_sound = Some(value.compact()?),
                "PickupSound" => props_out.pickup_sound = Some(value.compact()?),
                "SelectSound" => props_out.select_sound = Some(value.compact()?),
                "MFTexture" => props_out.flash_texture = Some(value.compact()?),
                "MuzzleFlashVariations" if prop.array_index < props_out.flash_variations.len() => {
                    props_out.flash_variations[prop.array_index] = Some(value.compact()?);
                }
                "bDrawMuzzleFlash" => props_out.flash_enabled = prop.boolean,
                "MuzzleScale" => props_out.flash_scale = Some(value.f32()?),
                "FlashY" => props_out.flash_y = Some(value.f32()?),
                "FlashO" => props_out.flash_o = Some(value.f32()?),
                "FlashLength" => props_out.flash_length = Some(value.f32()?),
                "FlashS" => props_out.flash_size = Some(value.u32()?),
                "FireOffset" => props_out.fire_offset = Some(Vec3::read(&mut value)?),
                "AmmoName" => props_out.ammo_class = Some(value.compact()?),
                "PickupAmmoCount" => props_out.pickup_ammo = u16::try_from(value.u32()?).ok(),
                "AmmoAmount" => props_out.ammo_amount = u16::try_from(value.u32()?).ok(),
                "MaxAmmo" => props_out.max_ammo = u16::try_from(value.u32()?).ok(),
                "RespawnTime" => props_out.respawn_time = Some(value.f32()?),
                "Charge" => props_out.charge = u16::try_from(value.u32()?).ok(),
                "HealingAmount" => props_out.healing_amount = u16::try_from(value.u32()?).ok(),
                "bSuperHeal" => props_out.super_heal = prop.boolean,
                "CollisionRadius" => props_out.collision_radius = Some(value.f32()?),
                "CollisionHeight" => props_out.collision_height = Some(value.f32()?),
                "LifeSpan" => props_out.lifetime = Some(value.f32()?),
                "Skin" => props_out.skin = Some(value.compact()?),
                "Texture" => props_out.texture = Some(value.compact()?),
                "MultiSkins" if prop.array_index < props_out.multiskins.len() => {
                    props_out.multiskins[prop.array_index] = Some(value.compact()?);
                }
                "DrawScale" => props_out.scale = Some(value.f32()?),
                "Location" => props_out.location = Vec3::read(&mut value)?,
                "Rotation" => props_out.rotation = read_rotation(&mut value)?,
                "AmbientGlow" => props_out.ambient_glow = Some(value.byte()?),
                "ScaleGlow" => props_out.scale_glow = Some(value.f32()?),
                _ => {}
            }
        }
        Ok(props_out)
    }

    fn apply(&self, assets: &mut Assets<'_>, package: usize, mut parent: Appearance) -> Appearance {
        if let Some(value) = self.hidden {
            parent.hidden = value;
        }
        if let Some(value) = self.unlit {
            parent.unlit = value;
        }
        if let Some(value) = self.environment_map {
            parent.environment_map = value;
        }
        if let Some(value) = self.draw_type {
            parent.draw_type = value;
        }
        if let Some(value) = self.mesh {
            parent.mesh = assets.resolve(package, value);
        }
        for (slot, value) in [
            (&mut parent.player_mesh, self.player_mesh),
            (&mut parent.held_mesh, self.held_mesh),
            (&mut parent.status_icon, self.status_icon),
            (&mut parent.fire_sound, self.fire_sound),
            (&mut parent.alt_sound, self.alt_sound),
            (&mut parent.pickup_sound, self.pickup_sound),
            (&mut parent.pickup_mesh, self.pickup_mesh),
            (&mut parent.select_sound, self.select_sound),
            (&mut parent.flash_texture, self.flash_texture),
            (&mut parent.ammo_class, self.ammo_class),
        ] {
            if let Some(value) = value {
                *slot = assets.resolve(package, value);
            }
        }
        if let Some(value) = self.skin {
            parent.skin = assets.resolve(package, value);
        }
        if let Some(value) = self.texture {
            parent.texture = assets.resolve(package, value);
        }
        for (slot, value) in parent.multiskins.iter_mut().zip(self.multiskins) {
            if let Some(value) = value {
                *slot = assets.resolve(package, value);
            }
        }
        for (slot, value) in parent
            .flash_variations
            .iter_mut()
            .zip(self.flash_variations)
        {
            if let Some(value) = value {
                *slot = assets.resolve(package, value);
            }
        }
        parent.flash_enabled = self.flash_enabled.or(parent.flash_enabled);
        parent.flash_scale = self.flash_scale.or(parent.flash_scale);
        parent.flash_y = self.flash_y.or(parent.flash_y);
        parent.flash_o = self.flash_o.or(parent.flash_o);
        parent.flash_length = self.flash_length.or(parent.flash_length);
        parent.flash_size = self.flash_size.or(parent.flash_size);
        parent.fire_offset = self.fire_offset.or(parent.fire_offset);
        parent.player_offset = self.player_offset.or(parent.player_offset);
        parent.player_scale = self.player_scale.or(parent.player_scale);
        parent.pickup_scale = self.pickup_scale.or(parent.pickup_scale);
        parent.held_scale = self.held_scale.or(parent.held_scale);
        parent.mass = self.mass.or(parent.mass);
        parent.bob_damping = self.bob_damping.or(parent.bob_damping);
        parent.pickup_ammo = self.pickup_ammo.or(parent.pickup_ammo);
        parent.ammo_amount = self.ammo_amount.or(parent.ammo_amount);
        parent.max_ammo = self.max_ammo.or(parent.max_ammo);
        parent.respawn_time = self.respawn_time.or(parent.respawn_time);
        parent.charge = self.charge.or(parent.charge);
        parent.healing_amount = self.healing_amount.or(parent.healing_amount);
        parent.super_heal = self.super_heal.or(parent.super_heal);
        parent.collision_radius = self.collision_radius.or(parent.collision_radius);
        parent.collision_height = self.collision_height.or(parent.collision_height);
        parent.lifetime = self.lifetime.or(parent.lifetime);
        parent.ambient_glow = self.ambient_glow.or(parent.ambient_glow);
        parent.scale_glow = self.scale_glow.or(parent.scale_glow);
        if let Some(value) = self.scale {
            parent.scale = value;
        }
        parent
    }
}

pub(crate) fn class_properties<'p, 'a>(
    package: &'p Package<'a>,
    class: &Export,
) -> io::Result<Properties<'p, 'a>> {
    let mut reader = Reader::at(&package.data[class.data.clone()], 0)?;
    for _ in 0..5 {
        reader.compact()?;
    } // UField and UStruct references.
    reader.take(8)?; // Source positions.
    let script_size = reader.u32()?;
    crate::script::skip(package, &mut reader, script_size)?;
    reader.take(22)?; // UState.
    if package.version <= 61 {
        reader.u32()?;
    }
    reader.take(20)?; // Class flags and GUID.
    for _ in 0..reader.count(9)? {
        reader.compact()?;
        reader.take(8)?;
    }
    for _ in 0..reader.count(1)? {
        reader.compact()?;
    }
    if package.version >= 62 {
        reader.compact()?;
        reader.compact()?;
    }
    Ok(package.properties_at(reader))
}

fn appearance(
    assets: &mut Assets<'_>,
    cache: &mut HashMap<Object, Appearance>,
    mut object: Option<Object>,
) -> Appearance {
    let mut chain = Vec::new();
    let mut visited = HashSet::new();
    let mut defaults = Appearance {
        scale: 1.0,
        ..Default::default()
    };
    while let Some(class) = object.filter(|class| visited.insert(*class)) {
        if let Some(&parent) = cache.get(&class) {
            defaults = parent;
            break;
        }
        let (package, export) = assets.object(class);
        let super_id = export.superclass;
        let props = class_properties(package, export)
            .and_then(VisualProperties::read)
            .ok();
        chain.push((class, props));
        object = assets.resolve(class.package, super_id);
    }
    for (class, props) in chain.into_iter().rev() {
        if let Some(props) = props {
            defaults = props.apply(assets, class.package, defaults);
        }
        cache.insert(class, defaults);
    }
    defaults
}

pub struct Prop {
    pub tag: Option<usize>,
    pub faces: Vec<Face>,
    pub position: Vec3,
    pub radius: f32,
    pub pickup_radius: f32,
    pub pickup_height: f32,
    pub item: Option<Item>,
    pub visible: bool,
    pub pickup_sound: Option<Arc<Wave>>,
    pub respawn_time: Option<f32>,
    pub cinematic: Option<CinematicMotion>,
    pub sky_zone: Option<usize>,
    pub rotation: Vec3,
    pub rotation_rate: Vec3,
    pub ambient_glow: f32,
    pub scale_glow: f32,
}

pub(crate) fn actor_rotation(mut properties: Properties<'_, '_>) -> io::Result<(Vec3, Vec3)> {
    let mut rotation = Vec3::default();
    let mut rate = Vec3::default();
    let mut rotating = false;
    while let Some((name, mut value)) = properties.next()? {
        match name {
            "Rotation" => rotation = read_rotation(&mut value)?,
            "RotationRate" => {
                let mut radians = || {
                    Ok::<_, io::Error>(
                        value.u32()? as i32 as f32 * (std::f32::consts::TAU / 65536.0),
                    )
                };
                rate = Vec3(radians()?, radians()?, radians()?);
            }
            "Physics" => rotating = value.byte()? == 5,
            _ => {}
        }
    }
    Ok((rotation, if rotating { rate } else { Vec3::default() }))
}

pub struct CinematicMotion {
    pub event: usize,
    pub animation: Motion,
    pub started: Option<f32>,
}

#[derive(Default)]
pub struct Scene {
    pub props: Vec<Prop>,
    pub arsenal: HashMap<Weapon, WeaponAssets>,
    pub hud: crate::hud_art::Art,
    pub shadows: [Option<(Arc<Texture>, f32)>; 2],
    pub player: crate::movement::Profile,
    pub player_audio: crate::movement::PlayerAudio,
    pub match_announcer: [Option<Arc<Wave>>; 13],
    pub countdown_announcer: [Option<Arc<Wave>>; COUNTDOWN_SECONDS.len()],
    pub ctf_announcer: [Option<Arc<Wave>>; 3],
    pub player_deaths: [Motion; 3],
    pub player_idle: Motion,
    pub player_clips: ActorClips,
    pub player_gibs: [Option<crate::game::deathmatch::dm_training::gibs::Art>; GIB_FAMILIES],
    pub blood: crate::game::feedback::BloodArt,
    pub player_gib_sound: Option<Arc<Wave>>,
    pub characters: characters::Characters,
    pub ordnance: ordnance::Arsenal,
    pub ballistics: crate::game::ballistics::Art,
    pub zones: Vec<crate::movement::Zone>,
    pub powerups: crate::game::PowerupArt,
    pub liquid_audio: Vec<[Option<Arc<Wave>>; 2]>,
    pub dm_training: Option<crate::game::deathmatch::dm_training::Data>,
    pub ctf_training: Option<crate::game::deathmatch::ctf_training::Data>,
    pub ctf_icons: [Option<Arc<Texture>>; 3],
    pub objectives: ObjectiveArt,
    pub missing_mesh_materials: std::collections::BTreeMap<String, usize>,
}

#[derive(Default)]
pub struct ObjectiveArt {
    pub portal: [Motion; 2],
    pub teleport_burst: Motion,
    pub(crate) teleport_fx: crate::teleport::BurstArt,
    pub teleport_sound: Option<Arc<Wave>>,
    pub torch_sprites: Vec<(Vec3, Arc<Texture>, f32)>,
    pub base: [Motion; 2],
    pub flag: [Motion; 2],
    pub(crate) flag_collision: FlagCollision,
    pub control: [Vec<Face>; 3],
    pub control_icons: [Option<Arc<Texture>>; 3],
    pub control_sound: Option<Arc<Wave>>,
}

#[derive(Clone, Copy)]
pub(crate) struct FlagCollision {
    pub radius: f32,
    pub height: f32,
}

impl Default for FlagCollision {
    fn default() -> Self {
        Self {
            radius: 48.0,
            height: 30.0,
        }
    }
}

pub fn load(
    map: &Package<'_>,
    actors: &[&Export],
    path: &Path,
    zone_actors: &[i32],
    level: crate::movement::Zone,
    mut assault: Option<&mut crate::assault::AssaultMap>,
) -> io::Result<Scene> {
    let Some(folder) = path.parent() else {
        return Ok(Scene::default());
    };
    let training = assault.is_some()
        && path
            .file_stem()
            .is_some_and(|stem| stem.eq_ignore_ascii_case("AS-Tutorial"));
    let dm_training = path
        .file_stem()
        .is_some_and(|stem| stem.eq_ignore_ascii_case("DM-Tutorial"));
    let ctf_training = path
        .file_stem()
        .is_some_and(|stem| stem.eq_ignore_ascii_case("CTF-Tutorial"));
    let mut packages: Vec<_> = [
        ("../System", "u"),
        ("../Textures", "utx"),
        ("../Sounds", "uax"),
    ]
    .into_iter()
    .flat_map(|(directory, extension)| {
        fs::read_dir(folder.join(directory))
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .map(move |entry| (entry.path(), extension))
    })
    .filter_map(|(path, extension)| {
        path.extension()?
            .to_str()?
            .eq_ignore_ascii_case(extension)
            .then_some(())?;
        let name = path.file_stem()?.to_str()?.to_ascii_lowercase();
        // Map imports and stock gameplay assets used independently of the level.
        if !matches!(
            name.as_str(),
            "engine"
                | "core"
                | "botpack"
                | "dmatch"
                | "announcer"
                | "unrealshare"
                | "unreali"
                | "soldierskins"
                | "ladrstatic"
                | "ladderfonts"
        ) && !characters::supporting_package(&name)
            && !(training && name == "tutvoiceas")
            && !(dm_training && name == "tutvoicedm")
            && !(ctf_training && name == "tutvoicectf")
            && !map.imports.iter().any(|import| {
                import.outer == 0 && map.names[import.name].eq_ignore_ascii_case(&name)
            })
        {
            return None;
        }
        Some((name, fs::read(path).ok()?))
    })
    .collect();
    if let Some(reference) = folder
        .parent()
        .and_then(Path::parent)
        .map(|root| root.join("reference-client"))
    {
        for directory in ["System", "Textures", "Sounds"] {
            for path in fs::read_dir(reference.join(directory))
                .into_iter()
                .flatten()
                .filter_map(Result::ok)
                .map(|entry| entry.path())
            {
                let Some(name) = path
                    .file_stem()
                    .and_then(|stem| stem.to_str())
                    .map(str::to_ascii_lowercase)
                else {
                    continue;
                };
                if (characters::supporting_package(&name) || name == "ladderfonts")
                    && path
                        .extension()
                        .and_then(|ext| ext.to_str())
                        .is_some_and(|ext| {
                            ["u", "utx", "uax"]
                                .iter()
                                .any(|kind| ext.eq_ignore_ascii_case(kind))
                        })
                    && !packages.iter().any(|(loaded, _)| *loaded == name)
                    && let Ok(data) = fs::read(path)
                {
                    packages.push((name, data));
                }
            }
        }
    }
    packages.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    let mut assets = Assets {
        packages: vec![Package::read(map.data)?],
        names: HashMap::new(),
        references: HashMap::new(),
    };
    for (name, data) in &packages {
        if let Ok(package) = Package::read(data) {
            assets.names.insert(name.clone(), assets.packages.len());
            assets.packages.push(package);
        }
    }
    let mut class_cache = HashMap::new();
    let mut meshes = HashMap::new();
    let mut textures = HashMap::<Object, Option<Arc<Texture>>>::new();
    let mut waves = HashMap::new();
    if let Some(assault) = assault.as_deref_mut() {
        assault.briefing = assault_briefing(&mut assets, map, actors, path, folder, &mut textures)?;
        if training {
            assault.tutorial = assault_tutorial(&assets, map, folder, &mut waves);
        }
        let effects = &mut assault.effects;
        if !effects.walls.is_empty() {
            breakable_art(
                &mut assets,
                &mut class_cache,
                &mut textures,
                &mut waves,
                effects,
            )?;
        }
        if !effects.quakes.is_empty()
            && let Some(class) = find_export(&assets, "unrealshare", "Earthquake", "Class")
        {
            let (package, export) = assets.object(class);
            if let Ok(mut props) = class_properties(package, export) {
                while let Ok(Some(property)) = props.next_tag() {
                    let mut value = property.value;
                    let field = property.name.to_ascii_lowercase();
                    match field.as_str() {
                        "magnitude" | "duration" | "radius" => {
                            let default = value.f32()?;
                            for quake in &mut effects.quakes {
                                match field.as_str() {
                                    "magnitude" => &mut quake.magnitude,
                                    "duration" => &mut quake.duration,
                                    _ => &mut quake.radius,
                                }
                                .get_or_insert(default);
                            }
                        }
                        "bthrowplayer" => {
                            for quake in &mut effects.quakes {
                                quake.toss.get_or_insert(property.boolean.unwrap_or(false));
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        if !effects.mortars.is_empty() {
            let default_sound =
                find_export(&assets, "botpack", "MortarSpawner", "Class").and_then(|class| {
                    appearance(&mut assets, &mut class_cache, Some(class)).fire_sound
                });
            for mortar in &mut effects.mortars {
                let sound = mortar
                    .sound_ref
                    .map_or(default_sound, |reference| assets.resolve(0, reference));
                mortar.sound = cached_wave(&assets, &mut waves, sound);
            }
            let class = find_export(&assets, "botpack", "BlastMark", "Class");
            let mark = appearance(&mut assets, &mut class_cache, class);
            effects.mortar_mark = mark
                .texture
                .and_then(|object| cached_texture(&assets, &mut textures, object))
                .map(|image| {
                    (
                        image,
                        mark.scale,
                        mark.lifetime.filter(|&life| life > 0.0).unwrap_or(23.0),
                    )
                });
        }
        if !effects.charges.is_empty() {
            let class = find_export(&assets, "unrealshare", "SpriteBallExplosion", "Class");
            let effect = appearance(&mut assets, &mut class_cache, class);
            let image = effect.texture.or_else(|| {
                let class = class?;
                let (package, export) = assets.object(class);
                let mut properties = class_properties(package, export).ok()?;
                while let Ok(Some((name, mut value))) = properties.next() {
                    if name == "SpriteAnim" {
                        return assets.resolve(class.package, value.compact().ok()?);
                    }
                }
                None
            });
            effects.charge_image =
                image.and_then(|object| cached_texture(&assets, &mut textures, object));
            effects.charge_sound = cached_wave(
                &assets,
                &mut waves,
                find_export(&assets, "unrealshare", "Explo1", "Sound"),
            );
        }
        for relay in &mut assault.relays {
            if let crate::assault::RelayAction::Sound {
                reference, wave, ..
            } = &mut relay.action
            {
                let sound = assets.resolve(0, *reference);
                *wave = cached_wave(&assets, &mut waves, sound);
            }
        }
    }
    let mut props = Vec::new();
    let mut training_barrels = Vec::new();
    let mut missing_mesh_materials = std::collections::BTreeMap::new();
    let has_flags = actors
        .iter()
        .any(|actor| map.object_name(actor.class) == Some("FlagBase"));
    let has_portals = actors.iter().any(|actor| {
        crate::teleport::is_teleporter(map.object_name(actor.class).unwrap_or_default())
    });
    let mut objectives = ObjectiveArt::default();
    if actors
        .iter()
        .any(|actor| map.object_name(actor.class) == Some("ControlPoint"))
    {
        objectives.control = [
            ("DomR", "RedSkin2"),
            ("DomB", "BlueSkin2"),
            ("DomN", "JDomN0"),
        ]
        .map(|(name, skin)| {
            let object = find_export(&assets, "botpack", name, "LodMesh")
                .or_else(|| find_export(&assets, "botpack", name, "Mesh"));
            let Some(object) = object else {
                return Vec::new();
            };
            let (package, export) = assets.object(object);
            let Ok(mesh) = Mesh::read(package, export) else {
                return Vec::new();
            };
            let visual = Appearance {
                skin: find_export(&assets, "botpack", skin, "Texture"),
                scale: 0.4,
                ..Appearance::default()
            };
            let vertices = effect_vertices(&mesh, mesh.frame(0).unwrap_or_default(), visual.scale);
            mesh_faces(&mut assets, &mut textures, object, visual, &mesh, &vertices)
        });
        objectives.control_sound = cached_wave(
            &assets,
            &mut waves,
            find_export(&assets, "botpack", "ControlSound", "Sound"),
        );
        objectives.control_icons = ["I_TeamR", "I_TeamB", "I_TeamN"].map(|name| {
            let id = find_export(&assets, "botpack", name, "Texture")?;
            cached_texture(&assets, &mut textures, id)
        });
    }
    if has_flags {
        if let Some(class) = find_export(&assets, "botpack", "CTFFlag", "Class") {
            let (package, export) = assets.object(class);
            if let Ok(mut props) = class_properties(package, export) {
                while let Ok(Some((name, mut value))) = props.next() {
                    let extent = match name {
                        "CollisionRadius" => &mut objectives.flag_collision.radius,
                        "CollisionHeight" => &mut objectives.flag_collision.height,
                        _ => continue,
                    };
                    if let Ok(size) = value.f32()
                        && size.is_finite()
                        && size > 0.0
                    {
                        *extent = size;
                    }
                }
            }
        }
        objectives.base = [0, 1].map(|team| {
            objective_motion(
                &mut assets,
                &mut class_cache,
                &mut textures,
                "FlagBase",
                "newflag",
                Some(team),
            )
        });
        objectives.flag = [0, 1].map(|team| {
            objective_motion(
                &mut assets,
                &mut class_cache,
                &mut textures,
                "CTFFlag",
                "pflag",
                Some(team),
            )
        });
    }
    objectives.teleport_sound = cached_wave(
        &assets,
        &mut waves,
        find_export(&assets, "botpack", "Resp2A", "Sound"),
    );
    objectives.teleport_burst = objective_motion(
        &mut assets,
        &mut class_cache,
        &mut textures,
        "UTTeleportEffect",
        "Burst",
        None,
    );
    objectives.teleport_burst.rate *= 0.6;
    let teleport_class = find_export(&assets, "botpack", "UTTeleportEffect", "Class");
    let visual = appearance(&mut assets, &mut class_cache, teleport_class);
    let mut radius = 9_u8;
    let mut hue = 170_u8;
    let mut saturation = 96_u8;
    for (package, name) in [
        ("unrealshare", "PawnTeleportEffect"),
        ("botpack", "UTTeleportEffect"),
    ] {
        let Some(class) = find_export(&assets, package, name, "Class") else {
            continue;
        };
        let (package, export) = assets.object(class);
        let mut properties = class_properties(package, export)?;
        while let Some(mut prop) = properties.next_tag()? {
            match prop.name {
                "LightRadius" => radius = prop.value.byte()?,
                "LightHue" => hue = prop.value.byte()?,
                "LightSaturation" => saturation = prop.value.byte()?,
                _ => {}
            }
        }
    }
    objectives.teleport_fx = crate::teleport::BurstArt {
        lifetime: visual
            .lifetime
            .filter(|&time| time > 0.0)
            .unwrap_or(crate::teleport::BURST_TIME),
        flare: visual
            .texture
            .and_then(|id| cached_texture(&assets, &mut textures, id)),
        draw_sprite: visual.draw_type == 1,
        scale: visual.scale,
        radius: (f32::from(radius) + 1.0) * 25.0,
        color: crate::light::hue_color(hue, saturation, 210),
    };

    objectives.portal = ["VisibleTeleporter", "UTTeleEffect"].map(|class| {
        if class == "VisibleTeleporter" && !has_portals {
            return Motion::default();
        }
        let mut motion = objective_motion(
            &mut assets,
            &mut class_cache,
            &mut textures,
            class,
            "Teleport",
            None,
        );
        motion.rate *= 2.0;
        motion
    });
    let mut torch_references = Vec::new();
    for &actor in actors {
        if matches!(
            map.object_name(actor.class),
            Some("FlagBase" | "VisibleTeleporter")
        ) || (map.object_name(actor.class) == Some("ControlPoint")
            && !objectives.control[2].is_empty())
        {
            continue;
        }
        let item = map.object_name(actor.class).and_then(Item::from_class);
        let class = assets.resolve(0, actor.class);
        let defaults = appearance(&mut assets, &mut class_cache, class);
        let placement = VisualProperties::read(map.properties(actor)?)?;
        let visual = placement.apply(&mut assets, 0, defaults);
        // Facing Worlds marks its plain Teleporter actors with animated TorchFlame sprites.
        if map.object_name(actor.class) == Some("TorchFlame")
            && visual.draw_type == 1
            && !visual.hidden
            && visual.scale > 0.0
            && let Some(texture) = placement.texture
        {
            torch_references.push((placement.location, texture, visual.scale));
        }
        if let Some(assault) = assault.as_deref_mut()
            && let Some(kind @ ("TeamCannon" | "MinigunCannon")) = map.object_name(actor.class)
            && let Some(class) = class
        {
            assault.turrets.push(read_turret(
                &mut assets,
                &mut class_cache,
                &mut textures,
                &mut waves,
                map.properties(actor)?,
                &placement,
                visual,
                class,
                kind == "MinigunCannon",
            )?);
            continue;
        }
        let Some(object) = visual
            .mesh
            .filter(|_| !visual.hidden && visual.draw_type == 2 && visual.scale > 0.0)
        else {
            continue;
        };
        let mesh = meshes.entry(object).or_insert_with(|| {
            let (package, export) = assets.object(object);
            Mesh::read(package, export).ok()
        });
        let Some(mesh) = mesh else { continue };
        let placed_frame = |index| -> Vec<Vec3> {
            mesh.frame(index)
                .unwrap_or_default()
                .iter()
                .map(|&point| {
                    rotate(
                        rotate(product(point - mesh.origin, mesh.scale), mesh.rotation)
                            * visual.scale,
                        placement.rotation,
                    ) + placement.location
                })
                .collect()
        };
        let vertices = placed_frame(0);
        let radius = vertices
            .iter()
            .map(|&point| {
                let offset = point - placement.location;
                offset.dot(offset)
            })
            .fold(0.0_f32, f32::max)
            .sqrt();
        let faces = mesh_faces(&mut assets, &mut textures, object, visual, mesh, &vertices);
        if !faces.is_empty() {
            let missing = faces.iter().filter(|face| face.texture.is_none()).count();
            if missing > 0 {
                let class = map.object_name(actor.class).unwrap_or("Actor");
                let (package, export) = assets.object(object);
                let mesh = package.name(export.name)?;
                *missing_mesh_materials
                    .entry(format!("{class}/{mesh}"))
                    .or_default() += missing;
            }
            if dm_training && map.object_name(actor.class) == Some("Barrel") {
                let (mut health, mut pushable, mut fixed) = (0, false, false);
                let mut mass = 100.0_f32;
                let mut read_rules = |mut properties: Properties<'_, '_>| -> io::Result<()> {
                    while let Some(mut property) = properties.next_tag()? {
                        match property.name {
                            "Health" => health = property.value.u32()? as i32,
                            "bPushable" => pushable = property.boolean.unwrap_or(false),
                            "bStatic" => fixed = property.boolean.unwrap_or(false),
                            "Mass" => mass = property.value.f32()?.max(1.0),
                            _ => {}
                        }
                    }
                    Ok(())
                };
                if let Some(class) = class {
                    let (package, export) = assets.object(class);
                    read_rules(class_properties(package, export)?)?;
                }
                read_rules(map.properties(actor)?)?;
                training_barrels.push(crate::game::deathmatch::dm_training::Barrel {
                    prop: props.len(),
                    volume: crate::assault::Volume {
                        position: placement.location,
                        radius: visual.collision_radius.unwrap_or(30.0),
                        height: visual.collision_height.unwrap_or(30.0),
                    },
                    health,
                    pushable,
                    fixed,
                    mass,
                });
            }
            let mut properties = map.properties(actor)?;
            let mut tag = None;
            while let Some((name, mut value)) = properties.next()? {
                if name == "Tag" {
                    tag = Some(value.index()?);
                    break;
                }
            }
            let clip = match map.object_name(actor.class) {
                Some("IntroDude") => mesh.sequence(&["Shake"]).map(|clip| (clip, 1.0)),
                Some("IntroBoss") => mesh.sequence(&["Wave"]).map(|clip| (clip, 0.5)),
                _ => None,
            };
            let cinematic = clip.and_then(|(clip, rate)| {
                Some(CinematicMotion {
                    event: tag?,
                    started: None,
                    animation: Motion {
                        rate: clip.rate * rate,
                        frames: (clip.start..clip.end)
                            .map(|index| {
                                mesh_faces(
                                    &mut assets,
                                    &mut textures,
                                    object,
                                    visual,
                                    mesh,
                                    &placed_frame(index),
                                )
                            })
                            .collect(),
                    },
                })
            });
            props.push(Prop {
                tag,
                faces,
                position: placement.location,
                radius,
                pickup_radius: visual.collision_radius.unwrap_or(30.0),
                pickup_height: visual.collision_height.unwrap_or(30.0),
                item: item.map(|item| match item {
                    Item::Ammo(weapon, count) => {
                        Item::Ammo(weapon, visual.ammo_amount.unwrap_or(count))
                    }
                    Item::Power(kind, charge) => Item::Power(kind, visual.charge.unwrap_or(charge)),
                    Item::Health(amount, cap) => Item::Health(
                        visual.healing_amount.unwrap_or(amount),
                        visual
                            .super_heal
                            .map_or(cap, |super_heal| if super_heal { 199 } else { 100 }),
                    ),
                    _ => item,
                }),
                respawn_time: visual.respawn_time.filter(|value| *value > 0.0),
                cinematic,
                sky_zone: None,
                rotation: placement.rotation,
                rotation_rate: actor_rotation(map.properties(actor)?)?.1,
                ambient_glow: f32::from(visual.ambient_glow.unwrap_or(0)) / 255.0,
                scale_glow: visual.scale_glow.unwrap_or(1.0),
                visible: true,
                pickup_sound: cached_wave(&assets, &mut waves, visual.pickup_sound).or_else(|| {
                    cached_wave(
                        &assets,
                        &mut waves,
                        find_export(&assets, "dmatch", "PickupSound", "Sound"),
                    )
                }),
            });
        }
    }
    if !torch_references.is_empty() {
        let materials = crate::texture::load_materials(
            map,
            path,
            torch_references.iter().map(|&(_, reference, _)| reference),
            false,
        );
        objectives.torch_sprites = torch_references
            .into_iter()
            .filter_map(|(position, reference, scale)| {
                Some((position, Arc::clone(materials.get(&reference)?), scale))
            })
            .collect();
    }
    if let Some(assault) = assault {
        if !assault.turrets.is_empty() {
            assault.turret_smoke = turret_smoke_art(&mut assets, &mut class_cache, &mut textures);
        }
        if let Some(camera) = &mut assault.end_camera
            && camera.delay.is_none()
            && let Some(class) = find_export(&assets, "botpack", "SpectatorCam", "Class")
        {
            let (package, export) = assets.object(class);
            let mut properties = class_properties(package, export)?;
            while let Some((name, mut value)) = properties.next()? {
                if name == "FadeOutTime" {
                    camera.delay = Some(value.f32()?.max(0.0));
                    break;
                }
            }
        }
    }
    let mut arsenal = HashMap::new();
    for weapon in Weapon::ALL {
        let Some(class) = find_export(&assets, "botpack", weapon.class(), "Class") else {
            continue;
        };
        let visual = appearance(&mut assets, &mut class_cache, Some(class));
        let ammo = appearance(&mut assets, &mut class_cache, visual.ammo_class);
        let mut weapon_assets = WeaponAssets {
            bob_damping: visual.bob_damping,
            held_two_handed: visual.mass.unwrap_or(100.0) >= 20.0,
            pickup_ammo: visual.pickup_ammo,
            max_ammo: ammo.max_ammo,
            status_icon: visual
                .status_icon
                .and_then(|id| cached_texture(&assets, &mut textures, id)),
            fire: cached_wave(&assets, &mut waves, visual.fire_sound),
            select_sound: cached_wave(&assets, &mut waves, visual.select_sound),
            alternate: cached_wave(&assets, &mut waves, visual.alt_sound),
            ..Default::default()
        };
        if weapon == Weapon::Enforcer
            && let Some(object) = visual.pickup_mesh.or(visual.mesh)
        {
            let (package, export) = assets.object(object);
            if let Ok(mesh) = Mesh::read(package, export) {
                let frame = mesh.sequence(&["Still", "Idle"]).map_or(0, |seq| seq.start);
                let vertices = effect_vertices(
                    &mesh,
                    mesh.frame(frame).unwrap_or_default(),
                    visual.pickup_scale.unwrap_or(visual.scale),
                );
                let faces =
                    mesh_faces(&mut assets, &mut textures, object, visual, &mesh, &vertices);
                weapon_assets.dropped_pickup = Some(Prop {
                    tag: None,
                    faces,
                    position: Vec3::default(),
                    radius: visual.collision_radius.unwrap_or(24.0),
                    pickup_radius: visual.collision_radius.unwrap_or(24.0),
                    pickup_height: visual.collision_height.unwrap_or(12.0),
                    item: Some(Item::Gun(weapon)),
                    visible: true,
                    pickup_sound: cached_wave(&assets, &mut waves, visual.pickup_sound),
                    respawn_time: None,
                    cinematic: None,
                    sky_zone: None,
                    rotation: Vec3::default(),
                    rotation_rate: Vec3::default(),
                    ambient_glow: 0.0,
                    scale_glow: 1.0,
                });
            }
        }
        if let Some(object) = visual.held_mesh {
            let (package, export) = assets.object(object);
            if let Ok(mesh) = Mesh::read(package, export) {
                let art = Appearance {
                    scale: visual.held_scale.unwrap_or(1.0),
                    ..visual
                };
                let idle = mesh
                    .sequence(&["Still", "Idle"])
                    .map_or(0, |sequence| sequence.start);
                let vertices =
                    effect_vertices(&mesh, mesh.frame(idle).unwrap_or_default(), art.scale);
                weapon_assets.held =
                    mesh_faces(&mut assets, &mut textures, object, art, &mesh, &vertices);
                weapon_assets.held_fire = [
                    &["Shoot", "Fire", "Fire1"][..],
                    &["Shot2", "AltFire", "Fire2", "Shoot"][..],
                ]
                .map(|names| effect_motion(&mut assets, &mut textures, object, art, &mesh, names));
            }
        }
        if weapon == Weapon::Translocator {
            weapon_assets.translocator = read_translocator(
                &mut assets,
                &mut class_cache,
                &mut textures,
                &mut waves,
                class,
                visual,
            );
        }
        if weapon == Weapon::Shock {
            weapon_assets.shock = Some(read_shock(
                &mut assets,
                &mut class_cache,
                &mut textures,
                &mut waves,
                visual,
            ));
        }
        if weapon == Weapon::Pulse {
            weapon_assets.pulse_beam =
                pulse_beam(&mut assets, &mut class_cache, &mut textures, false).unwrap_or_default();
            weapon_assets.pulse_starter =
                pulse_beam(&mut assets, &mut class_cache, &mut textures, true).unwrap_or_default();
            weapon_assets.pulse_tip = ["phit_a00", "pEnd_a00"].map(|name| {
                find_export(&assets, "botpack", name, "Texture")
                    .and_then(|id| cached_texture(&assets, &mut textures, id))
            });
            let scorch = find_export(&assets, "botpack", "BoltScorch", "Class");
            let scorch = appearance(&mut assets, &mut class_cache, scorch);
            weapon_assets.pulse_scorch = scorch
                .texture
                .and_then(|id| cached_texture(&assets, &mut textures, id))
                .map(|texture| (texture, scorch.scale));
        }
        let load_sound = match weapon {
            Weapon::Hammer => find_export(&assets, "botpack", "ImpactAltFireStart", "Sound"),
            Weapon::Minigun => find_export(&assets, "botpack", "M2WindDown", "Sound"),
            Weapon::Rocket => find_export(&assets, "unrealshare", "Loading", "Sound"),
            Weapon::Bio => find_export(&assets, "botpack", "BioAltRep", "Sound"),
            Weapon::Pulse => find_export(&assets, "botpack", "PulseDown", "Sound"),
            _ => None,
        };
        weapon_assets.load_sound = cached_wave(&assets, &mut waves, load_sound);
        if weapon == Weapon::Hammer {
            weapon_assets.charge_loop = cached_wave(
                &assets,
                &mut waves,
                find_export(&assets, "botpack", "ImpactLoop", "Sound"),
            );
        }
        if weapon == Weapon::Redeemer {
            weapon_assets.guided_hud = [
                ("botpack", "GuidedX"),
                ("botpack", "Readout"),
                ("ladrstatic", "Static_a00"),
            ]
            .map(|(package, name)| {
                find_export(&assets, package, name, "Texture")
                    .and_then(|id| cached_texture(&assets, &mut textures, id))
            });
            weapon_assets.charge_loop = cached_wave(
                &assets,
                &mut waves,
                find_export(&assets, "botpack", "WarFly", "Sound"),
            );
        }
        if weapon == Weapon::Rocket {
            weapon_assets.fire = cached_wave(
                &assets,
                &mut waves,
                find_export(&assets, "unrealshare", "Ignite", "Sound"),
            );
            weapon_assets.rocket = Some(RocketAnimations {
                rotate_sound: cached_wave(
                    &assets,
                    &mut waves,
                    find_export(&assets, "unrealshare", "BarrelMove", "Sound"),
                ),
                ..Default::default()
            });
            weapon_assets.rocket_lock = ["SeekLock", "SeekLost"].map(|name| {
                cached_wave(
                    &assets,
                    &mut waves,
                    find_export(&assets, "unrealshare", name, "Sound"),
                )
            });
            weapon_assets.lock_reticle = find_export(&assets, "botpack", "Crosshair6", "Texture")
                .or_else(|| find_export(&assets, "botpack", "CHair6", "Texture"))
                .and_then(|id| cached_texture(&assets, &mut textures, id));
        }
        if weapon == Weapon::Ripper {
            weapon_assets.fire = cached_wave(
                &assets,
                &mut waves,
                find_export(&assets, "unreali", "StartBlade", "Sound"),
            );
            weapon_assets.alternate = cached_wave(
                &assets,
                &mut waves,
                find_export(&assets, "botpack", "RazorAlt", "Sound"),
            );
        }
        if weapon == Weapon::Sniper {
            weapon_assets.scope = find_export(&assets, "botpack", "RReticle", "Texture")
                .and_then(|id| cached_texture(&assets, &mut textures, id));
        }
        if visual.flash_enabled == Some(true) {
            let flash: Vec<_> = visual
                .flash_variations
                .into_iter()
                .flatten()
                .filter_map(|id| cached_texture(&assets, &mut textures, id))
                .collect();
            let flash = if flash.is_empty() {
                visual
                    .flash_texture
                    .and_then(|id| cached_texture(&assets, &mut textures, id))
                    .into_iter()
                    .collect()
            } else {
                flash
            };
            if !flash.is_empty() {
                weapon_assets.flash = Some(Flash {
                    textures: flash,
                    scale: visual.flash_scale.unwrap_or(1.0),
                    x: -visual.fire_offset.unwrap_or_default().1 * visual.flash_o.unwrap_or(0.0),
                    y: visual.flash_y.unwrap_or(0.0),
                    length: visual.flash_length.unwrap_or(0.02),
                    half_offset: visual.flash_size.unwrap_or(0) as f32 * 0.5,
                });
            }
        }
        let first_person_mesh = match weapon {
            // Enforcer.SetHand selects AutoMR for the standard right hand.
            Weapon::Enforcer => find_export(&assets, "botpack", "AutoMR", "LodMesh")
                .or_else(|| find_export(&assets, "botpack", "AutoMR", "Mesh"))
                .or(visual.player_mesh),
            // Translocator.SetHand reverses the standard right-handed setting.
            Weapon::Translocator => find_export(&assets, "botpack", "Transloc", "LodMesh")
                .or_else(|| find_export(&assets, "botpack", "Transloc", "Mesh"))
                .or(visual.player_mesh),
            _ => visual.player_mesh,
        };
        let offhand_mesh = (weapon == Weapon::Enforcer)
            .then(|| {
                find_export(&assets, "botpack", "AutoML", "LodMesh")
                    .or_else(|| find_export(&assets, "botpack", "AutoML", "Mesh"))
            })
            .flatten();
        let mut offhand_assets = WeaponAssets {
            bob_damping: weapon_assets.bob_damping,
            flash: weapon_assets.flash.clone(),
            ..Default::default()
        };
        for (object, offhand) in first_person_mesh
            .into_iter()
            .map(|object| (object, false))
            .chain(offhand_mesh.map(|object| (object, true)))
        {
            let weapon_assets = if offhand {
                &mut offhand_assets
            } else {
                &mut weapon_assets
            };
            let mesh = meshes.entry(object).or_insert_with(|| {
                let (package, export) = assets.object(object);
                Mesh::read(package, export).ok()
            });
            if let Some(mesh) = mesh {
                let (package, export) = assets.object(object);
                // Triangles around the exit of each stock first-person mesh. Their
                // vertices animate with the same pose used to draw the weapon.
                weapon_assets.muzzle_faces = match weapon {
                    Weapon::Hammer => &[430, 431, 432, 436, 437, 440],
                    Weapon::Bio => &[19, 21, 32, 33],
                    Weapon::Shock => &[0, 48, 52, 53, 54, 60, 61],
                    Weapon::Pulse => &[402, 403, 404, 405, 406, 407, 408, 409, 410, 411],
                    Weapon::Ripper => &[274, 276, 301, 346],
                    Weapon::Minigun => &[513, 517, 519, 522, 524, 529],
                    Weapon::Flak => &[20, 269],
                    Weapon::Rocket => &[268, 269, 293],
                    Weapon::Sniper => &[24, 39, 45, 46, 47, 49],
                    Weapon::Redeemer => &[31, 34, 38, 40, 45, 47],
                    Weapon::Translocator => &[226, 308, 309, 310, 316, 321],
                    Weapon::Enforcer => &[369, 370, 374, 375, 376],
                };
                if weapon == Weapon::Shock
                    && mesh.triangles.get(0).is_some_and(|triangle| {
                        [48, 52, 53, 54, 60, 61].iter().all(|&index| {
                            mesh.triangles.get(index).is_some_and(|neighbor| {
                                neighbor.vertices[2] == triangle.vertices[2]
                            })
                        })
                    })
                {
                    // All triangles in the front cap share the vertex on the bore axis.
                    weapon_assets.muzzle_triangle = Some((0, [2, 2]));
                }
                if weapon == Weapon::Enforcer
                    && matches!(package.name(export.name).ok(), Some("AutoML" | "AutoMR"))
                {
                    // Opposite corners of the front barrel opening in the GOTY view mesh.
                    let edge = |a, other, b| {
                        mesh.triangles.iter().enumerate().find_map(|(index, tri)| {
                            let slot = |vertex| tri.vertices.iter().position(|&id| id == vertex);
                            slot(other)?;
                            Some((index, [slot(a)?, slot(b)?]))
                        })
                    };
                    weapon_assets.muzzle_triangle = edge(76, 84, 85);
                    weapon_assets.case_triangle = edge(125, 30, 150);
                }
                let rest = mesh.sequence(&["Still", "Idle"]).map_or(0, |seq| seq.start);
                let transform =
                    |point| rotate(product(point - mesh.origin, mesh.scale), mesh.rotation);
                if let Some(Vec3(x, y, z)) = visual.player_offset {
                    // Bring the Flak mesh back toward the eye and keep the muzzle in frame.
                    let (x, z) = if weapon == Weapon::Flak {
                        (x - 0.22, z + 0.20)
                    } else {
                        (x, z)
                    };
                    let offset = Vec3(
                        x,
                        if offhand || matches!(weapon, Weapon::Redeemer | Weapon::Translocator) {
                            y
                        } else {
                            -y
                        },
                        z,
                    );
                    let scale = visual.player_scale.unwrap_or(1.0);
                    let rocket_names = if weapon == Weapon::Rocket {
                        let (package, export) = assets.object(class);
                        let mut names = [
                            ["Load1", "Load2", "Load3", "Load4", "Load5", "Load6"],
                            [
                                "Rotate1", "Rotate2", "Rotate3", "Rotate4", "Rotate5", "Rotate3",
                            ],
                            ["Fire1", "Fire2", "Fire3", "Fire4", "Fire2", "Fire3"],
                        ]
                        .map(|group| group.map(str::to_owned));
                        if let Ok(mut props) = class_properties(package, export) {
                            while let Ok(Some(prop)) = props.next_tag() {
                                let group = match prop.name {
                                    "LoadAnim" => 0,
                                    "RotateAnim" => 1,
                                    "FireAnim" => 2,
                                    _ => continue,
                                };
                                if prop.array_index < 6 {
                                    let mut value = prop.value;
                                    if let Ok(name) =
                                        value.index().and_then(|index| package.name(index))
                                    {
                                        names[group][prop.array_index] = name.to_owned();
                                    }
                                }
                            }
                        }
                        Some(names)
                    } else {
                        None
                    };
                    let mut pose = |index| {
                        let vertices: Vec<_> = mesh
                            .frame(index)
                            .unwrap_or_default()
                            .iter()
                            .copied()
                            .map(|point| (transform(point) * scale + offset) * 64.0)
                            .collect();
                        mesh_faces(&mut assets, &mut textures, object, visual, mesh, &vertices)
                    };
                    let mut motion = |names: &[&str], factor| {
                        mesh.sequence(names)
                            .map_or_else(Motion::default, |seq| Motion {
                                frames: (seq.start..seq.end).map(&mut pose).collect(),
                                rate: seq.rate * factor,
                            })
                    };
                    if let Some(names) = &rocket_names {
                        if let Some(rocket) = &mut weapon_assets.rocket {
                            rocket.loads = std::array::from_fn(|i| motion(&[&names[0][i]], 1.0));
                            rocket.rotations =
                                std::array::from_fn(|i| motion(&[&names[1][i]], 1.0));
                            rocket.fires = std::array::from_fn(|i| motion(&[&names[2][i]], 0.6));
                        }
                    }
                    weapon_assets.primary_motion = motion(
                        &["Shoot", "Fire1", "Fire", "Shoot1", "ShootLoop", "Firing"],
                        match weapon {
                            Weapon::Enforcer => 0.81,
                            Weapon::Shock => shock::firing_rate(false),
                            Weapon::Hammer => 0.65,
                            Weapon::Minigun => 1.6,
                            Weapon::Redeemer => 0.3,
                            Weapon::Bio => 1.05,
                            _ => 1.0,
                        },
                    );
                    weapon_assets.alternate_motion = motion(
                        &["Shot2", "Fire2", "AltFire", "BoltLoop", "AltFiring"],
                        match weapon {
                            Weapon::Shock => shock::firing_rate(true),
                            _ => 1.0,
                        },
                    );
                    weapon_assets.select_motion = motion(&["Select"], 1.0);
                    weapon_assets.down_motion = motion(&["Down"], 1.0);
                    weapon_assets.load = match weapon {
                        Weapon::Hammer => motion(&["Pull"], 0.2),
                        Weapon::Rocket => motion(&["Load1"], 1.0),
                        Weapon::Bio => motion(&["Charging"], 0.24),
                        _ => Motion::default(),
                    };
                    if weapon == Weapon::Hammer {
                        weapon_assets.alternate_motion = motion(&["Shake"], 1.0);
                    }
                    if weapon == Weapon::Bio {
                        weapon_assets.alternate_motion = motion(&["Fire"], 0.4);
                        weapon_assets.loaded = motion(&["Loaded"], 1.0);
                        weapon_assets.walking = motion(&["Walking"], 0.3);
                    }
                    if weapon == Weapon::Minigun {
                        weapon_assets.alternate_motion = motion(&["Shoot1"], 1.3);
                        weapon_assets.attack_end = motion(&["UnWind"], 1.5);
                    }
                    if weapon == Weapon::Pulse {
                        weapon_assets.primary_motion = motion(&["ShootLoop"], 1.5);
                        weapon_assets.attack_start = motion(&["BoltStart"], 1.0);
                        weapon_assets.attack_end = motion(&["BoltEnd"], 1.0);
                        weapon_assets.spin_down = motion(&["SpinDown"], 1.0);
                    }
                    if weapon == Weapon::Enforcer {
                        weapon_assets.attack_start = motion(&["T1"], 1.3);
                        weapon_assets.attack_end = motion(&["T2"], 0.9);
                    }
                    if weapon == Weapon::Translocator {
                        weapon_assets.primary_motion = motion(&["Throw"], 1.0);
                        weapon_assets.alternate_motion = motion(&["Thrown"], 1.2);
                        weapon_assets.select_motion = motion(&["Select"], 1.1);
                        weapon_assets.loaded = motion(&["ThrownFrame"], 1.0);
                        weapon_assets.load = motion(&["Idle"], 0.4);
                        weapon_assets.walking = motion(&["Idle2"], 0.2);
                    }
                    weapon_assets.view = pose(rest);
                }
            }
        }
        if !offhand_assets.view.is_empty() {
            weapon_assets.enforcer_offhand = Some(Box::new(offhand_assets));
        }
        arsenal.insert(weapon, weapon_assets);
    }
    let hud_texture = |name| {
        let id = find_export(&assets, "botpack", name, "Texture")?;
        let (package, export) = assets.object(id);
        Texture::read(package, export).ok().map(Arc::new)
    };
    let hud = crate::hud_art::Art {
        elements: hud_texture("HudElements1"),
        weapons: hud_texture("HUDWeapons"),
        crosshair: hud_texture("CHair1"),
        doll: hud_texture("Man"),
        belt: hud_texture("ManBelt"),
        amp: hud_texture("I_UDamage"),
        #[cfg(windows)]
        announcement_fonts: [12, 16, 18, 20, 22, 24, 30, 36].map(|size| {
            let package = &assets.packages[*assets.names.get("ladderfonts")?];
            crate::frontend::font::MenuFont::load(package, &format!("UTLadder{size}")).ok()
        }),
        #[cfg(windows)]
        radio_fonts: [
            ("engine", "SmallFont"),
            ("ladderfonts", "UTLadder10"),
            ("ladderfonts", "UTLadder14"),
            ("ladderfonts", "UTLadder16"),
        ]
        .map(|(package, name)| {
            let package = &assets.packages[*assets.names.get(package)?];
            crate::frontend::font::MenuFont::load(package, name).ok()
        }),
    };
    let mut pickup_sound = |name| {
        let sound = ["botpack", "unrealshare", "unreali"]
            .into_iter()
            .find_map(|package| find_export(&assets, package, name, "Sound"));
        cached_wave(&assets, &mut waves, sound)
    };
    let mut powered_skin = |name| {
        let id = find_export(&assets, "unrealshare", name, "FireTexture")?;
        cached_texture(&assets, &mut textures, id)
    };
    let powerups = crate::game::PowerupArt {
        boots_on: pickup_sound("BootSnd"),
        boots_jump: pickup_sound("BootJmp"),
        amp_fire: [pickup_sound("AmpFire"), pickup_sound("AmpFire2b")],
        amp_out: pickup_sound("AmpOut"),
        amp_skin: powered_skin("UDamageFX"),
        invis_skin: powered_skin("Invis"),
        shield_hit: pickup_sound("Sbelthe2"),
    };
    let (player, mut player_audio) = read_player(&mut assets, &mut waves);
    player_audio.gasp = ["hgasp1", "gasp02"].map(|name| {
        cached_wave(
            &assets,
            &mut waves,
            find_export(&assets, "botpack", name, "Sound"),
        )
    });
    player_audio.pain = ["injurL2", "injurL04", "injurM04", "injurH5"].map(|name| {
        cached_wave(
            &assets,
            &mut waves,
            find_export(&assets, "botpack", name, "Sound"),
        )
    });
    player_audio.death = ["deathc1", "deathc51", "deathc3"].map(|name| {
        cached_wave(
            &assets,
            &mut waves,
            find_export(&assets, "botpack", name, "Sound"),
        )
    });
    let (player_deaths, player_idle, player_clips) =
        player_models(&mut assets, &mut class_cache, &mut textures);
    let player_gibs = std::array::from_fn(|family| {
        player_gibs(
            &mut assets,
            &mut class_cache,
            &mut textures,
            &mut waves,
            family,
        )
    });
    let player_gib_sound = cached_wave(
        &assets,
        &mut waves,
        find_export(&assets, "botpack", "NewGib", "Sound"),
    );
    let characters = characters::load(&mut assets, &mut class_cache, &mut textures, &mut waves);
    let ordnance = Kind::ALL.map(|kind| {
        projectile_art(
            &mut assets,
            &mut class_cache,
            &mut textures,
            &mut waves,
            kind,
        )
    });
    let ballistics = read_ballistics(&mut assets, &mut class_cache, &mut textures, &mut waves);
    let mut liquid_audio = Vec::new();
    let zones =
        crate::movement::load_zones(map, zone_actors, level, |actor, mut zone, placement| {
            let mut class = assets.resolve(0, actor.class);
            let mut visited = HashSet::new();
            let mut chain = Vec::new();
            while let Some(id) = class.filter(|id| visited.insert(*id)) {
                let (_, export) = assets.object(id);
                if assets.packages[id.package].name(export.name).ok() == Some("ZoneInfo") {
                    break;
                }
                chain.push(id);
                class = assets.resolve(id.package, export.superclass);
            }
            if chain.is_empty() {
                zone = crate::movement::stock_liquid_zone(map.object_name(actor.class), zone);
            }
            let mut sounds = [None; 2];
            let mut apply_audio = |assets: &mut Assets<'_>, package, refs: [Option<i32>; 2]| {
                for (sound, reference) in sounds.iter_mut().zip(refs) {
                    if let Some(reference) = reference {
                        *sound = assets.resolve(package, reference);
                    }
                }
            };
            for id in chain.into_iter().rev() {
                let (package, export) = assets.object(id);
                if let Ok(properties) = class_properties(package, export)
                    && let Ok(references) = zone.apply(properties)
                {
                    apply_audio(&mut assets, id.package, references);
                }
            }
            apply_audio(&mut assets, 0, zone.apply(placement)?);
            let audio = sounds.map(|id| cached_wave(&assets, &mut waves, id));
            if audio.iter().any(Option::is_some) {
                zone.liquid_audio = Some(liquid_audio.len());
                liquid_audio.push(audio);
            }
            Ok(zone)
        })?;
    let match_announcer = [
        "FirstBlood",
        "DoubleKill",
        "MultiKill",
        "Winner",
        "LostMatch",
        "HeadShot",
        "UltraKill",
        "MonsterKill",
        "KillingSpree",
        "Rampage",
        "Dominating",
        "Unstoppable",
        "Godlike",
    ]
    .map(|name| {
        cached_wave(
            &assets,
            &mut waves,
            find_export(&assets, "announcer", name, "Sound"),
        )
    });
    let countdown_announcer = [
        "cd5min", "cd3min", "cd1min", "cd30sec", "cd10", "cd9", "cd8", "cd7", "cd6", "cd5", "cd4",
        "cd3", "cd2", "cd1",
    ]
    .map(|name| {
        cached_wave(
            &assets,
            &mut waves,
            find_export(&assets, "announcer", name, "Sound"),
        )
    });
    let ctf_announcer = (|| {
        let class = find_export(&assets, "botpack", "CTFGame", "Class")?;
        let (package, export) = assets.object(class);
        let mut properties = class_properties(package, export).ok()?;
        let mut refs = [0; 3];
        while let Some(mut property) = properties.next_tag().ok()? {
            match property.name {
                "CaptureSound" if property.array_index < 2 => {
                    refs[property.array_index] = property.value.compact().ok()?;
                }
                "ReturnSound" => refs[2] = property.value.compact().ok()?,
                _ => {}
            }
        }
        Some(refs.map(|reference| {
            let sound = assets.resolve(class.package, reference);
            cached_wave(&assets, &mut waves, sound)
        }))
    })()
    .unwrap_or_default();
    let dm_training = dm_training
        .then(|| {
            deathmatch_training(
                &mut assets,
                &mut class_cache,
                &mut textures,
                &mut waves,
                folder,
                training_barrels,
            )
        })
        .flatten();
    if let Some(training) = &dm_training {
        for barrel in &training.barrels {
            props[barrel.prop].visible = false;
        }
    }
    let ctf_training = ctf_training
        .then(|| capture_training(&assets, &mut waves, folder))
        .flatten();
    let ctf_icons = ["I_Home", "I_Capt", "I_Down"].map(|name| {
        let object = find_export(&assets, "botpack", name, "Texture")?;
        cached_texture(&assets, &mut textures, object)
    });
    let blood = blood_art(&mut assets, &mut class_cache, &mut textures);
    let shadows = ["PlayerShadow", "TargetShadow"].map(|name| {
        let class = find_export(&assets, "botpack", name, "Class")?;
        let shadow = appearance(&mut assets, &mut class_cache, Some(class));
        Some((
            cached_texture(&assets, &mut textures, shadow.texture?)?,
            shadow.scale,
        ))
    });
    Ok(Scene {
        shadows,
        props,
        arsenal,
        hud,
        player,
        player_audio,
        match_announcer,
        countdown_announcer,
        ctf_announcer,
        player_deaths,
        player_idle,
        player_clips,
        player_gibs,
        blood,
        player_gib_sound,
        characters,
        ordnance,
        ballistics,
        zones,
        powerups,
        liquid_audio,
        dm_training,
        ctf_training,
        ctf_icons,
        objectives,
        missing_mesh_materials,
    })
}

fn read_ballistics(
    assets: &mut Assets<'_>,
    classes: &mut HashMap<Object, Appearance>,
    textures: &mut HashMap<Object, Option<Arc<Texture>>>,
    waves: &mut HashMap<Object, Option<Arc<Wave>>>,
) -> crate::game::ballistics::Art {
    let [tracer, pistol_case, mini_case] =
        ["MTracer", "UT_ShellCase", "MiniShellCase"].map(|name| {
            let class = find_export(assets, "botpack", name, "Class");
            let visual = appearance(assets, classes, class);
            let Some(object) = visual.mesh else {
                return Motion::default();
            };
            let (package, export) = assets.object(object);
            let Ok(mesh) = Mesh::read(package, export) else {
                return Motion::default();
            };
            effect_motion(assets, textures, object, visual, &mesh, &["All"])
        });
    let mut texture = |name| {
        find_export(assets, "botpack", name, "Texture")
            .and_then(|object| cached_texture(assets, textures, object))
    };
    let smoke = ["us1_a00", "us2_a00", "us3_a00", "us8_a00"].map(&mut texture);
    let spark = texture("Sparky");
    let pock = ["pock0_t", "pock2_t", "pock4_t"].map(&mut texture);
    let pock_class = find_export(assets, "botpack", "Pock", "Class");
    let pock_scale = appearance(assets, classes, pock_class).scale;
    let mut sound = |name| {
        let object = ["botpack", "unrealshare", "unreali"]
            .into_iter()
            .find_map(|package| find_export(assets, package, name, "Sound"));
        cached_wave(assets, waves, object)
    };
    crate::game::ballistics::Art {
        tracer,
        cases: [pistol_case, mini_case],
        smoke,
        spark,
        wall_sounds: ["ricochet", "Impact1", "Impact2"].map(&mut sound),
        flesh: sound("ChunkHit"),
        shell: sound("shell2"),
        pock,
        pock_scale,
    }
}

fn player_models(
    assets: &mut Assets<'_>,
    classes: &mut HashMap<Object, Appearance>,
    textures: &mut HashMap<Object, Option<Arc<Texture>>>,
) -> ([Motion; 3], Motion, ActorClips) {
    let class = find_export(assets, "botpack", "TMale2", "Class");
    let mut visual = appearance(assets, classes, class);
    let Some(object) = visual.mesh else {
        return Default::default();
    };
    let (package, export) = assets.object(object);
    let Ok(mesh) = Mesh::read(package, export) else {
        return Default::default();
    };
    for (slot, name) in ["blkt1", "blkt2", "blkt3", "blkt4Malcom"]
        .into_iter()
        .enumerate()
    {
        visual.multiskins[slot] = find_export(assets, "soldierskins", name, "Texture");
    }
    player_animations(assets, textures, object, visual, &mesh)
}

fn player_animations(
    assets: &mut Assets<'_>,
    textures: &mut HashMap<Object, Option<Arc<Texture>>>,
    object: Object,
    visual: Appearance,
    mesh: &Mesh,
) -> ([Motion; 3], Motion, ActorClips) {
    let deaths = [
        &["Dead1", "Dead2", "Death1", "Death"][..],
        &["Dead3", "Dead2", "Dead1", "Death1", "Death"][..],
        &[
            "Dead8", "Dead7", "Dead4", "Dead2", "Dead1", "Death1", "Death",
        ][..],
    ]
    .map(|names| effect_motion(assets, textures, object, visual, mesh, names));
    let mut clip = |name| effect_motion(assets, textures, object, visual, mesh, &[name]);
    let idle = clip("Breath1");
    let clips = ActorClips {
        walk: clip("WalkSm"),
        run: clip("RunSm"),
        fire_run: clip("RunSmFr"),
        strafe: ["StrafeL", "StrafeR"].map(&mut clip),
        backpedal: clip("BackRun"),
        fire: clip("StillSmFr"),
        air: clip("JumpSmFr"),
        land: clip("LandSmFr"),
        hurt: clip("GutHit"),
        swim: clip("SwimSm"),
        heavy: crate::game::HeavyClips {
            idle: clip("Breath1L"),
            walk: clip("WalkLg"),
            run: clip("RunLg"),
            fire_run: clip("RunLgFr"),
            fire: clip("StillLgFr"),
            air: clip("JumpLgFr"),
            land: clip("LandLgFr"),
            swim: clip("SwimLg"),
        },
    };
    (deaths, idle, clips)
}

fn projectile_art(
    assets: &mut Assets<'_>,
    classes: &mut HashMap<Object, Appearance>,
    textures: &mut HashMap<Object, Option<Arc<Texture>>>,
    waves: &mut HashMap<Object, Option<Arc<Wave>>>,
    kind: Kind,
) -> ordnance::Art {
    let mut art = ordnance::Art::default();
    let Some(class) = find_export(assets, "botpack", kind.class(), "Class") else {
        return art;
    };
    let visual = appearance(assets, classes, Some(class));
    art.scale = Some(visual.scale);
    art.lifetime = visual.lifetime.filter(|lifetime| *lifetime > 0.0);
    let (package, export) = assets.object(class);
    let mut ambient = None;
    let mut radius = 32;
    let mut volume = 128;
    if let Ok(mut properties) = class_properties(package, export) {
        while let Ok(Some((name, mut value))) = properties.next() {
            match name {
                name if name.eq_ignore_ascii_case("speed") => art.speed = value.f32().ok(),
                "Damage" => art.damage = value.f32().ok(),
                "MyDamageType" => {
                    art.damage_type = value
                        .index()
                        .ok()
                        .and_then(|index| package.name(index).ok())
                        .map(str::to_owned)
                }
                "MomentumTransfer" => {
                    art.momentum = value.u32().ok().map(|value| value as i32 as f32)
                }
                "AmbientSound" => ambient = value.compact().ok(),
                "SoundRadius" => radius = value.byte().unwrap_or(radius),
                "SoundVolume" => volume = value.byte().unwrap_or(volume),
                _ => {}
            }
        }
    }
    art.ambience = ambient
        .and_then(|reference| assets.resolve(class.package, reference))
        .and_then(|object| cached_wave(assets, waves, Some(object)))
        .map(|wave| {
            (
                wave,
                (f32::from(radius) + 1.0) * 25.0,
                f32::from(volume) / 255.0,
            )
        });
    let (texture, package, sound, contact) = match kind {
        Kind::Pulse => ("pblst_a00", "botpack", "PulseExp", None),
        Kind::Rocket | Kind::Grenade => (
            "exp1_a00",
            "unrealshare",
            "Explo1",
            Some(("unrealshare", "GrenadeFloor")),
        ),
        Kind::Chunk => ("Chunk_a00", "botpack", "Hit1", Some(("botpack", "Hit1"))),
        Kind::FlakShell => ("Exp2_a00", "unrealshare", "Expl04", None),
        Kind::Razor => (
            "HEexpl1_a00",
            "unreali",
            "BladeHit",
            Some(("unreali", "BladeHit")),
        ),
        Kind::RazorAlt => ("HEexpl1_a00", "unrealshare", "Expl03", None),
        Kind::Warhead | Kind::GuidedWarhead => ("we_a00", "botpack", "WarExplo", None),
        _ => (
            "g1r_a00",
            "unrealshare",
            "Explg02",
            Some(("botpack", "GelHit")),
        ),
    };
    art.explosion = find_export(assets, package, texture, "Texture")
        .or_else(|| find_export(assets, "botpack", texture, "Texture"))
        .and_then(|id| cached_texture(assets, textures, id));
    art.sound = cached_wave(assets, waves, find_export(assets, package, sound, "Sound"));
    art.contact = contact.and_then(|(package, sound)| {
        cached_wave(assets, waves, find_export(assets, package, sound, "Sound"))
    });
    if kind == Kind::Pulse {
        art.sprite = visual
            .texture
            .and_then(|id| cached_texture(assets, textures, id))
            .or_else(|| art.explosion.clone());
    } else if let Some(object) = visual.mesh {
        let (package, export) = assets.object(object);
        if let Ok(mesh) = Mesh::read(package, export) {
            art.flight = effect_motion(
                assets,
                textures,
                object,
                visual,
                &mesh,
                &[
                    "missile", "Flying", "Spin", "Wing", "WingIn", "Still", "All",
                ],
            );
            art.stuck = effect_motion(assets, textures, object, visual, &mesh, &["Hit", "Still"]);
            if matches!(kind, Kind::Gel | Kind::Glob | Kind::Splash) {
                art.flight.rate *= 0.4;
                art.dripping = effect_motion(assets, textures, object, visual, &mesh, &["Drip"]);
                art.dripping.rate *= 0.1;
                art.sliding = effect_motion(assets, textures, object, visual, &mesh, &["Slide"]);
                art.sliding.rate *= 0.2;
                art.collision_radius = visual.collision_radius.unwrap_or(2.0);
                art.collision_height = visual.collision_height.unwrap_or(2.0);
                let class = find_export(assets, "botpack", "BioMark", "Class");
                let mark = appearance(assets, classes, class);
                art.scorch = mark
                    .texture
                    .and_then(|id| cached_texture(assets, textures, id))
                    .map(|texture| (texture, mark.scale, 23.0));
            }
        }
    }
    if kind == Kind::Rocket {
        art.trail = find_export(assets, "botpack", "JRFlare", "Texture")
            .and_then(|id| cached_texture(assets, textures, id));
    }
    if kind == Kind::Rocket || kind.warhead() {
        art.smoke = ["us1_a00", "us2_a00", "us3_a00", "us8_a00"].map(|name| {
            find_export(assets, "botpack", name, "Texture")
                .and_then(|id| cached_texture(assets, textures, id))
        });
    }
    if matches!(
        kind,
        Kind::Rocket
            | Kind::Grenade
            | Kind::Gel
            | Kind::Glob
            | Kind::Splash
            | Kind::Razor
            | Kind::RazorAlt
            | Kind::Warhead
            | Kind::GuidedWarhead
    ) {
        let splash = matches!(kind, Kind::Razor | Kind::RazorAlt);
        let class = find_export(
            assets,
            "unrealshare",
            if splash { "Splash" } else { "WaterRing" },
            "Class",
        );
        let mut visual = appearance(assets, classes, class);
        visual.scale = 1.0;
        if let Some(object) = visual.mesh {
            let (package, export) = assets.object(object);
            if let Ok(mesh) = Mesh::read(package, export) {
                art.water = effect_motion(
                    assets,
                    textures,
                    object,
                    visual,
                    &mesh,
                    &[if splash { "Burst" } else { "Explosion" }],
                );
                art.water.rate *= if splash { 2.0 } else { 0.25 };
                art.water_lifetime = if splash {
                    art.water.duration()
                } else {
                    visual
                        .lifetime
                        .filter(|&time| time > 0.0)
                        .unwrap_or(art.water.duration())
                };
            }
        }
    }
    if matches!(kind, Kind::Warhead | Kind::GuidedWarhead) {
        art.collision_radius = visual.collision_radius.unwrap_or(15.0);
        art.collision_height = visual.collision_height.unwrap_or(8.0);
        let smoke_class = find_export(assets, "botpack", "UTSmokeTrail", "Class");
        let smoke = appearance(assets, classes, smoke_class);
        if let Some(object) = smoke.mesh {
            let (package, export) = assets.object(object);
            if let Ok(mesh) = Mesh::read(package, export)
                && let Some(frame) = mesh.frame(0)
            {
                art.smoke_offsets = effect_vertices(&mesh, frame, smoke.scale);
            }
        }
        art.contact = cached_wave(
            assets,
            waves,
            find_export(assets, "unrealshare", "Expl03", "Sound"),
        );
        let mark_class = find_export(assets, "botpack", "NuclearMark", "Class");
        let mark = appearance(assets, classes, mark_class);
        art.scorch = mark
            .texture
            .and_then(|id| cached_texture(assets, textures, id))
            .map(|texture| {
                (
                    texture,
                    mark.scale,
                    mark.lifetime.filter(|&time| time > 0.0).unwrap_or(23.0),
                )
            });
        art.second_explosion = find_export(assets, "botpack", "ne_a00", "Texture")
            .and_then(|id| cached_texture(assets, textures, id));
        let class = find_export(assets, "botpack", "ShockWave", "Class");
        let wave = appearance(assets, classes, class);
        if let Some(object) = wave.mesh {
            let (package, export) = assets.object(object);
            if let Ok(mesh) = Mesh::read(package, export)
                && let Some(frame) = mesh.frame(0)
            {
                let vertices = effect_vertices(&mesh, frame, 1.0);
                art.wavefront = mesh_faces(assets, textures, object, wave, &mesh, &vertices);
            }
        }
    }
    art
}

fn read_translocator(
    assets: &mut Assets<'_>,
    classes: &mut HashMap<Object, Appearance>,
    textures: &mut HashMap<Object, Option<Arc<Texture>>>,
    waves: &mut HashMap<Object, Option<Arc<Wave>>>,
    class: Object,
    weapon: Appearance,
) -> Option<crate::game::deathmatch::translocation::Art> {
    use crate::game::deathmatch::translocation::Art;
    let (package, export) = assets.object(class);
    let mut properties = class_properties(package, export).ok()?;
    let mut launch_speed = 1000.0;
    while let Some(mut prop) = properties.next_tag().ok()? {
        if prop.name == "MaxTossForce" {
            launch_speed = prop.value.f32().ok()?.max(1.0);
        }
    }
    let target = find_export(assets, "botpack", "TranslocatorTarget", "Class")?;
    let appearance = appearance(assets, classes, Some(target));
    let (package, export) = assets.object(target);
    let mut properties = class_properties(package, export).ok()?;
    let (mut threshold, mut mass, mut impact) = (20.0, 10.0, None);
    while let Some(mut prop) = properties.next_tag().ok()? {
        match prop.name {
            "DisruptionThreshold" => threshold = prop.value.f32().ok()?.max(0.0),
            "Mass" => mass = prop.value.f32().ok()?.max(1.0),
            "ImpactSound" => impact = Some(prop.value.compact().ok()?),
            _ => {}
        }
    }
    let impact = impact.and_then(|reference| assets.resolve(target.package, reference));
    let object = appearance.mesh?;
    let (package, export) = assets.object(object);
    let mesh = Mesh::read(package, export).ok()?;
    let mut module = effect_motion(assets, textures, object, appearance, &mesh, &["Open"]);
    module.rate *= 0.1;
    let impact = cached_wave(assets, waves, impact);
    let glow = ["Tranglow", "Tranglowb"].map(|name| {
        let id = find_export(assets, "botpack", name, "Texture")?;
        cached_texture(assets, textures, id)
    });
    let mut sound =
        |name| cached_wave(assets, waves, find_export(assets, "botpack", name, "Sound"));
    Some(Art {
        glow,
        module,
        launch_speed,
        threshold,
        mass,
        impact,
        radius: appearance.collision_radius.unwrap_or(8.0),
        height: appearance.collision_height.unwrap_or(4.0),
        pickup: sound("AmmoPick"),
        disrupted: sound("TDisrupt"),
        teleport: sound("Resp2A"),
        view_offset: weapon.player_offset.unwrap_or_default(),
    })
}

fn objective_motion(
    assets: &mut Assets<'_>,
    classes: &mut HashMap<Object, Appearance>,
    textures: &mut HashMap<Object, Option<Arc<Texture>>>,
    class: &str,
    animation: &str,
    team: Option<usize>,
) -> Motion {
    let class = find_export(assets, "botpack", class, "Class");
    let mut visual = appearance(assets, classes, class);
    let Some(object) = visual.mesh else {
        return Motion::default();
    };
    if let Some(team) = team {
        let skin = find_export(assets, "botpack", ["JpflagR", "JpflagB"][team], "Texture");
        visual.skin = skin;
    }
    let (package, export) = assets.object(object);
    let Ok(mesh) = Mesh::read(package, export) else {
        return Motion::default();
    };
    effect_motion(assets, textures, object, visual, &mesh, &[animation])
}

fn effect_motion(
    assets: &mut Assets<'_>,
    textures: &mut HashMap<Object, Option<Arc<Texture>>>,
    object: Object,
    visual: Appearance,
    mesh: &Mesh,
    names: &[&str],
) -> Motion {
    let Some(seq) = mesh.sequence(names) else {
        return Motion::default();
    };
    Motion {
        rate: seq.rate,
        frames: (seq.start..seq.end)
            .map(|frame| {
                let vertices =
                    effect_vertices(mesh, mesh.frame(frame).unwrap_or_default(), visual.scale);
                let mut faces = mesh_faces(assets, textures, object, visual, mesh, &vertices);
                if let Some(indices) = mesh.attachment
                    && let [Some(a), Some(b), Some(c)] = indices.map(|id| vertices.get(id).copied())
                {
                    faces.push(Face {
                        vertices: vec![a, b, c],
                        mesh_triangle: Some(mesh.triangles.len()),
                        normal: (b - a).cross(c - a),
                        color: [0.0; 3],
                        flags: 1,
                        sky: false,
                        texture: None,
                        lightmap: None,
                        origin: a,
                        u_axis: Vec3::default(),
                        v_axis: Vec3::default(),
                        pan: [0.0; 2],
                    });
                }
                faces
            })
            .collect(),
    }
}

fn pulse_beam(
    assets: &mut Assets<'_>,
    classes: &mut HashMap<Object, Appearance>,
    textures: &mut HashMap<Object, Option<Arc<Texture>>>,
    starter: bool,
) -> Option<Vec<Vec<Face>>> {
    let class = find_export(
        assets,
        "botpack",
        if starter { "StarterBolt" } else { "PBolt" },
        "Class",
    )?;
    let mut visual = appearance(assets, classes, Some(class));
    let object = visual.mesh?;
    let (package, export) = assets.object(object);
    let mesh = Mesh::read(package, export).ok()?;
    let mut vertices = effect_vertices(&mesh, mesh.frame(0)?, visual.scale);
    let min = vertices.iter().map(|p| p.0).fold(f32::INFINITY, f32::min);
    let max = vertices
        .iter()
        .map(|p| p.0)
        .fold(f32::NEG_INFINITY, f32::max);
    if max - min < 0.1 {
        return None;
    }
    for point in &mut vertices {
        point.0 = (point.0 - min) * 81.0 / (max - min);
    }
    let mut frames = Vec::new();
    let textures_names = if starter {
        ["sbolt0", "sbolt1", "sbolt2", "sbolt3", "sbolt4"]
    } else {
        ["pbolt0", "pbolt1", "pbolt2", "pbolt3", "pbolt4"]
    };
    for name in textures_names {
        visual.skin = find_export(assets, "botpack", name, "Texture");
        frames.push(mesh_faces(
            assets, textures, object, visual, &mesh, &vertices,
        ));
    }
    Some(frames)
}

fn read_shock(
    assets: &mut Assets<'_>,
    classes: &mut HashMap<Object, Appearance>,
    textures: &mut HashMap<Object, Option<Arc<Texture>>>,
    waves: &mut HashMap<Object, Option<Arc<Wave>>>,
    weapon: Appearance,
) -> shock::Assets {
    let mut art = shock::Assets::default();
    art.fire_offset = weapon.fire_offset.unwrap_or(art.fire_offset);
    if let Some(bolt) = find_export(assets, "botpack", "ShockProj", "Class") {
        let visual = appearance(assets, classes, Some(bolt));
        art.lifetime = visual.lifetime.unwrap_or(art.lifetime);
        art.bolt_scale = visual.scale;
        art.bolt = visual
            .texture
            .and_then(|id| cached_texture(assets, textures, id));
        let (package, export) = assets.object(bolt);
        let mut impact = 0;
        let mut combo = 0;
        if let Ok(mut properties) = class_properties(package, export) {
            while let Ok(Some((name, mut value))) = properties.next() {
                let property = match name {
                    "MomentumTransfer" => {
                        if let Ok(value) = value.u32() {
                            art.momentum = value as i32 as f32;
                        }
                        continue;
                    }
                    "Speed" => &mut art.speed,
                    "Damage" => &mut art.damage,
                    "CollisionRadius" => &mut art.radius,
                    "CollisionHeight" => &mut art.half_height,
                    "ImpactSound" => {
                        impact = value.compact().unwrap_or(0);
                        continue;
                    }
                    "ExploSound" => {
                        combo = value.compact().unwrap_or(0);
                        continue;
                    }
                    _ => continue,
                };
                if let Ok(value) = value.f32()
                    && value.is_finite()
                    && value > 0.0
                {
                    *property = value;
                }
            }
        }
        let impact = assets.resolve(bolt.package, impact);
        let combo = assets.resolve(bolt.package, combo);
        art.hit_sound = cached_wave(assets, waves, impact);
        art.combo_sound = cached_wave(assets, waves, combo);
    }
    art.beam = (|| {
        let class = find_export(assets, "botpack", "ShockBeam", "Class")?;
        let visual = appearance(assets, classes, Some(class));
        let texture = cached_texture(assets, textures, visual.texture?)?;
        let (package, export) = assets.object(visual.mesh?);
        let mesh = Mesh::read(package, export).ok()?;
        let points = effect_vertices(&mesh, mesh.frame(0)?, visual.scale);
        Some(shock::BeamArt {
            texture,
            points,
            scale: visual.scale,
            lifetime: visual.lifetime?,
        })
    })();
    art.blast = (|| {
        let class = find_export(assets, "botpack", "ShockExplo", "Class")?;
        let visual = appearance(assets, classes, Some(class));
        let texture = cached_texture(assets, textures, visual.texture?)?;
        let (package, export) = assets.object(class);
        let mut properties = class_properties(package, export).ok()?;
        let mut sound = 0;
        while let Ok(Some((name, mut value))) = properties.next() {
            if name == "EffectSound1" {
                sound = value.compact().unwrap_or(0);
                break;
            }
        }
        let sound = assets.resolve(class.package, sound);
        Some(shock::BlastArt {
            texture,
            scale: visual.scale,
            lifetime: visual.lifetime?,
            sound: cached_wave(assets, waves, sound),
        })
    })();
    art.wavefront = (|| {
        let class = find_export(assets, "botpack", "ShockrifleWave", "Class")?;
        let visual = appearance(assets, classes, Some(class));
        let object = visual.mesh?;
        let (package, export) = assets.object(object);
        let mesh = Mesh::read(package, export).ok()?;
        let vertices = effect_vertices(&mesh, mesh.frame(0)?, visual.scale);
        Some(shock::WavefrontArt {
            faces: mesh_faces(assets, textures, object, visual, &mesh, &vertices),
            lifetime: visual.lifetime?,
        })
    })();
    for (index, (name, rate)) in [
        ("UT_RingExplosion", 0.35),
        ("UT_RingExplosion5", 0.35),
        ("UT_ComboRing", 0.1),
    ]
    .into_iter()
    .enumerate()
    {
        art.rings[index] = (|| {
            let class = find_export(assets, "botpack", name, "Class")?;
            let visual = appearance(assets, classes, Some(class));
            let object = visual.mesh?;
            let (package, export) = assets.object(object);
            let mesh = Mesh::read(package, export).ok()?;
            let seq = mesh.sequence(&["Explo"])?;
            let frames: Vec<_> = (seq.start..seq.end)
                .map(|frame| {
                    let vertices =
                        effect_vertices(&mesh, mesh.frame(frame).unwrap_or_default(), visual.scale);
                    mesh_faces(assets, textures, object, visual, &mesh, &vertices)
                })
                .collect();
            Some(shock::RingArt {
                motion: Motion {
                    frames,
                    rate: seq.rate * rate,
                },
                lifetime: visual.lifetime?,
            })
        })();
    }
    art
}

fn localized_section(folder: &Path, file: &str, section: &str) -> HashMap<String, String> {
    for directory in ["../System", "../SystemLocalized/int"] {
        let Ok(bytes) = fs::read(folder.join(directory).join(file)) else {
            continue;
        };
        let source = String::from_utf8(bytes)
            .unwrap_or_else(|error| error.as_bytes().iter().copied().map(char::from).collect());
        let mut active = false;
        let mut entries = HashMap::new();
        for line in source.trim_start_matches('\u{feff}').lines().map(str::trim) {
            if let Some(label) = line
                .strip_prefix('[')
                .and_then(|label| label.strip_suffix(']'))
            {
                active = label.eq_ignore_ascii_case(section);
            } else if active
                && !line.starts_with(';')
                && let Some((key, value)) = line.split_once('=')
            {
                entries.insert(
                    key.trim().to_ascii_lowercase(),
                    value.trim().trim_matches('"').replace("\\n", "\n"),
                );
            }
        }
        if !entries.is_empty() {
            return entries;
        }
    }
    HashMap::new()
}

fn assault_briefing(
    assets: &mut Assets<'_>,
    map: &Package<'_>,
    actors: &[&Export],
    path: &Path,
    folder: &Path,
    textures: &mut HashMap<Object, Option<Arc<Texture>>>,
) -> io::Result<Vec<crate::assault::ObjectivePage>> {
    let Some(actor) = actors
        .iter()
        .find(|actor| map.object_name(actor.class) == Some("AssaultInfo"))
    else {
        return Ok(Vec::new());
    };
    let mut properties = map.properties(actor)?;
    let mut desc: [String; 8] = Default::default();
    let mut images = [0; 8];
    let mut count = 0;
    while let Some(property) = properties.next_tag()? {
        let mut value = property.value;
        match property.name {
            "ObjDesc" if property.array_index < desc.len() => {
                desc[property.array_index] = value.string(map.version)?;
            }
            "ObjShots" if property.array_index < images.len() => {
                images[property.array_index] = value.compact()?;
            }
            "NumObjShots" => count = (value.u32()? as usize).min(images.len()),
            _ => {}
        }
    }
    let file = path.with_extension("int");
    let localized = file
        .file_name()
        .and_then(|name| name.to_str())
        .map_or_else(HashMap::new, |file| {
            localized_section(folder, file, &map.names[actor.name])
        });
    Ok(desc
        .into_iter()
        .zip(images)
        .enumerate()
        .take(if count == 0 { 8 } else { count })
        .filter_map(|(index, (text, image))| {
            let description = localized
                .get(&format!("objdesc[{index}]"))
                .cloned()
                .unwrap_or(text);
            let image = assets
                .resolve(0, image)
                .and_then(|object| cached_texture(assets, textures, object));
            (!description.trim().is_empty() || image.is_some())
                .then_some(crate::assault::ObjectivePage { description, image })
        })
        .collect())
}

fn capture_training(
    assets: &Assets<'_>,
    waves: &mut HashMap<Object, Option<Arc<Wave>>>,
    folder: &Path,
) -> Option<crate::game::deathmatch::ctf_training::Data> {
    use crate::game::deathmatch::ctf_training::{Data, LESSON_COUNT};
    let class = find_export(assets, "botpack", "TrainingCTF", "Class")?;
    let (package, export) = assets.object(class);
    let mut props = class_properties(package, export).ok()?;
    let mut voices: [String; LESSON_COUNT] = Default::default();
    let mut subtitles: [String; LESSON_COUNT] = Default::default();
    while let Some(mut prop) = props.next_tag().ok()? {
        if prop.array_index >= LESSON_COUNT {
            continue;
        }
        match prop.name {
            "CTF" => voices[prop.array_index] = prop.value.string(package.version).ok()?,
            "TutMessage" => {
                subtitles[prop.array_index] = prop.value.string(package.version).ok()?
            }
            _ => {}
        }
    }
    let localized = localized_section(folder, "Botpack.int", "TrainingCTF");
    let lines = voices
        .into_iter()
        .zip(subtitles)
        .enumerate()
        .map(|(index, (voice, text))| {
            let (package, _) = voice.split_once('.')?;
            let name = voice.rsplit('.').next()?;
            let sound = find_export(assets, &package.to_ascii_lowercase(), name, "Sound");
            let text = localized
                .get(&format!("tutmessage[{index}]"))
                .cloned()
                .unwrap_or(text);
            Some((text, cached_wave(assets, waves, sound)?))
        })
        .collect::<Option<Vec<_>>>()?
        .try_into()
        .ok()?;

    let roster = find_export(assets, "botpack", "RatedMatchCTFTUT", "Class")?;
    let (package, export) = assets.object(roster);
    let mut props = class_properties(package, export).ok()?;
    let (mut bots, mut allies) = (0, 0);
    while let Some(mut prop) = props.next_tag().ok()? {
        match prop.name {
            "NumBots" => bots = (prop.value.u32().ok()? as i32).clamp(0, 15) as usize,
            "NumAllies" => allies = (prop.value.u32().ok()? as i32).clamp(0, 7) as usize,
            _ => {}
        }
    }
    let teleport = cached_wave(
        assets,
        waves,
        find_export(assets, "botpack", "Resp2A", "Sound"),
    );
    Some(Data {
        lines,
        bots,
        allies: allies.min(bots),
        teleport,
    })
}

fn deathmatch_training(
    assets: &mut Assets<'_>,
    classes: &mut HashMap<Object, Appearance>,
    textures: &mut HashMap<Object, Option<Arc<Texture>>>,
    waves: &mut HashMap<Object, Option<Arc<Wave>>>,
    folder: &Path,
    barrels: Vec<crate::game::deathmatch::dm_training::Barrel>,
) -> Option<crate::game::deathmatch::dm_training::Data> {
    use crate::game::deathmatch::dm_training::{Data, Lesson};
    if barrels.is_empty() {
        return None;
    }
    let class = find_export(assets, "botpack", "TrainingDM", "Class")?;
    let (package, export) = assets.object(class);
    let mut props = class_properties(package, export).ok()?;
    let mut voices: [String; 24] = Default::default();
    let mut texts: [String; 24] = Default::default();
    let mut parts: HashMap<String, String> = HashMap::new();
    while let Some(prop) = props.next_tag().ok()? {
        let mut value = prop.value;
        match prop.name {
            "DM" if prop.array_index < voices.len() => {
                voices[prop.array_index] = value.string(package.version).ok()?;
            }
            "TutMessage" if prop.array_index < texts.len() => {
                texts[prop.array_index] = value.string(package.version).ok()?;
            }
            name if name.starts_with("TutMessage") && name.ends_with("Parts") => {
                parts.insert(
                    format!("{}[{}]", name.to_ascii_lowercase(), prop.array_index),
                    value.string(package.version).ok()?,
                );
            }
            _ => {}
        }
    }
    parts.extend(localized_section(folder, "Botpack.int", "TrainingDM"));
    for (index, text) in texts.iter_mut().enumerate() {
        if let Some(localized) = parts.get(&format!("tutmessage[{index}]")) {
            *text = localized.clone();
        }
    }
    for (index, keys) in [
        (4, &[0, 1, 2, 3][..]),
        (6, &[4][..]),
        (14, &[5][..]),
        (15, &[6][..]),
    ] {
        let segments = (0..=keys.len())
            .map(|part| parts.get(&format!("tutmessage{index}parts[{part}]")))
            .collect::<Option<Vec<_>>>();
        if let Some(segments) = segments {
            let mut text = segments[0].clone();
            for (&key, part) in keys.iter().zip(segments.into_iter().skip(1)) {
                let join = if part.starts_with(',') { "" } else { " " };
                text.push_str(&format!(" [{{{key}}}]{join}{part}"));
            }
            texts[index] = text;
        }
    }
    let lessons = voices
        .into_iter()
        .zip(texts)
        .map(|(voice, text)| {
            let (package, _) = voice.split_once('.')?;
            let name = voice.rsplit('.').next()?;
            let sound = find_export(assets, &package.to_ascii_lowercase(), name, "Sound");
            Some(Lesson {
                text,
                audio: cached_wave(assets, waves, sound)?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let nali = find_export(assets, "unrealshare", "Nali", "Class")?;
    let visual = appearance(assets, classes, Some(nali));
    let object = visual.mesh?;
    let (package, export) = assets.object(object);
    let mesh = Mesh::read(package, export).ok()?;
    let nali_idle = effect_motion(assets, textures, object, visual, &mesh, &["Breath"]);
    let nali_death = effect_motion(assets, textures, object, visual, &mesh, &["Dead"]);
    let (package, export) = assets.object(nali);
    let mut properties = class_properties(package, export).ok()?;
    let mut death_sound = 0;
    while let Some((name, mut value)) = properties.next().ok()? {
        if name == "Die" {
            death_sound = value.compact().ok()?;
            break;
        }
    }
    let nali_death_sound = assets.resolve(nali.package, death_sound);
    let nali_death_sound = cached_wave(assets, waves, nali_death_sound);
    let mut debris = crate::assault::Effects {
        walls: barrels
            .iter()
            .map(|barrel| crate::assault::Breakable::wooden_barrel(barrel.volume))
            .collect(),
        ..Default::default()
    };
    breakable_art(assets, classes, textures, waves, &mut debris).ok()?;
    let reveal_sound = cached_wave(
        assets,
        waves,
        find_export(assets, "botpack", "RespawnSound2", "Sound"),
    );
    let push_sounds = ["ObjectPush", "Endpush"].map(|name| {
        cached_wave(
            assets,
            waves,
            find_export(assets, "unrealshare", name, "Sound"),
        )
    });
    let gibs = training_nali_gibs(assets, classes, textures, waves, nali, visual.scale);
    Some(Data {
        lessons,
        barrels,
        nali_idle,
        nali_death,
        nali_radius: visual.collision_radius.unwrap_or(18.0),
        nali_height: visual.collision_height.unwrap_or(43.0),
        debris,
        reveal_sound,
        push_sounds,
        nali_death_sound,
        gibs,
    })
}

fn blood_art(
    assets: &mut Assets<'_>,
    classes: &mut HashMap<Object, Appearance>,
    textures: &mut HashMap<Object, Option<Arc<Texture>>>,
) -> crate::game::feedback::BloodArt {
    let mut art = crate::game::feedback::BloodArt::default();
    let class = find_export(assets, "botpack", "UT_BloodBurst", "Class");
    let burst = appearance(assets, classes, class);
    if let Some(object) = burst.mesh {
        let (package, export) = assets.object(object);
        if let Ok(mesh) = Mesh::read(package, export)
            && let Some(seq) = mesh.sequence(&["Burst"])
        {
            art.rate = seq.rate;
            art.frames = (seq.start..seq.end)
                .map(|frame| {
                    effect_vertices(&mesh, mesh.frame(frame).unwrap_or_default(), burst.scale)
                })
                .collect();
        }
    }
    art.drops = burst
        .multiskins
        .into_iter()
        .flatten()
        .filter_map(|id| cached_texture(assets, textures, id))
        .collect();
    if art.drops.is_empty() {
        art.drops = ["BD3", "BD4", "BD6", "BD9", "BD10"]
            .into_iter()
            .filter_map(|name| {
                let id = find_export(assets, "botpack", name, "Texture")?;
                cached_texture(assets, textures, id)
            })
            .collect();
    }
    let puff = appearance(
        assets,
        classes,
        find_export(assets, "botpack", "UT_BloodPuff", "Class"),
    );
    art.puff = puff
        .texture
        .and_then(|id| cached_texture(assets, textures, id));
    art.puff_scale = puff.scale;
    art.puff_lifetime = puff.lifetime.filter(|&time| time > 0.0).unwrap_or(0.35);
    let class = find_export(assets, "botpack", "BloodSplat", "Class");
    let splat = appearance(assets, classes, class);
    art.splat_scale = splat.scale;
    art.splat_lifetime = splat.lifetime.filter(|&time| time > 0.0).unwrap_or(18.0);
    if let Some(class) = class {
        let (package, export) = assets.object(class);
        let mut refs = Vec::new();
        if let Ok(mut props) = class_properties(package, export) {
            while let Ok(Some((name, mut value))) = props.next() {
                if name.eq_ignore_ascii_case("Splats")
                    && let Ok(reference) = value.compact()
                {
                    refs.push(reference);
                }
            }
        }
        art.splats = refs
            .into_iter()
            .filter_map(|reference| {
                let object = assets.resolve(class.package, reference)?;
                cached_texture(assets, textures, object)
            })
            .collect();
    }
    art
}

fn player_gibs(
    assets: &mut Assets<'_>,
    classes: &mut HashMap<Object, Appearance>,
    textures: &mut HashMap<Object, Option<Arc<Texture>>>,
    waves: &mut HashMap<Object, Option<Arc<Wave>>>,
    family: usize,
) -> Option<crate::game::deathmatch::dm_training::gibs::Art> {
    use crate::game::deathmatch::dm_training::gibs::{Art, Part};
    let heads = [
        "UT_HeadMale",
        "UT_HeadFemale",
        "UT_BossHead",
        "TSkaarjHead",
        "TNaliHead",
        "TCowHead",
    ];
    let (torso, arm, leg, foot) = match family {
        1 => (
            "TFemaleMasterChunk",
            "UT_FemaleArm",
            "UT_Thigh",
            "UT_FemaleFoot",
        ),
        2 => (
            "TBossMasterChunk",
            "UT_BossArm",
            "UT_BossThigh",
            "UT_MaleFoot",
        ),
        _ => ("TMaleMasterChunk", "UT_MaleArm", "UT_Thigh", "UT_MaleFoot"),
    };
    let head_package = if family < 3 { "botpack" } else { "multimesh" };
    let _ = find_export(assets, head_package, heads[family], "Class")?;
    let parts = [
        ("botpack", torso, 0.0),
        (head_package, heads[family], 0.65),
        ("botpack", arm, 0.15),
        ("botpack", leg, -0.2),
        ("botpack", foot, -0.6),
    ]
    .into_iter()
    .enumerate()
    .filter_map(|(part, (package, class, height))| {
        let class = find_export(assets, package, class, "Class")?;
        let visual = appearance(assets, classes, Some(class));
        let object = visual.mesh?;
        let (package, export) = assets.object(object);
        let mesh = Mesh::read(package, export).ok()?;
        let vertices = effect_vertices(&mesh, mesh.frame(0)?, visual.scale);
        let faces = mesh_faces(assets, textures, object, visual, &mesh, &vertices);
        (!faces.is_empty()).then_some(Part {
            faces,
            height,
            trail: part > 0,
        })
    })
    .collect::<Vec<_>>();
    if parts.len() < 2 {
        return None;
    }
    let mut spurt = objective_motion(assets, classes, textures, "UT_BloodBurst", "Burst", None);
    if spurt.frames.is_empty() {
        spurt = package_effect_motion(
            assets,
            classes,
            textures,
            "unrealshare",
            "BloodSpurt",
            "GravSpray2",
        );
    }
    let trail = package_effect_motion(
        assets,
        classes,
        textures,
        "unrealshare",
        "BloodTrail",
        "Trail",
    );
    let impacts = ["gibP1", "gibP3", "gibP4", "gibP5", "gibP6"].map(|name| {
        cached_wave(
            assets,
            waves,
            find_export(assets, "unrealshare", name, "Sound"),
        )
    });
    let class = find_export(assets, "botpack", "UTCreatureChunks", "Class");
    let visual = appearance(assets, classes, class);
    Some(Art {
        parts,
        spurt,
        trail,
        impacts,
        mass: 100.0,
        health: 100.0,
        collision: [
            visual.collision_radius.unwrap_or(6.0),
            visual.collision_height.unwrap_or(6.0),
        ],
        lifetime: Some(visual.lifetime.filter(|time| *time > 0.0).unwrap_or(15.0)),
    })
}

fn package_effect_motion(
    assets: &mut Assets<'_>,
    classes: &mut HashMap<Object, Appearance>,
    textures: &mut HashMap<Object, Option<Arc<Texture>>>,
    package: &str,
    class: &str,
    sequence: &str,
) -> Motion {
    let class = find_export(assets, package, class, "Class");
    let visual = appearance(assets, classes, class);
    let Some(object) = visual.mesh else {
        return Motion::default();
    };
    let (data, export) = assets.object(object);
    let Ok(mesh) = Mesh::read(data, export) else {
        return Motion::default();
    };
    effect_motion(assets, textures, object, visual, &mesh, &[sequence])
}

fn training_nali_gibs(
    assets: &mut Assets<'_>,
    classes: &mut HashMap<Object, Appearance>,
    textures: &mut HashMap<Object, Option<Arc<Texture>>>,
    waves: &mut HashMap<Object, Option<Arc<Wave>>>,
    nali: Object,
    scale: f32,
) -> Option<crate::game::deathmatch::dm_training::gibs::Art> {
    use crate::game::deathmatch::dm_training::gibs::{Art, Part};
    let (package, export) = assets.object(nali);
    let mut defaults = class_properties(package, export).ok()?;
    let (mut health, mut mass) = (100.0, 100.0);
    while let Some((name, mut value)) = defaults.next().ok()? {
        match name {
            "Health" => health = value.u32().ok()? as i32 as f32,
            "Mass" => mass = value.f32().ok()?,
            _ => {}
        }
    }
    let carcass = find_export(assets, "unrealshare", "NaliCarcass", "Class")?;
    let (package, export) = assets.object(carcass);
    let mut props = class_properties(package, export).ok()?;
    let (mut refs, mut heights) = ([0; 8], [0.0; 8]);
    let mut trails = [false; 8];
    while let Some(property) = props.next_tag().ok()? {
        let mut value = property.value;
        let index = property.array_index;
        if index < refs.len() {
            if property.name.eq_ignore_ascii_case("bodyparts") {
                refs[index] = value.compact().ok()?;
            } else if property.name.eq_ignore_ascii_case("zoffset") {
                heights[index] = value.f32().ok()?;
            } else if property.name.eq_ignore_ascii_case("trails") {
                trails[index] = value.f32().ok()? > 0.0;
            }
        }
    }
    let chunk = find_export(assets, "unrealshare", "CreatureChunks", "Class")?;
    let chunk_visual = appearance(assets, classes, Some(chunk));
    let master = find_export(assets, "unrealshare", "NaliMasterChunk", "Class");
    let master = appearance(assets, classes, master);
    let mut parts = Vec::new();
    for (index, (reference, height)) in refs.into_iter().zip(heights).enumerate() {
        let object = if index == 0 {
            master
                .mesh
                .or_else(|| assets.resolve(carcass.package, reference))
        } else {
            assets.resolve(carcass.package, reference)
        };
        let Some(object) = object else { break };
        let (package, export) = assets.object(object);
        let mesh = Mesh::read(package, export).ok()?;
        let vertices = effect_vertices(&mesh, mesh.frame(0)?, scale);
        let faces = mesh_faces(assets, textures, object, chunk_visual, &mesh, &vertices);
        parts.push(Part {
            faces,
            height,
            trail: index != 0 && trails[index],
        });
    }
    if parts.len() < 2 {
        return None;
    }
    let mut effect = |name, clip| -> Option<Motion> {
        let class = find_export(assets, "unrealshare", name, "Class")?;
        let visual = appearance(assets, classes, Some(class));
        let object = visual.mesh?;
        let (package, export) = assets.object(object);
        let mesh = Mesh::read(package, export).ok()?;
        Some(effect_motion(
            assets,
            textures,
            object,
            visual,
            &mesh,
            &[clip],
        ))
    };
    let mut spurt = effect("BloodSpurt", "GravSpray2").unwrap_or_default();
    spurt.rate *= 0.9;
    let trail = effect("BloodTrail", "Trail").unwrap_or_default();
    let impacts = ["gibP1", "gibP3", "gibP4", "gibP5", "gibP6"].map(|name| {
        cached_wave(
            assets,
            waves,
            find_export(assets, "unrealshare", name, "Sound"),
        )
    });
    Some(Art {
        parts,
        spurt,
        trail,
        impacts,
        health,
        mass,
        collision: [
            chunk_visual.collision_radius.unwrap_or(0.0),
            chunk_visual.collision_height.unwrap_or(0.0),
        ],
        lifetime: chunk_visual.lifetime.filter(|time| *time > 0.0),
    })
}

fn assault_tutorial(
    assets: &Assets<'_>,
    map: &Package<'_>,
    folder: &Path,
    waves: &mut HashMap<Object, Option<Arc<Wave>>>,
) -> Option<crate::assault::Tutorial> {
    let class = find_export(assets, "botpack", "TrainingAS", "Class")?;
    let (package, export) = assets.object(class);
    let mut properties = class_properties(package, export).ok()?;
    let mut voices: [Option<String>; 13] = Default::default();
    let mut messages: [String; 12] = Default::default();
    while let Some(property) = properties.next_tag().ok()? {
        let mut value = property.value;
        match property.name {
            "AS" if property.array_index < voices.len() => {
                voices[property.array_index] = value.string(package.version).ok();
            }
            "TutMessage" if property.array_index < messages.len() => {
                messages[property.array_index] = value.string(package.version).unwrap_or_default();
            }
            _ => {}
        }
    }
    let mut localized = localized_section(folder, "Botpack.int", "TrainingAS");
    for (index, subtitle) in messages.iter_mut().enumerate() {
        if let Some(text) = localized.remove(&format!("tutmessage[{index}]")) {
            *subtitle = text;
        }
    }
    let mut get_voice = |qualified: &str| {
        let (sound_package, _) = qualified.split_once('.')?;
        let leaf = qualified.rsplit('.').next()?;
        let object = find_export(assets, &sound_package.to_ascii_lowercase(), leaf, "Sound");
        cached_wave(assets, waves, object)
    };
    let mut lessons = Vec::with_capacity(messages.len());
    for (voice, subtitle) in voices.iter().zip(messages) {
        lessons.push(crate::assault::Lesson {
            subtitle,
            audio: get_voice(voice.as_deref()?)?,
        });
    }
    let completion = voices.last().and_then(Option::as_deref).and_then(get_voice);
    let config = find_export(assets, "botpack", "RatedMatchASTUT", "Class")?;
    let (package, export) = assets.object(config);
    let mut properties = class_properties(package, export).ok()?;
    let (mut bots, mut allies) = (0, 0);
    while let Some((name, mut value)) = properties.next().ok()? {
        match name {
            "NumBots" => bots = (value.u32().ok()? as i32).clamp(0, 8) as usize,
            "NumAllies" => allies = (value.u32().ok()? as i32).clamp(0, 8) as usize,
            _ => {}
        }
    }
    Some(crate::assault::Tutorial {
        lessons,
        completion,
        bots,
        allies: allies.min(bots),
        protected_fort: map
            .names
            .iter()
            .position(|name| name.eq_ignore_ascii_case("lickbird")),
    })
}

fn turret_smoke_art(
    assets: &mut Assets<'_>,
    classes: &mut HashMap<Object, Appearance>,
    textures: &mut HashMap<Object, Option<Arc<Texture>>>,
) -> Option<crate::assault::TurretSmoke> {
    let class = find_export(assets, "botpack", "UT_BlackSmoke", "Class")?;
    let visual = appearance(assets, classes, Some(class));
    let (package, export) = assets.object(class);
    let mut properties = class_properties(package, export).ok()?;
    let mut references = [0; 4];
    let mut rise = None;
    while let Some(property) = properties.next_tag().ok()? {
        let mut value = property.value;
        match property.name {
            "SSprites" if property.array_index < references.len() => {
                references[property.array_index] = value.compact().ok()?
            }
            "RisingRate" => rise = value.f32().ok(),
            _ => {}
        }
    }
    let variants: Vec<_> = references
        .into_iter()
        .filter_map(|reference| {
            let object = assets.resolve(class.package, reference)?;
            cached_texture(assets, textures, object)
        })
        .collect();
    let duration = variants.first()?.animation_duration();
    Some(crate::assault::TurretSmoke {
        variants,
        scale: visual.scale,
        rise: rise?,
        lifetime: visual
            .lifetime
            .filter(|&value| value > 0.0)
            .unwrap_or(duration),
    })
}

fn read_turret(
    assets: &mut Assets<'_>,
    classes: &mut HashMap<Object, Appearance>,
    textures: &mut HashMap<Object, Option<Arc<Texture>>>,
    waves: &mut HashMap<Object, Option<Arc<Wave>>>,
    instance: Properties<'_, '_>,
    placement: &VisualProperties,
    visual: Appearance,
    class: Object,
    minigun: bool,
) -> io::Result<crate::assault::Turret> {
    use crate::assault::{CannonProjectile, Turret, Volume};

    let team_class = find_export(assets, "botpack", "TeamCannon", "Class");
    let mut tag = None;
    let mut health = 220;
    let mut sight = 3000.0;
    let mut fov = 90.0;
    let mut sample = if minigun { 0.1 } else { 0.33 };
    let mut tracking = 25000.0;
    let mut lead = false;
    let mut projectile = None;
    let mut audio = [None; 3];
    let mut read = |mut properties: Properties<'_, '_>, package| -> io::Result<()> {
        while let Some(property) = properties.next_tag()? {
            let mut value = property.value;
            match property.name {
                "Tag" if package == 0 => tag = Some(value.index()?),
                "Health" => health = value.u32()? as i32,
                "SightRadius" => sight = value.f32()?,
                "FovAngle" => fov = value.f32()?,
                "SampleTime" => sample = value.f32()?,
                "TrackingRate" => tracking = (value.u32()? as i32) as f32,
                "bLeadTarget" => lead = property.boolean.unwrap_or(false),
                "ProjectileType" => projectile = Some((package, value.compact()?)),
                "FireSound" => audio[0] = Some((package, value.compact()?)),
                "ActivateSound" => audio[1] = Some((package, value.compact()?)),
                "DeActivateSound" => audio[2] = Some((package, value.compact()?)),
                _ => {}
            }
        }
        Ok(())
    };
    for object in team_class
        .into_iter()
        .chain((Some(class) != team_class).then_some(class))
    {
        let (package, export) = assets.object(object);
        if let Ok(defaults) = class_properties(package, export) {
            read(defaults, object.package)?;
        }
    }
    read(instance, 0)?;
    let audio = audio.map(|reference| {
        let object = reference.and_then(|(package, reference)| assets.resolve(package, reference));
        cached_wave(assets, waves, object)
    });
    let projectile = (!minigun)
        .then(|| {
            projectile
                .and_then(|(package, reference)| assets.resolve(package, reference))
                .or_else(|| find_export(assets, "botpack", "CannonShot", "Class"))
                .and_then(|class| {
                    let appearance = appearance(assets, classes, Some(class));
                    let mut speed = None;
                    let mut damage = None;
                    let mut impact = None;
                    let mut frames = [None; 8];
                    let mut current = Some(class);
                    let mut visited = HashSet::new();
                    while let Some(object) = current.filter(|object| visited.insert(*object)) {
                        let (package, export) = assets.object(object);
                        let superclass = export.superclass;
                        if let Ok(mut defaults) = class_properties(package, export) {
                            while let Ok(Some(prop)) = defaults.next_tag() {
                                let mut value = prop.value;
                                match prop.name {
                                    name if name.eq_ignore_ascii_case("Speed")
                                        && speed.is_none() =>
                                    {
                                        speed = value.f32().ok()
                                    }
                                    "Damage" if damage.is_none() => damage = value.f32().ok(),
                                    "ImpactSound" if impact.is_none() => {
                                        impact = value
                                            .compact()
                                            .ok()
                                            .map(|reference| (object.package, reference))
                                    }
                                    "SpriteAnim"
                                        if prop.array_index < frames.len()
                                            && frames[prop.array_index].is_none() =>
                                    {
                                        frames[prop.array_index] = value
                                            .compact()
                                            .ok()
                                            .map(|reference| (object.package, reference));
                                    }
                                    _ => {}
                                }
                            }
                        }
                        current = assets.resolve(object.package, superclass);
                    }
                    let (speed, damage) = (speed?, damage?);
                    let shock = {
                        let (package, export) = assets.object(class);
                        package
                            .name(export.name)
                            .is_ok_and(|name| name.eq_ignore_ascii_case("ShockProj"))
                    };
                    let impact =
                        impact.and_then(|(package, reference)| assets.resolve(package, reference));
                    let impact_audio = cached_wave(assets, waves, impact);
                    let mut sprites: Vec<_> = frames
                        .into_iter()
                        .flatten()
                        .filter_map(|(package, reference)| {
                            let object = assets.resolve(package, reference)?;
                            cached_texture(assets, textures, object)
                        })
                        .collect();
                    if sprites.is_empty()
                        && let Some(texture) = appearance
                            .texture
                            .and_then(|object| cached_texture(assets, textures, object))
                    {
                        sprites.push(texture);
                    }
                    (speed > 0.0 && damage > 0.0).then_some(CannonProjectile {
                        speed,
                        damage: damage.round() as u16,
                        radius: appearance.collision_radius.unwrap_or(0.0),
                        height: appearance.collision_height.unwrap_or(0.0),
                        lifetime: appearance.lifetime.unwrap_or(5.0),
                        scale: appearance.scale,
                        sprites,
                        shock,
                        impact_audio,
                    })
                })
        })
        .flatten();
    let active = if minigun {
        find_export(assets, "botpack", "grfinalgunM", "LodMesh")
    } else {
        visual.mesh
    };
    let base_class = find_export(
        assets,
        "botpack",
        if minigun { "GrBase" } else { "CeilingGunBase" },
        "Class",
    );
    let base_style = appearance(assets, classes, base_class);
    let flash_class = minigun
        .then(|| find_export(assets, "botpack", "CannonMuzzle", "Class"))
        .flatten();
    let flash_style = appearance(assets, classes, flash_class);
    let mut motion = |object: Option<Object>, clip: &str, style: Appearance| -> Motion {
        let Some(object) = object else {
            return Motion::default();
        };
        let (package, export) = assets.object(object);
        let Ok(mesh) = Mesh::read(package, export) else {
            return Motion::default();
        };
        let seq = mesh.sequence(&[clip]);
        let (start, end, rate) =
            seq.map_or((0, 1, 1.0), |seq| (seq.start, seq.end, seq.rate.max(1.0)));
        Motion {
            frames: (start..end)
                .filter_map(|i| {
                    let vertices = effect_vertices(&mesh, mesh.frame(i)?, style.scale);
                    Some(mesh_faces(
                        assets, textures, object, style, &mesh, &vertices,
                    ))
                })
                .collect(),
            rate,
        }
    };
    let active = active.or(visual.mesh);
    let base = motion(base_style.mesh, "", base_style)
        .frames
        .into_iter()
        .next()
        .unwrap_or_default();
    let muzzle = motion(flash_style.mesh, "", flash_style)
        .frames
        .into_iter()
        .next()
        .unwrap_or_default();
    let activate = motion(visual.mesh, "Activate", visual);
    let names = if minigun {
        ["Fire1", "Fire3", "Fire5", "Fire7", "Fire9", "Fire10"]
    } else {
        ["Fire1", "Fire2", "Fire3", "Fire4", "Fire5", "Fire6"]
    };
    let fire = names.map(|name| motion(active, name, visual));
    Ok(Turret {
        volume: Volume {
            position: placement.location,
            radius: visual.collision_radius.unwrap_or(28.0),
            height: visual.collision_height.unwrap_or(39.0),
        },
        yaw: placement.rotation.1,
        tag,
        health,
        sight,
        fov: (fov.clamp(0.0, 360.0).to_radians() * 0.5).cos(),
        sample: sample.max(0.02),
        tracking: tracking.abs() * std::f32::consts::TAU / 65_536.0,
        lead,
        minigun,
        projectile,
        activate,
        fire,
        base,
        muzzle,
        audio,
    })
}

fn breakable_art(
    assets: &mut Assets<'_>,
    classes: &mut HashMap<Object, Appearance>,
    textures: &mut HashMap<Object, Option<Arc<Texture>>>,
    waves: &mut HashMap<Object, Option<Arc<Wave>>>,
    effects: &mut crate::assault::Effects,
) -> io::Result<()> {
    for wall in &mut effects.walls {
        let sound = assets.resolve(0, wall.sound_ref);
        wall.sound = cached_wave(assets, waves, sound);
    }
    for (kind, name) in ["WallFragments", "WoodFragments", "GlassFragments"]
        .into_iter()
        .enumerate()
    {
        if !effects
            .walls
            .iter()
            .any(|wall| wall.materials[kind].count > 0)
        {
            continue;
        }
        let Some(class) = find_export(assets, "unrealshare", name, "Class") else {
            continue;
        };
        let defaults = appearance(assets, classes, Some(class));
        let (package, export) = assets.object(class);
        let mut properties = class_properties(package, export)?;
        let mut refs = [0; 11];
        let mut audio = [0; 2];
        let mut count = refs.len();
        while let Some(property) = properties.next_tag()? {
            let mut value = property.value;
            match property.name {
                "Fragments" if property.array_index < refs.len() => {
                    refs[property.array_index] = value.compact()?
                }
                "numFragmentTypes" => count = (value.u32()? as usize).min(refs.len()),
                "ImpactSound" => audio[0] = value.compact()?,
                "MiscSound" => audio[1] = value.compact()?,
                _ => {}
            }
        }
        let impacts = audio.map(|reference| {
            let object = assets.resolve(class.package, reference);
            cached_wave(assets, waves, object)
        });
        let meshes: Vec<_> = refs[..count]
            .iter()
            .filter_map(|&reference| {
                let object = assets.resolve(class.package, reference)?;
                let (package, export) = assets.object(object);
                Some((object, Mesh::read(package, export).ok()?))
            })
            .collect();
        for wall in &mut effects.walls {
            let material = &mut wall.materials[kind];
            if material.count == 0 {
                continue;
            }
            material.impacts = impacts.clone();
            material.collision = [
                defaults.collision_radius.unwrap_or(0.0),
                defaults.collision_height.unwrap_or(0.0),
            ];
            let visual = Appearance {
                skin: assets.resolve(0, material.texture_ref).or(defaults.skin),
                unlit: defaults.unlit || material.unlit,
                ..defaults
            };
            for (object, mesh) in &meshes {
                let Some(frame) = mesh.frame(0) else {
                    continue;
                };
                let vertices = effect_vertices(mesh, frame, 1.0);
                let mut faces = mesh_faces(assets, textures, *object, visual, mesh, &vertices);
                if material.translucent {
                    for face in &mut faces {
                        face.flags |= 4;
                    }
                }
                if !faces.is_empty() {
                    material.shapes.push(faces);
                }
            }
        }
    }
    Ok(())
}

fn effect_vertices(mesh: &Mesh, frame: &[Vec3], scale: f32) -> Vec<Vec3> {
    frame
        .iter()
        .map(|&point| rotate(product(point - mesh.origin, mesh.scale), mesh.rotation) * scale)
        .collect()
}

fn read_player(
    assets: &mut Assets<'_>,
    waves: &mut HashMap<Object, Option<Arc<Wave>>>,
) -> (crate::movement::Profile, crate::movement::PlayerAudio) {
    let class = find_export(assets, "botpack", "TMale2", "Class")
        .or_else(|| find_export(assets, "botpack", "TournamentPlayer", "Class"));
    read_player_class(assets, waves, class)
}

fn read_player_class(
    assets: &mut Assets<'_>,
    waves: &mut HashMap<Object, Option<Arc<Wave>>>,
    mut class: Option<Object>,
) -> (crate::movement::Profile, crate::movement::PlayerAudio) {
    let mut player = crate::movement::Profile::default();
    let mut audio = crate::movement::PlayerAudio::default();
    let mut chain = Vec::new();
    let mut visited = HashSet::new();
    while let Some(object) = class.filter(|id| visited.insert(*id)) {
        chain.push(object);
        let (_, export) = assets.object(object);
        class = assets.resolve(object.package, export.superclass);
    }
    for object in chain.into_iter().rev() {
        let (package, export) = assets.object(object);
        let Ok(mut props) = class_properties(package, export) else {
            continue;
        };
        let mut references = Vec::new();
        while let Ok(Some(prop)) = props.next_tag() {
            let (name, mut value) = (prop.name, prop.value);
            let field = match name {
                "GroundSpeed" => &mut player.ground_speed,
                "WaterSpeed" => &mut player.water_speed,
                "CheatFlyingSpeed" => &mut player.cheat_flying_speed,
                "AccelRate" => &mut player.acceleration,
                "AirControl" => &mut player.air_control,
                "JumpZ" => &mut player.jump_speed,
                "BaseEyeHeight" => &mut player.eye_height,
                "MaxStepHeight" => &mut player.step_height,
                "Bob" => &mut player.bob,
                "Mass" => &mut player.mass,
                "Buoyancy" => &mut player.buoyancy,
                "UnderWaterTime" => &mut player.underwater_time,
                "Footstep1" | "Footstep2" | "Footstep3" | "JumpSound" | "Land" | "WaterStep"
                | "HitSound1" | "HitSound2" | "HitSound3" | "HitSound4" | "Die" | "Die2"
                | "Die3" | "Deaths" | "LandGrunt" => {
                    if let Ok(reference) = value.compact() {
                        references.push((name.to_owned(), prop.array_index, reference));
                    }
                    continue;
                }
                _ => continue,
            };
            if let Ok(value) = value.f32() {
                *field = value.max(0.0);
            }
        }
        for (name, index, reference) in references {
            let wave = assets.resolve(object.package, reference);
            let sound = cached_wave(assets, waves, wave);
            match name.as_str() {
                "Footstep1" => audio.steps[0] = sound,
                "Footstep2" => audio.steps[1] = sound,
                "Footstep3" => audio.steps[2] = sound,
                "JumpSound" => audio.jump = sound,
                "Land" => audio.land = sound,
                "LandGrunt" => audio.land_grunt = sound,
                "WaterStep" => audio.water_step = sound,
                "HitSound1" => audio.pain[0] = sound,
                "HitSound2" => audio.pain[1] = sound,
                "HitSound3" => audio.pain[2] = sound,
                "HitSound4" => audio.pain[3] = sound,
                "Die" => audio.death[0] = sound,
                "Die2" => audio.death[1] = sound,
                "Die3" => audio.death[2] = sound,
                "Deaths" if index < audio.death.len() => audio.death[index] = sound,
                _ => {}
            }
        }
    }
    (player, audio)
}

fn find_export(assets: &Assets<'_>, name: &str, object: &str, class: &str) -> Option<Object> {
    let &package = assets.names.get(name)?;
    let data = &assets.packages[package];
    let export = data.exports.iter().position(|item| {
        data.names[item.name].eq_ignore_ascii_case(object)
            && data
                .object_name(item.class)
                .unwrap_or("Class")
                .eq_ignore_ascii_case(class)
    })?;
    Some(Object { package, export })
}

fn cached_wave(
    assets: &Assets<'_>,
    cache: &mut HashMap<Object, Option<Arc<Wave>>>,
    object: Option<Object>,
) -> Option<Arc<Wave>> {
    let object = object?;
    cache
        .entry(object)
        .or_insert_with(|| {
            let (package, export) = assets.object(object);
            Wave::from_export(package, export).ok().map(Arc::new)
        })
        .clone()
}

fn cached_texture(
    assets: &Assets<'_>,
    textures: &mut HashMap<Object, Option<Arc<Texture>>>,
    id: Object,
) -> Option<Arc<Texture>> {
    textures
        .entry(id)
        .or_insert_with(|| {
            let (package, export) = assets.object(id);
            Texture::read(package, export).ok().map(Arc::new)
        })
        .clone()
}

fn mesh_faces(
    assets: &mut Assets<'_>,
    textures: &mut HashMap<Object, Option<Arc<Texture>>>,
    object: Object,
    visual: Appearance,
    mesh: &Mesh,
    vertices: &[Vec3],
) -> Vec<Face> {
    let (package, export) = assets.object(object);
    let color = material_color(package.name(export.name).ok());
    let mut faces = Vec::new();
    for (index, tri) in mesh.triangles.iter().enumerate() {
        if tri.flags & 1 != 0 {
            continue;
        }
        let [Some(a), Some(b), Some(c)] = tri.vertices.map(|i| vertices.get(i).copied()) else {
            continue;
        };
        let normal = unit((b - a).cross(c - a));
        let ab = b - a;
        let ac = c - a;
        let cross = ac.cross(normal);
        let determinant = ab.dot(cross);
        if determinant.abs() < 0.00001 {
            continue;
        }
        let reference = mesh.textures.get(tri.texture).copied().unwrap_or(0);
        let texture_object = visual
            .multiskins
            .get(tri.texture)
            .copied()
            .flatten()
            .or(visual.skin.filter(|_| tri.texture == 0 || reference == 0))
            .or_else(|| assets.resolve(object.package, reference))
            .or(visual.texture)
            .or_else(|| visual.multiskins.iter().rev().copied().flatten().next());
        let texture = texture_object
            .and_then(|id| cached_texture(assets, textures, id))
            .or_else(|| {
                // Some GOTY decorations have a sole assigned skin in a
                // different slot from the serialized triangle material.
                let mut assigned = mesh
                    .textures
                    .iter()
                    .copied()
                    .filter(|&reference| reference != 0);
                let reference = assigned.next()?;
                if assigned.any(|other| other != reference) {
                    return None;
                }
                assets
                    .resolve(object.package, reference)
                    .and_then(|id| cached_texture(assets, textures, id))
            });
        let (width, height) = texture.as_ref().map_or((256.0, 256.0), |t| t.size());
        let [uv0, uv1, uv2] = tri
            .uv
            .map(|[u, v]| [f32::from(u) * width / 256.0, f32::from(v) * height / 256.0]);
        let d1 = cross * determinant.recip();
        let d2 = normal.cross(ab) * determinant.recip();
        faces.push(Face {
            vertices: vec![a, b, c],
            mesh_triangle: Some(index),
            normal,
            color,
            flags: tri.flags
                | if visual.unlit { 0x0040_0000 } else { 0 }
                | if visual.environment_map { 0x10 } else { 0 },
            texture,
            lightmap: None,
            sky: false,
            origin: a,
            pan: uv0,
            u_axis: d1 * (uv1[0] - uv0[0]) + d2 * (uv2[0] - uv0[0]),
            v_axis: d1 * (uv1[1] - uv0[1]) + d2 * (uv2[1] - uv0[1]),
        });
    }
    faces
}

struct Triangle {
    vertices: [usize; 3],
    uv: [[u8; 2]; 3],
    flags: u32,
    texture: usize,
}

struct Sequence {
    name: String,
    start: usize,
    end: usize,
    rate: f32,
}

struct Mesh {
    frame_vertices: usize,
    sequences: Vec<Sequence>,
    vertices: Vec<Vec3>,
    triangles: Vec<Triangle>,
    textures: Vec<i32>,
    scale: Vec3,
    origin: Vec3,
    rotation: Vec3,
    attachment: Option<[usize; 3]>,
}

impl Mesh {
    fn frame(&self, index: usize) -> Option<&[Vec3]> {
        let start = index.checked_mul(self.frame_vertices)?;
        self.vertices
            .get(start..start.checked_add(self.frame_vertices)?)
    }

    fn sequence(&self, names: &[&str]) -> Option<&Sequence> {
        names.iter().find_map(|name| {
            self.sequences
                .iter()
                .find(|seq| seq.name.eq_ignore_ascii_case(name))
        })
    }
    fn read(package: &Package<'_>, export: &Export) -> io::Result<Self> {
        let kind = package.object_name(export.class);
        if !matches!(kind, Some("Mesh" | "LodMesh")) {
            return Err(invalid("Unsupported mesh class"));
        }
        let mut reader = native_data(package, export)?;
        let modern = package.version > 61;
        let bounds_size = if modern { 41 } else { 37 };
        reader.take(bounds_size)?;
        if modern {
            reader.u32()?;
        }
        let mut vertices = Vec::new();
        for _ in 0..reader.count(4)? {
            let packed = reader.u32()? as i32;
            vertices.push(Vec3(
                ((packed << 21) >> 21) as f32,
                ((packed << 10) >> 21) as f32,
                (packed >> 22) as f32,
            ));
        }
        if modern {
            reader.u32()?;
        }
        let mut triangles = Vec::new();
        for _ in 0..reader.count(20)? {
            let vertices = [
                reader.u16()? as usize,
                reader.u16()? as usize,
                reader.u16()? as usize,
            ];
            let uv = [
                [reader.byte()?, reader.byte()?],
                [reader.byte()?, reader.byte()?],
                [reader.byte()?, reader.byte()?],
            ];
            triangles.push(Triangle {
                vertices,
                uv,
                flags: reader.u32()?,
                texture: reader.u32()? as usize,
            });
        }
        let mut sequences = Vec::new();
        for _ in 0..reader.count(15)? {
            let name = package.name(reader.index()?)?.to_owned();
            reader.compact()?; // Group.
            let start = reader.u32()? as usize;
            let count = reader.u32()? as usize;
            for _ in 0..reader.count(5)? {
                reader.u32()?;
                reader.compact()?;
            }
            let rate = reader.f32()?;
            if count != 0 {
                sequences.push(Sequence {
                    name,
                    start,
                    end: start.saturating_add(count),
                    rate: if rate > 0.0 { rate } else { 30.0 },
                });
            }
        }
        if modern {
            reader.u32()?;
        }
        skip_array(&mut reader, 8)?;
        reader.take(bounds_size)?;
        if modern {
            reader.u32()?;
        }
        skip_array(&mut reader, 4)?;
        let textures = (0..reader.count(1)?)
            .map(|_| reader.compact())
            .collect::<io::Result<Vec<_>>>()?;
        skip_array(&mut reader, 25)?;
        skip_array(&mut reader, if modern { 16 } else { 12 })?;
        let frame_vertices = reader.u32()? as usize;
        reader.take(12)?; // Frame count and mesh flags.
        let scale = Vec3::read(&mut reader)?;
        let origin = Vec3::read(&mut reader)?;
        let rotation = read_rotation(&mut reader)?;
        reader.take(8)?; // Editor cursor.
        if package.version == 65 {
            reader.u32()?;
        }
        if package.version >= 66 {
            skip_array(&mut reader, 4)?;
        }
        let attachment = if kind == Some("LodMesh") {
            let (lod, attachment) = read_lod(&mut reader)?;
            triangles = lod;
            attachment
        } else {
            None
        };
        if frame_vertices == 0 || frame_vertices > vertices.len() {
            return Err(invalid("Incomplete mesh frame"));
        }
        sequences.retain(|seq| seq.end <= vertices.len() / frame_vertices);
        Ok(Self {
            frame_vertices,
            sequences,
            vertices,
            triangles,
            textures,
            scale,
            origin,
            rotation,
            attachment,
        })
    }
}

fn read_lod(reader: &mut Reader<'_>) -> io::Result<(Vec<Triangle>, Option<[usize; 3]>)> {
    skip_array(reader, 2)?; // Collapse points.
    skip_array(reader, 2)?; // Face levels.
    let mut faces = Vec::new();
    for _ in 0..reader.count(8)? {
        let wedges = [
            reader.u16()? as usize,
            reader.u16()? as usize,
            reader.u16()? as usize,
        ];
        faces.push((wedges, reader.u16()? as usize));
    }
    skip_array(reader, 2)?;
    let mut wedges = Vec::new();
    for _ in 0..reader.count(4)? {
        wedges.push((reader.u16()? as usize, [reader.byte()?, reader.byte()?]));
    }
    let mut materials = Vec::new();
    for _ in 0..reader.count(8)? {
        materials.push((reader.u32()?, reader.u32()? as usize));
    }
    let count = reader.count(8)?;
    let attachment = if count > 0 {
        let indices = [
            reader.u16()? as usize,
            reader.u16()? as usize,
            reader.u16()? as usize,
        ];
        reader.take(2 + (count - 1) * 8)?;
        Some(indices)
    } else {
        None
    };
    reader.u32()?; // Model vertex count.
    let special = reader.u32()? as usize;
    let attachment = attachment.filter(|indices| indices.iter().all(|&index| index < special));
    let triangles = faces
        .into_iter()
        .filter_map(|(ids, material)| {
            let [Some(a), Some(b), Some(c)] = ids.map(|id| wedges.get(id).copied()) else {
                return None;
            };
            let (flags, texture) = *materials.get(material)?;
            Some(Triangle {
                vertices: [a.0 + special, b.0 + special, c.0 + special],
                uv: [a.1, b.1, c.1],
                flags,
                texture,
            })
        })
        .collect();
    Ok((triangles, attachment))
}

fn skip_array(reader: &mut Reader<'_>, width: usize) -> io::Result<()> {
    let count = reader.count(width)?;
    reader.take(count * width)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::Map;

    #[test]
    #[ignore = "requires the local GOTY maps and System packages"]
    fn stock_meshes_inherit_their_visuals_and_keep_original_textures() {
        for (name, expected) in [
            ("DM-Deck16][.unr", 69),
            ("DM-Liandri.unr", 47),
            ("CTF-Face.unr", 77),
        ] {
            let path = Path::new("local/goty/Maps").join(name);
            let data = fs::read(&path).unwrap();
            let package = Package::read(&data).unwrap();
            let map = Map::load(&package, Some(&path)).unwrap();
            assert_eq!(map.props.len(), expected, "{name}");
            assert!(
                map.props
                    .iter()
                    .all(|prop| prop.radius.is_finite() && prop.radius > 0.0),
                "{name}"
            );
            assert!(
                map.props
                    .iter()
                    .filter(|prop| prop.faces.iter().any(|face| face.texture.is_some()))
                    .count()
                    > expected * 3 / 4,
                "{name}"
            );
        }
    }
}
