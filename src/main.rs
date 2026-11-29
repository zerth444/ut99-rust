mod assault;
mod collision;
#[cfg(windows)]
mod frontend;
mod game;
#[cfg(windows)]
mod hud;
mod hud_art;
mod light;
mod map;
mod movement;
mod mover;
mod music;
mod package;
#[cfg(windows)]
mod present;
mod props;
mod render;
mod script;
#[cfg(windows)]
mod settings;
mod sound;
mod teleport;
mod texture;
#[cfg(windows)]
mod window;

use std::{env, fs, io, path::Path, process::ExitCode};

use map::Map;
use package::Package;

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args_os().skip(1).peekable();
    #[cfg(windows)]
    let no_sound = args.next_if(|arg| arg == "--nosound").is_some();
    #[cfg(windows)]
    if args.peek().is_none() {
        let maps = env::current_exe()?.with_file_name("Maps");
        let preferred = maps.join("DM-Deck16][.unr");
        let map_path = if preferred.is_file() {
            Some(preferred)
        } else {
            fs::read_dir(&maps)
                .into_iter()
                .flatten()
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .filter(|path| {
                    path.is_file()
                        && path
                            .file_name()
                            .and_then(|name| name.to_str())
                            .is_some_and(|name| {
                                let name = name.to_ascii_lowercase();
                                name.starts_with("dm-") && name.ends_with(".unr")
                            })
                })
                .min()
        };
        let path = map_path.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "Place the executable in the UT GOTY directory beside Maps.",
            )
        })?;
        let bytes = fs::read(&path)?;
        let mut map = Map::load(&Package::read(&bytes)?, Some(&path))?;
        let start = 6.min(map.starts.len().saturating_sub(1));
        window::show(&mut map, start, "UT99 Rust", no_sound, &path, true, None)?;
        return Ok(());
    }
    let Some(command) = args.next() else {
        print_usage();
        return Ok(());
    };
    if command == "--help" || command == "-h" {
        print_usage();
        return Ok(());
    }
    if !matches!(
        command.to_str(),
        Some(
            "inspect"
                | "map-info"
                | "view"
                | "play"
                | "deathmatch"
                | "capture"
                | "capture-practice"
        )
    ) {
        return Err(io::Error::other("Unknown command. Run with --help.").into());
    }
    let path = args
        .next()
        .ok_or_else(|| io::Error::other("Missing UE1 package path"))?;
    let output = if command == "capture" || command == "capture-practice" {
        Some(
            args.next()
                .ok_or_else(|| io::Error::other("Missing output BMP path"))?,
        )
    } else {
        None
    };
    let start = if command == "view"
        || command == "play"
        || command == "deathmatch"
        || command == "capture"
        || command == "capture-practice"
    {
        args.next()
            .map(|value| {
                value
                    .to_str()
                    .and_then(|value| value.parse::<usize>().ok())
                    .and_then(|index| index.checked_sub(1))
                    .ok_or_else(|| io::Error::other("Player start must be a positive integer"))
            })
            .transpose()?
            .unwrap_or(0)
    } else {
        0
    };
    let rules = if command == "deathmatch" {
        let mut option = |label: &str, default: u16, max: u16| -> io::Result<u16> {
            args.next()
                .map(|value| {
                    value
                        .to_str()
                        .and_then(|value| value.parse::<u16>().ok())
                        .filter(|value| (1..=max).contains(value))
                        .ok_or_else(|| {
                            io::Error::other(format!("{label} must be between 1 and {max}"))
                        })
                })
                .transpose()
                .map(|value| value.unwrap_or(default))
        };
        let defaults = game::deathmatch::Rules::default();
        let mut rules = game::deathmatch::Rules {
            mode: defaults.mode,
            bots: usize::from(option("Bot count", defaults.bots as u16, 8)?),
            frag_limit: option("Frag limit", defaults.frag_limit as u16, 100)? as i16,
            seconds: option("Time limit in seconds", defaults.seconds, 3600)?,
            difficulty: game::deathmatch::Difficulty::from_level(u32::from(option(
                "Bot difficulty",
                defaults.difficulty as u16,
                3,
            )?)),
        };
        rules.mode = match args.next().as_deref().and_then(|value| value.to_str()) {
            None | Some("dm") => game::deathmatch::Mode::Deathmatch,
            Some("tdm") => game::deathmatch::Mode::TeamDeathmatch,
            Some("ctf") => game::deathmatch::Mode::CaptureTheFlag,
            Some("dom") => game::deathmatch::Mode::Domination,
            Some("lms") => game::deathmatch::Mode::LastManStanding,
            Some("as") => game::deathmatch::Mode::Assault,
            _ => return Err(io::Error::other("Mode must be dm, tdm, ctf, dom, lms, or as").into()),
        };
        Some(rules)
    } else {
        None
    };
    if args.next().is_some() {
        return Err(io::Error::other("Unexpected argument").into());
    }
    let path = Path::new(&path);
    let bytes = fs::read(path)
        .map_err(|error| io::Error::new(error.kind(), format!("{}: {error}", path.display())))?;
    let package = Package::read(&bytes)?;
    println!(
        "{} — UE1 package v{} (licensee {})",
        path.display(),
        package.version,
        package.licensee_version
    );
    println!(
        "{} names, {} imports, {} exports",
        package.names.len(),
        package.imports.len(),
        package.exports.len()
    );
    for import in &package.imports {
        if import.outer == 0 && package.name(import.class)? == "Package" {
            println!("  package {}", package.name(import.name)?);
        }
    }
    if command != "inspect" {
        let mut map = Map::load(&package, Some(path))?;
        if let Some(rules) = rules
            && !map.supports_mode(rules.mode)
        {
            return Err(io::Error::other(format!(
                "Map does not contain the objectives for {}",
                rules.mode.label()
            ))
            .into());
        }
        if command == "map-info" {
            println!("{} usable authored navigation links", map.reach_links.len());
            if let Some(data) = &map.assault {
                println!(
                    "{} Assault objectives, {} triggers, {} relays, {} seconds",
                    data.forts.len(),
                    data.triggers.len(),
                    data.relays.len(),
                    data.seconds
                );
            }
            println!(
                "{} flag bases, {} control points",
                map.flag_bases.iter().flatten().count(),
                map.control_points.len()
            );
            println!(
                "{} teleporter links, {} visible portal actors",
                crate::teleport::link_count(&map.teleporters),
                crate::teleport::visuals(&map.teleporters).count()
            );
            println!(
                "{} untextured BSP faces, {} untextured mesh faces",
                map.faces
                    .iter()
                    .filter(|face| face.texture.is_none())
                    .count(),
                map.props
                    .iter()
                    .flat_map(|prop| &prop.faces)
                    .filter(|face| face.texture.is_none())
                    .count()
            );
            let mut gravity = map
                .collision
                .regions
                .zones
                .iter()
                .map(|zone| zone.gravity.2)
                .chain([map.collision.regions.level.gravity.2])
                .collect::<Vec<_>>();
            gravity.sort_by(f32::total_cmp);
            gravity.dedup();
            println!("Zone gravity Z {gravity:?}");
            for (name, faces) in &map.missing_bsp_materials {
                println!("Unresolved material {name} ({faces} faces)");
            }
            for (name, faces) in &map.missing_mesh_materials {
                println!("Unresolved mesh material {name} ({faces} faces)");
            }
            println!(
                "Music {}",
                map.music
                    .as_ref()
                    .map_or("(none)", |track| track.name.as_str())
            );
        }
        println!(
            "{} visible BSP faces, {} player starts, {} moving brushes",
            map.faces.len(),
            map.starts.len(),
            map.movers.len()
        );
        if command != "map-info" {
            println!(
                "{} faces use original textures",
                map.faces
                    .iter()
                    .filter(|face| face.texture.is_some())
                    .count()
            );
        }
        if command != "map-info" {
            println!(
                "{} ambient emitters, {} lit faces",
                map.ambient.len(),
                map.faces
                    .iter()
                    .filter(|face| face.lightmap.is_some())
                    .count()
            );
        }
        if command != "map-info" {
            println!(
                "{} original mesh actors, {} teleporter links",
                map.props.len(),
                crate::teleport::link_count(&map.teleporters)
            );
        }
        let spawn = *map.starts.get(start).ok_or_else(|| {
            io::Error::other(format!(
                "Player start must be between 1 and {}",
                map.starts.len()
            ))
        })?;
        if let Some(output) = output {
            let mut frame = render::Frame::new();
            let mut camera = render::Camera::from_start(spawn);
            if command == "capture-practice" {
                let walker = collision::Walker::spawn(&map.collision, spawn.position);
                camera.position = walker.steady_eye(map.collision.profile);
                let mut practice = game::Practice::new(&map);
                practice.update(
                    &mut map,
                    &camera,
                    1.0,
                    game::Input {
                        primary: false,
                        alternate: false,
                        slot: None,
                        cycle: 0,
                    },
                    false,
                    None,
                );
                frame.draw_practice(&map, &camera, 0.0, &practice);
            } else {
                frame.draw(&map, &camera, 0.0);
            }
            frame.save_bmp(Path::new(&output))?;
        } else if command == "view" || command == "play" || command == "deathmatch" {
            #[cfg(windows)]
            window::show(
                &mut map,
                start,
                "UT99 Rust",
                no_sound,
                path,
                command == "play",
                rules,
            )?;
            #[cfg(not(windows))]
            return Err(io::Error::other("Interactive view currently requires Windows").into());
        }
    }
    Ok(())
}

fn print_usage() {
    println!("ut99-rust inspect <package>");
    println!("ut99-rust map-info <map.unr>");
    println!("ut99-rust [--nosound] view <map.unr> [player-start]");
    println!("ut99-rust [--nosound] play <map.unr> [player-start]");
    println!(
        "ut99-rust [--nosound] deathmatch <map.unr> [player-start] [bots] [goal] [seconds] [difficulty: 1-3] [dm|tdm|ctf|dom|lms|as]"
    );
    println!("ut99-rust capture <map.unr> <output.bmp> [player-start]");
    println!("ut99-rust capture-practice <map.unr> <output.bmp> [player-start]");
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("ut99-rust: {error}");
            ExitCode::FAILURE
        }
    }
}
