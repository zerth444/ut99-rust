use std::io;
use std::path::Path;
use std::ptr::null_mut;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Input::{
    GetRawInputData, MOUSE_MOVE_ABSOLUTE, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RID_INPUT,
    RIM_TYPEMOUSE, RegisterRawInputDevices,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::collision::{MotionEvents, Walker};
use crate::frontend::{Action, Frontend, Menu, MenuSession};
use crate::game::{Input, Practice, deathmatch};
use crate::hud::Hud;
use crate::map::{Map, Vec3};
use crate::present::Presenter;
use crate::render::{Camera, Frame};
use crate::settings::{RESOLUTIONS, Settings};
use crate::sound::device::Audio;

mod console;

pub fn show(
    map: &mut Map,
    start: usize,
    title: &str,
    obs: bool,
    no_sound: bool,
    path: &Path,
    startup: bool,
    match_rules: Option<deathmatch::Rules>,
) -> io::Result<()> {
    let settings_path = path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("../UT99-Rust.ini");
    let mut settings = Settings::load(&settings_path)?;
    let mut frontend =
        (startup || match_rules.is_some()).then(|| Frontend::load(path, startup && settings.intro));
    let class: Vec<u16> = "Ut99RustViewer\0".encode_utf16().collect();
    let title: Vec<u16> = title.encode_utf16().chain([0]).collect();

    // The HWND, its device contexts and the message pump all live on this thread.
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let instance = GetModuleHandleW(std::ptr::null());
        let window_class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: class.as_ptr(),
            ..Default::default()
        };
        if RegisterClassW(&window_class) == 0 {
            return Err(io::Error::last_os_error());
        }
        let window = CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1120,
            680,
            null_mut(),
            null_mut(),
            instance,
            std::ptr::null(),
        );
        if window.is_null() {
            return Err(io::Error::last_os_error());
        }
        message_loop(
            window,
            map,
            start,
            obs,
            no_sound,
            frontend.as_mut(),
            &mut settings,
            &settings_path,
            match_rules,
            startup,
        )
    }
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match message {
            WM_DESTROY => {
                PostQuitMessage(0);
                0
            }
            WM_ERASEBKGND => 1,
            WM_DPICHANGED
                if GetWindowLongW(window, GWL_STYLE) as u32 & WS_OVERLAPPEDWINDOW != 0 =>
            {
                let rect = &*(lparam as *const RECT);
                SetWindowPos(
                    window,
                    null_mut(),
                    rect.left,
                    rect.top,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                0
            }
            _ => DefWindowProcW(window, message, wparam, lparam),
        }
    }
}

unsafe fn message_loop(
    window: HWND,
    map: &mut Map,
    mut start: usize,
    obs: bool,
    no_sound: bool,
    mut frontend: Option<&mut Frontend>,
    settings: &mut Settings,
    settings_path: &Path,
    match_rules: Option<deathmatch::Rules>,
    startup: bool,
) -> io::Result<()> {
    let mut frame = Frame::hardware(map);
    let hud = Hud::new();
    let mut game = Practice::new(map);
    if match_rules.is_none() {
        start = map.clear_player_start(start);
    }
    let mut mouse = Mouse::new(window);
    let mut music_muted = false;
    let mut primary = false;
    let mut alternate = false;
    let mut slot = None;
    let mut cycle = 0;
    let mut camera = Camera::from_start(map.starts[start]);
    let mut walker = Walker::spawn(&map.collision, map.starts[start].position);
    if !startup && match_rules.is_none() {
        game.record_spawn(walker.position, camera.yaw);
    }
    let mut fly = false;
    let mut muted = false;
    let mut audio = if no_sound {
        None
    } else {
        Audio::open(if startup { None } else { map.music.as_ref() })
    };
    let mut jump = false;
    let mut occupied_portal = None;
    let mut last_direction = None;
    let mut dodge = None;
    let kill_z = map
        .starts
        .iter()
        .map(|start| start.position.2)
        .fold(f32::INFINITY, f32::min)
        - 4096.0;
    let mut presenter = None;
    let mut windowed = None;
    let mut pilot_view = None;
    let mut practice_arena = None;
    let mut ladder_stage = None;
    let mut deathmatch =
        match_rules.map(|rules| deathmatch::Match::new(map, start, rules).with_preview(map));
    let mut obs_announced = false;
    set_window_size(window, settings.resolution);
    if obs || settings.fullscreen {
        toggle_borderless(window, &mut windowed);
    }
    unsafe {
        ShowWindow(window, SW_SHOW);
    }
    if startup && let Some(frontend) = frontend.as_deref_mut() {
        match run_frontend(
            window,
            map,
            frontend,
            &hud,
            &mut presenter,
            &mut audio,
            settings,
            settings_path,
            &mut windowed,
            obs,
            MenuSession::Main,
        )? {
            action @ (Action::StartMatch(..) | Action::StartLadder(..)) => {
                if let Some(arena) = frontend.pending_arena.take() {
                    practice_arena = Some((std::mem::replace(map, arena), start));
                    start = 6.min(map.starts.len() - 1);
                    frame = Frame::hardware(map);
                }
                ladder_stage = action.ladder_stage();
                deathmatch = Some(frontend.prepare_match(map, start, action, settings));
            }
            Action::Quit => return Ok(()),
            _ => {}
        }
        if let Some(audio) = &mut audio {
            audio.set_track(map.music.as_ref());
        }
        if unsafe { GetForegroundWindow() == window } {
            mouse.capture();
        }
    }
    let started = Instant::now();
    let mut tick = started;
    let mut stats = FrameStats::new(started);
    let mut restart_match = false;
    let mut briefing_page: Option<usize> = None;
    let mut match_clock = deathmatch::Timestep::default();
    let mut advance_ladder = false;
    let mut ladder_error = false;
    let mut training_bindings = None;
    let mut scoreboard_held = false;
    let mut console = console::Console::default();

    unsafe {
        loop {
            let mut raw = (0i32, 0i32);
            let mut message = MSG::default();
            while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                if message.message == WM_QUIT {
                    return Ok(());
                }
                if message.hwnd == window {
                    if message.message == WM_KEYDOWN && message.wParam as u16 == VK_OEM_3 {
                        if message.lParam & (1 << 30) == 0 {
                            console.open = !console.open;
                            scoreboard_held = false;
                            primary = false;
                            alternate = false;
                            slot = None;
                            cycle = 0;
                            jump = false;
                            dodge = None;
                            last_direction = None;
                            raw = (0, 0);
                            match_clock.clear();
                        }
                        continue;
                    }
                    if console.open {
                        match message.message {
                            WM_CHAR => {
                                console.character(message.wParam);
                                continue;
                            }
                            WM_KEYDOWN => {
                                match message.wParam as u16 {
                                    VK_ESCAPE => console.open = false,
                                    VK_UP => console.recall(),
                                    VK_RETURN if message.lParam & (1 << 30) == 0 => {
                                        console.submit(|line| {
                                            if let Some(game) = &mut deathmatch {
                                                let (answer, events) =
                                                    game.cheat_command(map, line);
                                                if let Some(audio) = &mut audio {
                                                    audio.play_events(events);
                                                }
                                                answer
                                            } else {
                                                let answer = game.cheat_command(map, &walker, line);
                                                if game.cheat_flying() {
                                                    fly = false;
                                                }
                                                answer
                                            }
                                        });
                                    }
                                    _ => {
                                        TranslateMessage(&message);
                                    }
                                }
                                continue;
                            }
                            WM_KEYUP | WM_INPUT | WM_LBUTTONDOWN | WM_RBUTTONDOWN
                            | WM_MBUTTONDOWN | WM_XBUTTONDOWN | WM_MOUSEWHEEL => {
                                DispatchMessageW(&message);
                                continue;
                            }
                            _ => {}
                        }
                    }
                }
                if deathmatch.is_some() && message.hwnd == window {
                    if mouse.captured
                        && let Some(button) = mouse_button(&message, false)
                    {
                        primary |= button == settings.bindings[6];
                        alternate |= button == settings.bindings[7];
                    }
                    match message.message {
                        WM_KILLFOCUS => {
                            scoreboard_held = false;
                            mouse.release();
                        }
                        WM_SIZE if message.wParam == SIZE_MINIMIZED as usize => {
                            scoreboard_held = false;
                            mouse.release();
                        }
                        WM_KEYUP if message.wParam as u16 == VK_TAB => scoreboard_held = false,
                        WM_SIZE | WM_MOVE if mouse.captured => mouse.clip(),
                        WM_INPUT if mouse.captured => {
                            if let Some((x, y)) = raw_motion(message.lParam) {
                                raw.0 = raw.0.saturating_add(x);
                                raw.1 = raw.1.saturating_add(y);
                            }
                        }
                        WM_LBUTTONDOWN if !mouse.captured => mouse.capture(),
                        WM_MOUSEWHEEL if mouse.captured => {
                            cycle = if (message.wParam >> 16) as i16 > 0 {
                                -1
                            } else {
                                1
                            };
                        }
                        WM_KEYDOWN if message.lParam & (1 << 30) == 0 => {
                            let pressed = message.wParam as u16;
                            scoreboard_held |= pressed == VK_TAB;
                            primary |= pressed == settings.bindings[6];
                            alternate |= pressed == settings.bindings[7];
                            let pages = deathmatch
                                .as_ref()
                                .filter(|game| game.mode() == deathmatch::Mode::Assault)
                                .and_then(|_| map.assault.as_ref())
                                .map_or(0, |data| data.briefing.len());
                            match pressed {
                                VK_F3 if pages > 0 => {
                                    match_clock.clear();
                                    briefing_page = if briefing_page.is_some() {
                                        None
                                    } else {
                                        Some(0)
                                    };
                                }
                                VK_LEFT | VK_RIGHT if pages > 0 && briefing_page.is_some() => {
                                    let index = briefing_page.unwrap();
                                    let step = if pressed == VK_LEFT { pages - 1 } else { 1 };
                                    briefing_page = Some((index + step) % pages);
                                }
                                VK_ESCAPE | VK_RETURN if briefing_page.is_some() => {
                                    briefing_page = None
                                }
                                VK_RETURN => {
                                    let next = ladder_stage.zip(frontend.as_deref()).is_some_and(
                                        |((mode, stage), menu)| {
                                            deathmatch.as_ref().is_some_and(|game| {
                                                menu.next_ladder_stage(mode, stage, game).is_some()
                                            })
                                        },
                                    );
                                    advance_ladder |= next;
                                    restart_match |= !next;
                                }
                                VK_ESCAPE if let Some(frontend) = frontend.as_deref_mut() => {
                                    briefing_page = None;
                                    scoreboard_held = false;
                                    mouse.release();
                                    let action = run_frontend(
                                        window,
                                        map,
                                        frontend,
                                        &hud,
                                        &mut presenter,
                                        &mut audio,
                                        settings,
                                        settings_path,
                                        &mut windowed,
                                        obs,
                                        MenuSession::Match,
                                    )?;
                                    if action == Action::Quit {
                                        return Ok(());
                                    }
                                    if action == Action::LeaveMatch {
                                        training_bindings = None;
                                        ladder_stage = None;
                                        advance_ladder = false;
                                        ladder_error = false;
                                        if let Some(game) = deathmatch.take() {
                                            game.restore_map(map);
                                        }
                                        if let Some((arena, previous_start)) = practice_arena.take()
                                        {
                                            *map = arena;
                                            start = previous_start;
                                        }
                                        let action = run_frontend(
                                            window,
                                            map,
                                            frontend,
                                            &hud,
                                            &mut presenter,
                                            &mut audio,
                                            settings,
                                            settings_path,
                                            &mut windowed,
                                            obs,
                                            MenuSession::Main,
                                        )?;
                                        match action {
                                            Action::Quit => return Ok(()),
                                            action @ (Action::StartMatch(..)
                                            | Action::StartLadder(..)) => {
                                                if let Some(arena) = frontend.pending_arena.take() {
                                                    practice_arena = Some((
                                                        std::mem::replace(map, arena),
                                                        start,
                                                    ));
                                                    start = 6.min(map.starts.len() - 1);
                                                }
                                                ladder_stage = action.ladder_stage();
                                                deathmatch =
                                                    Some(frontend.prepare_match(
                                                        map, start, action, settings,
                                                    ));
                                            }
                                            _ => {
                                                game = Practice::new(map);
                                                walker = Walker::spawn(
                                                    &map.collision,
                                                    map.starts[start].position,
                                                );
                                                camera = Camera::from_start(map.starts[start]);
                                                game.record_spawn(walker.position, camera.yaw);
                                                fly = false;
                                                occupied_portal = None;
                                                pilot_view = None;
                                            }
                                        }
                                        if let Some(audio) = &mut audio {
                                            audio.set_track(map.music.as_ref());
                                        }
                                    }
                                    frame = Frame::hardware(map);
                                    tick = Instant::now();
                                    raw = (0, 0);
                                    primary = false;
                                    alternate = false;
                                    slot = None;
                                    cycle = 0;
                                    jump = false;
                                    dodge = None;
                                    last_direction = None;
                                    restart_match = false;
                                    match_clock.clear();
                                    stats = FrameStats::new(tick);
                                    if GetForegroundWindow() == window {
                                        mouse.capture();
                                    }
                                }
                                VK_ESCAPE if mouse.captured => mouse.release(),
                                VK_ESCAPE => {
                                    DestroyWindow(window);
                                    return Ok(());
                                }
                                VK_F11 => {
                                    toggle_borderless(window, &mut windowed);
                                    settings.fullscreen = windowed.is_some();
                                    save_settings(settings, settings_path);
                                }
                                VK_F3 => {
                                    settings.show_fps = !settings.show_fps;
                                    save_settings(settings, settings_path);
                                }
                                key if key == settings.bindings[4] => jump = true,
                                key if settings.dodging
                                    && settings.bindings[..4].contains(&key) =>
                                {
                                    if direction_tapped(&mut last_direction, key) {
                                        dodge = Some(key);
                                    }
                                }
                                key if key == u16::from(b'M')
                                    && !settings.bindings.contains(&key) =>
                                {
                                    muted = !muted
                                }
                                key if key == u16::from(b'N')
                                    && !settings.bindings.contains(&key) =>
                                {
                                    music_muted = !music_muted
                                }
                                key if (u16::from(b'0')..=u16::from(b'9')).contains(&key) => {
                                    slot = Some((key - u16::from(b'0')) as u8);
                                }
                                _ => {}
                            }
                        }
                        _ => {}
                    }
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                    continue;
                }
                if message.hwnd == window {
                    let can_fire = mouse.captured || game.death.is_some();
                    match message.message {
                        WM_KILLFOCUS => mouse.release(),
                        WM_SIZE if message.wParam == SIZE_MINIMIZED as usize => mouse.release(),
                        WM_SIZE | WM_MOVE if mouse.captured => mouse.clip(),
                        WM_INPUT if mouse.captured => {
                            if let Some((x, y)) = raw_motion(message.lParam) {
                                raw.0 = raw.0.saturating_add(x);
                                raw.1 = raw.1.saturating_add(y);
                            }
                        }
                        WM_LBUTTONDOWN if !mouse.captured && game.death.is_none() => {
                            mouse.capture()
                        }
                        WM_MOUSEWHEEL if mouse.captured => {
                            cycle = if (message.wParam >> 16) as i16 > 0 {
                                -1
                            } else {
                                1
                            }
                        }
                        _ => {}
                    }
                    if can_fire && let Some(key) = mouse_button(&message, false) {
                        primary |= key == settings.bindings[6];
                        alternate |= key == settings.bindings[7];
                    }
                }
                if message.hwnd == window
                    && message.message == WM_KEYDOWN
                    && message.lParam & (1 << 30) == 0
                {
                    let key = message.wParam as u16;
                    primary |= key == settings.bindings[6];
                    alternate |= key == settings.bindings[7];
                    match key {
                        VK_ESCAPE if let Some(frontend) = frontend.as_deref_mut() => {
                            mouse.release();
                            let action = run_frontend(
                                window,
                                map,
                                frontend,
                                &hud,
                                &mut presenter,
                                &mut audio,
                                settings,
                                settings_path,
                                &mut windowed,
                                obs,
                                MenuSession::Practice,
                            )?;
                            if action == Action::Quit {
                                return Ok(());
                            }
                            if action == Action::LeaveMatch {
                                match run_frontend(
                                    window,
                                    map,
                                    frontend,
                                    &hud,
                                    &mut presenter,
                                    &mut audio,
                                    settings,
                                    settings_path,
                                    &mut windowed,
                                    obs,
                                    MenuSession::Main,
                                )? {
                                    Action::Quit => return Ok(()),
                                    action @ (Action::StartMatch(..) | Action::StartLadder(..)) => {
                                        if let Some(arena) = frontend.pending_arena.take() {
                                            practice_arena =
                                                Some((std::mem::replace(map, arena), start));
                                            start = 6.min(map.starts.len() - 1);
                                        }
                                        ladder_stage = action.ladder_stage();
                                        deathmatch = Some(
                                            frontend.prepare_match(map, start, action, settings),
                                        );
                                        match_clock.clear();
                                    }
                                    _ => {
                                        game = Practice::new(map);
                                        walker = Walker::spawn(
                                            &map.collision,
                                            map.starts[start].position,
                                        );
                                        camera = Camera::from_start(map.starts[start]);
                                        game.record_spawn(walker.position, camera.yaw);
                                        fly = false;
                                        occupied_portal = None;
                                        pilot_view = None;
                                    }
                                }
                                if let Some(audio) = &mut audio {
                                    audio.set_track(map.music.as_ref());
                                }
                            }
                            frame = Frame::hardware(map);
                            tick = Instant::now();
                            stats = FrameStats::new(tick);
                            primary = false;
                            alternate = false;
                            jump = false;
                            dodge = None;
                            raw = (0, 0);
                            if GetForegroundWindow() == window {
                                mouse.capture();
                            }
                        }
                        VK_ESCAPE if mouse.captured => mouse.release(),
                        VK_ESCAPE => {
                            DestroyWindow(window);
                            return Ok(());
                        }
                        VK_TAB if game.death.is_none() => {
                            start = map.clear_player_start((start + 1) % map.starts.len());
                            occupied_portal = None;
                            camera = Camera::from_start(map.starts[start]);
                            walker = Walker::spawn(&map.collision, map.starts[start].position);
                        }
                        key if key == u16::from(b'R') && !settings.bindings.contains(&key) => {
                            game.reset_player(&map.arsenal);
                            occupied_portal = None;
                            camera = Camera::from_start(map.starts[start]);
                            walker = Walker::spawn(&map.collision, map.starts[start].position);
                            game.record_spawn(walker.position, camera.yaw);
                        }
                        key if key == settings.bindings[4] => jump = true,
                        key if settings.dodging && settings.bindings[..4].contains(&key) => {
                            if direction_tapped(&mut last_direction, key) {
                                dodge = Some(key);
                            }
                        }
                        VK_LEFT => camera.yaw -= 0.06,
                        VK_RIGHT => camera.yaw += 0.06,
                        VK_UP => camera.pitch += 0.05,
                        VK_DOWN => camera.pitch -= 0.05,
                        key if key == u16::from(b'F') && !settings.bindings.contains(&key) => {
                            primary = true
                        }
                        key if key == u16::from(b'N') && !settings.bindings.contains(&key) => {
                            music_muted = !music_muted
                        }
                        key if (u16::from(b'0')..=u16::from(b'9')).contains(&key) => {
                            slot = Some((key - u16::from(b'0')) as u8)
                        }
                        key if key == u16::from(b'M') && !settings.bindings.contains(&key) => {
                            muted = !muted
                        }
                        VK_F3 => {
                            settings.show_fps = !settings.show_fps;
                            save_settings(settings, settings_path);
                        }
                        VK_F8 if game.death.is_none() && game.ordnance.guided_view().is_none() => {
                            game.place_training_target(map, &camera);
                        }
                        VK_F11 => {
                            toggle_borderless(window, &mut windowed);
                            settings.fullscreen = windowed.is_some();
                            save_settings(settings, settings_path);
                        }
                        VK_F2 if game.death.is_none() && !game.cheat_flying() => {
                            fly = !fly;
                            if !fly {
                                occupied_portal = None;
                                camera = Camera::from_start(map.starts[start]);
                                walker = Walker::spawn(&map.collision, map.starts[start].position);
                            }
                        }
                        _ => {}
                    }
                }
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }

            if std::mem::take(&mut advance_ladder)
                && let Some(((mode, stage), frontend)) = ladder_stage.zip(frontend.as_deref())
            {
                let next = stage + 1;
                match frontend.load_ladder(mode, next) {
                    Ok(arena) => {
                        *map = arena;
                        start = 6.min(map.starts.len() - 1);
                        deathmatch = Some(frontend.prepare_match(
                            map,
                            start,
                            Action::StartLadder(mode, next),
                            settings,
                        ));
                        ladder_stage = Some((mode, next));
                        ladder_error = false;
                        training_bindings = None;
                        frame = Frame::hardware(map);
                        if let Some(audio) = &mut audio {
                            audio.keep_bio_charges(|_| false);
                            audio.set_weapon_loop(None);
                            audio.set_world_loops(std::iter::empty());
                            audio.set_track(map.music.as_ref());
                        }
                        if GetForegroundWindow() == window {
                            mouse.capture();
                        }
                        tick = Instant::now();
                        stats = FrameStats::new(tick);
                        match_clock.clear();
                        raw = (0, 0);
                        primary = false;
                        alternate = false;
                        slot = None;
                        cycle = 0;
                        jump = false;
                        dodge = None;
                        last_direction = None;
                        restart_match = false;
                        briefing_page = None;
                    }
                    Err(error) => {
                        eprintln!("Loading next tournament map: {error}");
                        ladder_error = true;
                    }
                }
            }

            let now = Instant::now();
            let frame_dt = (now - tick).as_secs_f64();
            let input_dt = (frame_dt as f32).min(0.06);
            let dt = input_dt * settings.game_speed as f32 / 100.0;
            tick = now;
            if let Some(game) = &mut deathmatch {
                let active = GetForegroundWindow() == window && IsIconic(window) == 0;
                let [forward, back, left, right, jump_key, walk, fire, alt_fire] =
                    settings.bindings;
                let restart = std::mem::take(&mut restart_match);
                let shoot = std::mem::take(&mut primary);
                let secondary = std::mem::take(&mut alternate);
                let weapon_slot = slot.take();
                let weapon_cycle = std::mem::take(&mut cycle);
                let jump_pressed = std::mem::take(&mut jump);
                let dodge_key = dodge.take();
                if active {
                    if game.training_deathmatch() && training_bindings != Some(settings.bindings) {
                        game.set_training_keys(crate::frontend::training_keys(settings));
                        training_bindings = Some(settings.bindings);
                    }
                    let (dx, dy) = if mouse.captured {
                        mouse.motion(raw)
                    } else {
                        (0, 0)
                    };
                    let fov = game.fighters[0].field_of_view(settings.field_of_view as f32);
                    let sensitivity = settings.mouse_radians_per_count(fov);
                    let pitch_sign = if settings.invert_mouse { 1.0 } else { -1.0 };
                    let command = deathmatch::Command {
                        movement: [axis(forward, back), axis(right, left)],
                        walk: key(walk),
                        dodge: dodge_key.map(|key| {
                            if key == forward {
                                [1.0, 0.0]
                            } else if key == back {
                                [-1.0, 0.0]
                            } else if key == left {
                                [0.0, -1.0]
                            } else {
                                [0.0, 1.0]
                            }
                        }),
                        jump: key(jump_key),
                        descend: key(VK_CONTROL),
                        primary: (mouse.captured || fire > 6) && key(fire),
                        alternate: (mouse.captured || alt_fire > 6) && key(alt_fire),
                        restart,
                        slot: weapon_slot,
                        cycle: weapon_cycle,
                        look: [
                            dx as f32 * sensitivity + axis(VK_RIGHT, VK_LEFT) * input_dt * 2.2,
                            dy as f32 * sensitivity * pitch_sign
                                + axis(VK_UP, VK_DOWN) * input_dt * 1.8,
                        ],
                        ..deathmatch::Command::default()
                    };
                    let controls = !console.open
                        && briefing_page.is_none()
                        && (game.finished || game.assault_end_camera(map).is_none());
                    let events = match_clock.advance_at_speed(
                        game,
                        map,
                        if controls {
                            command
                        } else {
                            deathmatch::Command::default()
                        },
                        [controls && shoot, controls && secondary],
                        controls && jump_pressed,
                        frame_dt,
                        f64::from(settings.game_speed) / 100.0,
                    );
                    if let Some(audio) = &mut audio {
                        audio.play_events(events);
                    }
                } else {
                    match_clock.clear();
                    last_direction = None;
                }
                let won_ladder = ladder_stage.filter(|_| game.player_won_rated_match());
                if let Some((mode, stage)) = won_ladder
                    && settings.record_ladder_win(mode, stage)
                {
                    save_settings(settings, settings_path);
                }
                let blend = if active && mouse.captured && !game.finished {
                    match_clock.body_blend()
                } else {
                    1.0
                };
                let view = game.render_view(map, blend);
                if let Some(audio) = &mut audio {
                    audio.keep_bio_charges(|owner| game.bio_charging(owner));
                    audio.set_weapon_loop(game.weapon_loop(map));
                    audio.set_world_loops(game.world_loops(map));
                    audio.set_volume(settings.effects_volume, settings.music_volume);
                    audio.update(
                        &map.ambient,
                        view.position,
                        view.right(),
                        !active || muted,
                        music_muted,
                    );
                }
                let mut client = RECT::default();
                if IsIconic(window) == 0
                    && GetClientRect(window, &mut client) != 0
                    && client.right > 0
                    && client.bottom > 0
                {
                    let size = (client.right as u32, client.bottom as u32);
                    let presenter = match &mut presenter {
                        Some(presenter) => presenter,
                        slot @ None => {
                            slot.insert(Presenter::new(window, size, obs).map_err(|error| {
                                io::Error::other(format!("Creating match swap chain: {error}"))
                            })?)
                        }
                    };
                    (frame.width, frame.height) = (size.0 as usize, size.1 as usize);
                    game.hud_scale = settings.hud_scale as f32 / 100.0;
                    game.show_decals = settings.show_decals;
                    game.weapon_bob = 0.004 * settings.view_bob as f32;
                    let scoreboard = active
                        && !console.open
                        && briefing_page.is_none()
                        && !game.waiting_to_start()
                        && (scoreboard_held || game.tutorial_forces_scoreboard());
                    frame.draw_deathmatch(
                        map,
                        &view,
                        game,
                        settings.field_of_view as f32,
                        blend,
                        scoreboard,
                    );
                    let speech_bottom = if let Some(index) = briefing_page {
                        hud.draw_assault_briefing(&mut frame, map, index);
                        0
                    } else {
                        let preview_help;
                        let result_help = if game.waiting_to_start() {
                            preview_help = format!(
                                "Press {} or {} to start",
                                crate::frontend::key_name(jump_key),
                                crate::frontend::key_name(fire)
                            );
                            &preview_help
                        } else if ladder_error {
                            "Next map unavailable    Enter to retry"
                        } else if game.finished
                            && game.rated_capture_required()
                            && game
                                .team_scores()
                                .is_some_and(|[own, opponent]| own > opponent)
                        {
                            "Capture a flag yourself    Enter to retry"
                        } else if let Some(((mode, stage), menu)) =
                            won_ladder.zip(frontend.as_deref())
                        {
                            if menu.next_ladder_stage(mode, stage, game).is_some() {
                                "Enter for next match    Esc for menu"
                            } else {
                                "Tournament complete    Enter to replay"
                            }
                        } else if ladder_stage.is_some() {
                            "Enter to retry    Esc for menu"
                        } else {
                            "Enter for rematch    Esc for menu"
                        };
                        hud.draw_deathmatch(
                            &mut frame,
                            game,
                            map,
                            scoreboard,
                            mouse.captured,
                            result_help,
                        )
                    };
                    if settings.show_fps
                        && briefing_page.is_none()
                        && !scoreboard
                        && !game.finished
                        && game.fighters[0].fell_at.is_none()
                    {
                        let label = stats.label(window, size, presenter.software);
                        hud.text(
                            &mut frame,
                            12,
                            speech_bottom + 8,
                            0.8,
                            &label,
                            [0.72, 0.95, 0.78],
                        );
                    }
                    console.draw(&mut frame, &hud);
                    if presenter
                        .draw(
                            size,
                            frame.commands.as_mut().expect("GPU frame"),
                            settings.vsync,
                            settings.antialiasing,
                        )
                        .map_err(|error| io::Error::other(format!("Presenting match: {error}")))?
                    {
                        if obs && !obs_announced {
                            println!("OBS capture mode: {}x{}", size.0, size.1);
                            obs_announced = true;
                        }
                        stats.presented(Instant::now());
                    } else {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                } else {
                    std::thread::sleep(Duration::from_millis(10));
                }
                continue;
            }
            game.base_fov = settings.field_of_view as f32;
            game.hud_scale = settings.hud_scale as f32 / 100.0;
            game.show_decals = settings.show_decals;
            let [forward, back, left, right, jump_key, walk, fire, alt_fire] = settings.bindings;
            let mut movement_audio = MotionEvents::default();
            let mut sound_events = crate::sound::SoundEvents::default();
            let mut boot_jump = false;
            let focused = GetForegroundWindow() == window;
            let controls = focused && !console.open;
            let guiding = game.ordnance.guided_view().is_some();
            if guiding && pilot_view.is_none() {
                pilot_view = Some((camera.yaw, camera.pitch));
            }
            if let Some(death) = &mut game.death {
                if controls && primary && game.time - death.started >= 1.0 {
                    game.reset_player(&map.arsenal);
                    camera = Camera::from_start(map.starts[start]);
                    walker = Walker::spawn(&map.collision, map.starts[start].position);
                    game.record_spawn(walker.position, camera.yaw);
                    occupied_portal = None;
                } else if walker.position.2 >= kill_z && !walker.grounded {
                    walker.advance(&map.collision, Vec3::default(), None, dt);
                    death.position = walker.position;
                }
                primary = false;
            } else if controls {
                if mouse.captured {
                    let (x, y) = mouse.motion(raw);
                    let sensitivity = settings.mouse_radians_per_count(game.field_of_view());
                    camera.yaw += x as f32 * sensitivity;
                    camera.pitch +=
                        y as f32 * sensitivity * if settings.invert_mouse { 1.0 } else { -1.0 };
                }
                update_view(&mut camera, input_dt);
                let movement =
                    camera.forward() * axis(forward, back) + camera.right() * axis(right, left);
                if guiding {
                    if !fly {
                        walker.advance(&map.collision, Vec3::default(), None, dt);
                    }
                } else if game.cheat_flying() && !fly {
                    game.cheat_fly(
                        &mut walker,
                        map,
                        &camera,
                        [
                            axis(forward, back),
                            axis(right, left),
                            axis(jump_key, VK_CONTROL),
                        ],
                        dt,
                    );
                } else if fly {
                    let movement = movement + Vec3(0.0, 0.0, axis(jump_key, VK_CONTROL));
                    let speed = if key(walk) { 950.0 } else { 340.0 };
                    camera.position = camera.position
                        + movement * (speed * dt / movement.dot(movement).sqrt().max(1.0));
                } else {
                    let speed =
                        map.collision.profile.ground_speed * if key(walk) { 0.3 } else { 1.0 };
                    for mover in &mut map.movers {
                        mover.tick(&mut map.collision, &mut walker, dt);
                    }
                    let dodged = dodge.take().is_some_and(|direction_key| {
                        if key(walk) {
                            return false;
                        }
                        let direction = match direction_key {
                            key if key == forward => camera.forward(),
                            key if key == back => camera.forward() * -1.0,
                            key if key == left => camera.right() * -1.0,
                            _ => camera.right(),
                        };
                        walker.dodge(map.collision.profile, direction)
                    });
                    let swim = camera.look_direction() * axis(forward, back)
                        + camera.right() * (0.5 * axis(right, left))
                        + Vec3(0.0, 0.0, f32::from(key(jump_key) || key(VK_CONTROL)) * 0.5);
                    walker.air_control_override = game.has_jump_boots().then_some(1.0);
                    movement_audio = walker.advance_with_swim(
                        &map.collision,
                        movement * (speed / movement.dot(movement).sqrt().max(1.0)),
                        swim,
                        jump.then(|| game.jump_speed(map.collision.profile.jump_speed)),
                        dt,
                    );
                    boot_jump = movement_audio.jump && !key(walk) && game.used_boot_jump();
                    movement_audio.jump |= dodged;
                    let departure = (walker.position, camera.yaw);
                    if let Some(arrival) = crate::teleport::touched(
                        &map.teleporters,
                        walker.position,
                        &mut occupied_portal,
                    ) && arrival.apply(
                        map,
                        &mut walker,
                        &mut camera.yaw,
                        true,
                        &mut sound_events,
                    ) {
                        game.teleports
                            .record(departure, (walker.position, camera.yaw), game.time);
                    }
                    if walker.position.2 < kill_z {
                        game.health = 0;
                        occupied_portal = None;
                        walker = Walker::spawn(&map.collision, map.starts[start].position);
                    }
                }
            } else if !focused {
                mouse.release();
            }

            jump = false;
            dodge = None;
            if !fly {
                camera.position = walker.steady_eye(map.collision.profile);
            }
            if let Some(speed) = movement_audio.landing {
                game.landed(speed, map.collision.profile.jump_speed);
            }
            sound_events.append(game.update(
                map,
                &camera,
                dt,
                Input {
                    primary: controls && (primary || ((mouse.captured || fire > 6) && key(fire))),
                    alternate: controls
                        && (alternate || ((mouse.captured || alt_fire > 6) && key(alt_fire))),
                    slot: slot.take(),
                    cycle: std::mem::take(&mut cycle),
                },
                focused && !fly,
                (!fly && game.health > 0).then_some(&mut walker),
            ));
            primary = false;
            alternate = false;
            if game.ordnance.guided_view().is_none()
                && let Some((yaw, pitch)) = pilot_view.take()
            {
                camera.yaw = yaw;
                camera.pitch = pitch;
            }
            let reaction = if game.health == 0 && game.death.is_none() {
                game.begin_death(walker.position, camera.yaw, map)
            } else {
                game.pain_sound(map)
            };
            if let Some(audio) = &mut audio {
                audio.set_volume(settings.effects_volume, settings.music_volume);
                if let Some(sound) = reaction {
                    audio.play(sound);
                }
                if movement_audio.jump
                    && let Some(sound) = map
                        .powerups
                        .boots_jump
                        .as_ref()
                        .filter(|_| boot_jump)
                        .or(map.player_audio.jump.as_ref())
                {
                    audio.play(std::sync::Arc::clone(sound));
                }
                let foot_zone = map
                    .collision
                    .regions
                    .at(walker.position - Vec3(0.0, 0.0, 38.0));
                if let Some(step) = movement_audio.footstep {
                    let sound = if foot_zone.water {
                        &map.player_audio.water_step
                    } else {
                        &map.player_audio.steps[step]
                    };
                    if let Some(sound) = sound {
                        audio.play(std::sync::Arc::clone(sound));
                    }
                }
                if let Some(speed) = movement_audio.landing {
                    for (sound, gain) in map.player_audio.landing(
                        &map.player_audio,
                        speed,
                        map.collision.profile.jump_speed,
                        foot_zone.water,
                    ) {
                        audio.play_with_gain(sound, gain);
                    }
                }
                audio.play_events(sound_events);
                audio.keep_bio_charges(|owner| owner == 0 && game.bio_charging());
                use crate::game::Weapon;
                let weapon_loop = if game.ordnance.guided_view().is_some() {
                    map.arsenal
                        .get(&Weapon::Redeemer)
                        .and_then(|weapon| weapon.charge_loop.as_ref())
                } else if game.hammer_charging() {
                    map.arsenal
                        .get(&Weapon::Hammer)
                        .and_then(|weapon| weapon.charge_loop.as_ref())
                } else if game.pulse_beam.is_some() {
                    map.arsenal
                        .get(&Weapon::Pulse)
                        .and_then(|weapon| weapon.alternate.as_ref())
                } else if game.pulse_primary_since.is_some() {
                    map.arsenal
                        .get(&Weapon::Pulse)
                        .and_then(|weapon| weapon.fire.as_ref())
                } else if game.minigun_firing {
                    map.arsenal
                        .get(&Weapon::Minigun)
                        .and_then(|weapon| weapon.fire.as_ref())
                } else {
                    None
                };
                audio.set_weapon_loop(weapon_loop);
                audio.update(
                    &map.ambient,
                    camera.position,
                    camera.right(),
                    muted || !focused,
                    music_muted,
                );
            }
            let mut client = RECT::default();
            if IsIconic(window) == 0
                && GetClientRect(window, &mut client) != 0
                && client.right > 0
                && client.bottom > 0
            {
                let size = (client.right as u32, client.bottom as u32);
                let presenter = match &mut presenter {
                    Some(presenter) => presenter,
                    slot @ None => {
                        slot.insert(Presenter::new(window, size, obs).map_err(|error| {
                            io::Error::other(format!("Creating the VSync swap chain: {error}"))
                        })?)
                    }
                };
                frame.width = size.0 as usize;
                frame.height = size.1 as usize;
                let mut visual_camera = Camera { ..camera };
                if !fly {
                    let delta = Vec3(0.0, 0.0, walker.stair_offset());
                    let eye = camera.position;
                    visual_camera.position = map
                        .collision
                        .ray_surface(eye, delta)
                        .map_or(eye + delta, |(point, normal)| point + normal * 0.5);
                }
                game.walk_bob = if fly {
                    Vec3::default()
                } else {
                    walker.walk_bob(0.004 * settings.view_bob as f32)
                };
                frame.draw_practice(map, &visual_camera, game.time, &game);
                let track = map
                    .music
                    .as_ref()
                    .filter(|_| {
                        !music_muted
                            && !muted
                            && audio.as_ref().is_some_and(|audio| audio.music_playing())
                    })
                    .map(|track| track.name.as_str());
                let label = settings
                    .show_fps
                    .then(|| stats.label(window, size, presenter.software));
                hud.draw(
                    &mut frame,
                    &game,
                    mouse.captured,
                    map.hud.ready(),
                    track,
                    label.as_deref(),
                );
                console.draw(&mut frame, &hud);
                let presented = presenter
                    .draw(
                        size,
                        frame.commands.as_mut().expect("GPU frame"),
                        settings.vsync,
                        settings.antialiasing,
                    )
                    .map_err(|error| io::Error::other(format!("Presenting the frame: {error}")))?;
                if obs && !obs_announced {
                    println!("OBS capture mode: {}x{}", size.0, size.1);
                    obs_announced = true;
                }
                if presented {
                    stats.presented(Instant::now());
                } else {
                    std::thread::sleep(Duration::from_millis(10));
                }
            } else {
                // Keep pumping audio and messages while there is no visible frame to present.
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_frontend(
    window: HWND,
    game_map: &Map,
    frontend: &mut Frontend,
    hud: &Hud,
    presenter: &mut Option<Presenter>,
    audio: &mut Option<Audio>,
    settings: &mut Settings,
    settings_path: &Path,
    windowed: &mut Option<WINDOWPLACEMENT>,
    obs: bool,
    session: MenuSession,
) -> io::Result<Action> {
    let resume = session.paused();
    let mut intro = (!resume && settings.intro)
        .then(|| frontend.intro.take())
        .flatten();
    let mut menu = Menu::default();
    menu.session = session;
    menu.match_names = frontend.match_names();
    menu.ladder_names = frontend.ladder_names(deathmatch::Mode::Assault);
    menu.deathmatch_ladder_names = frontend.ladder_names(deathmatch::Mode::Deathmatch);
    menu.ctf_ladder_names = frontend.ladder_names(deathmatch::Mode::CaptureTheFlag);
    menu.ladder_teams = frontend.ladder_teams(deathmatch::Mode::Assault);
    menu.ctf_ladder_teams = frontend.ladder_teams(deathmatch::Mode::CaptureTheFlag);
    menu.ladder_team = settings
        .assault_team
        .min(menu.ladder_teams.len().saturating_sub(1));
    let logo = frontend.logo.as_ref().map(|(map, _)| map);
    let mut frame = Frame::hardware(
        intro
            .as_ref()
            .map(|intro| &intro.map)
            .or(logo)
            .unwrap_or(game_map),
    );
    let mut tick = Instant::now();
    let mut time = 0.0;
    if let Some(audio) = audio {
        audio.keep_bio_charges(|_| false);
        audio.set_weapon_loop(None);
        audio.set_world_loops(std::iter::empty());
        if !resume {
            audio.set_track(
                intro
                    .as_ref()
                    .map(|intro| &intro.map)
                    .or(logo)
                    .and_then(|map| map.music.as_ref()),
            );
        }
    }
    unsafe {
        loop {
            let now = Instant::now();
            let dt = (now - tick).as_secs_f32().min(0.06);
            tick = now;
            time += dt;
            let mut client = RECT::default();
            GetClientRect(window, &mut client);
            let size = [client.right, client.bottom];
            menu.dpi = GetDpiForWindow(window);
            let mut message = MSG::default();
            let mut skip = false;
            while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                if message.message == WM_QUIT {
                    return Ok(Action::Quit);
                }
                if message.hwnd == window {
                    let previous_menu = menu.state();
                    if intro.is_none() {
                        match message.message {
                            WM_LBUTTONDOWN => {
                                let x = message.lParam as i16 as i32;
                                let y = (message.lParam >> 16) as i16 as i32;
                                if menu.start_drag(size, x, y) {
                                    SetCapture(window);
                                }
                            }
                            WM_LBUTTONUP if menu.end_drag() => {
                                ReleaseCapture();
                                continue;
                            }
                            WM_MOUSEMOVE if GetCapture() != window => {
                                menu.end_drag();
                            }
                            WM_KEYDOWN if message.wParam as u16 == VK_ESCAPE && menu.end_drag() => {
                                ReleaseCapture();
                            }
                            _ => {}
                        }
                    }
                    if message.message == WM_MOUSEMOVE && intro.is_none() {
                        menu.pointer(
                            size,
                            message.lParam as i16 as i32,
                            (message.lParam >> 16) as i16 as i32,
                        );
                    }
                    let key = (message.message == WM_KEYDOWN && message.lParam & (1 << 30) == 0)
                        .then_some(message.wParam as u16);
                    let button = mouse_button(&message, true);
                    let previous_display = (settings.fullscreen, settings.resolution);
                    let action = if intro.is_some() {
                        skip |= matches!(key, Some(VK_ESCAPE | VK_SPACE | VK_RETURN))
                            || button == Some(VK_LBUTTON);
                        Action::None
                    } else if let Some(key) = key {
                        if key == VK_F11 {
                            settings.fullscreen = windowed.is_none();
                            Action::Changed
                        } else {
                            menu.key(key, settings)
                        }
                    } else if let Some(button) = button {
                        let x = message.lParam as i16 as i32;
                        let y = (message.lParam >> 16) as i16 as i32;
                        menu.click(size, x, y, button, settings)
                    } else {
                        Action::None
                    };
                    if let Some(sound) = previous_menu.sound_to(menu.state(), action)
                        && let Some(audio) = audio
                    {
                        frontend.play_menu_sound(audio, sound);
                    }
                    match action {
                        Action::StartMatch(index, mode) => match frontend.load_match(index) {
                            Ok(arena) if arena.as_ref().unwrap_or(game_map).supports_mode(mode) => {
                                if menu.commit_match_settings(settings) {
                                    save_settings(settings, settings_path);
                                }
                                frontend.pending_arena = arena;
                                return Ok(action);
                            }
                            Ok(_) => menu.status = "Map is missing objectives for this mode".into(),
                            Err(error) => {
                                eprintln!("Loading match map: {error}");
                                menu.status = "COULD NOT LOAD MAP".into();
                            }
                        },
                        Action::StartLadder(mode, stage) => match frontend.load_ladder(mode, stage)
                        {
                            Ok(arena) => {
                                if settings.set_ladder_team(mode, menu.ladder_team) {
                                    save_settings(settings, settings_path);
                                }
                                frontend.pending_arena = Some(arena);
                                return Ok(action);
                            }
                            Err(error) => {
                                eprintln!("Loading tournament map: {error}");
                                menu.status = "Could not load tournament map".into();
                            }
                        },
                        Action::Resume | Action::LeaveMatch => {
                            return Ok(action);
                        }
                        Action::Quit => {
                            DestroyWindow(window);
                            return Ok(Action::Quit);
                        }
                        Action::Changed => {
                            if previous_display.0 != settings.fullscreen
                                && windowed.is_some() != settings.fullscreen
                            {
                                toggle_borderless(window, windowed);
                            }
                            if !settings.fullscreen
                                && previous_display != (settings.fullscreen, settings.resolution)
                            {
                                set_window_size(window, settings.resolution);
                            }
                            if let Err(error) = settings.save(settings_path) {
                                eprintln!("{}: {error}", settings_path.display());
                                menu.status = "COULD NOT SAVE SETTINGS".into();
                            }
                        }
                        Action::None => {}
                    }
                }
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
            let intro_frame = intro
                .as_mut()
                .filter(|_| !skip)
                .and_then(|intro| intro.update(dt));
            if intro.is_some() && intro_frame.is_none() {
                intro = None;
                time = 0.0;
                frame = Frame::hardware(logo.unwrap_or(game_map));
                if let Some(audio) = audio {
                    audio.set_track(logo.and_then(|map| map.music.as_ref()));
                }
            }
            let active = GetForegroundWindow() == window;
            if let Some(audio) = audio {
                audio.set_volume(settings.effects_volume, settings.music_volume);
                if let (Some(intro), Some((shot, voices))) = (&intro, &intro_frame) {
                    for voice in voices {
                        audio.play(voice.clone());
                    }
                    audio.update(
                        &intro.map.ambient,
                        shot.camera.position,
                        shot.camera.right(),
                        !active,
                        false,
                    );
                } else {
                    audio.update(&[], Vec3::default(), Vec3(0.0, 1.0, 0.0), !active, false);
                }
            }
            if IsIconic(window) != 0 || size[0] <= 0 || size[1] <= 0 {
                std::thread::sleep(Duration::from_millis(10));
                continue;
            }
            frame.width = size[0] as usize;
            frame.height = size[1] as usize;
            if let (Some(intro), Some((shot, _))) = (&intro, &intro_frame) {
                frame.draw_cinematic(
                    &intro.map,
                    &shot.camera,
                    intro.time,
                    shot.fov,
                    shot.roll,
                    (shot.flash, shot.fog),
                );
            } else {
                if !frontend.has_desktop()
                    && let Some((logo, camera)) = &frontend.logo
                {
                    frame.draw_cinematic(logo, camera, time, 90.0, 0.0, (1.0, Vec3::default()));
                } else {
                    frame.begin_ui(true);
                }
                menu.draw(frontend, &mut frame, hud, settings);
            }
            let size = (size[0] as u32, size[1] as u32);
            let presenter = match &mut *presenter {
                Some(presenter) => presenter,
                slot @ None => {
                    slot.insert(Presenter::new(window, size, obs).map_err(io::Error::other)?)
                }
            };
            if !presenter
                .draw(
                    size,
                    frame.commands.as_mut().expect("GPU frame"),
                    settings.vsync,
                    settings.antialiasing,
                )
                .map_err(io::Error::other)?
            {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

fn save_settings(settings: &Settings, path: &Path) {
    if let Err(error) = settings.save(path) {
        eprintln!("{}: {error}", path.display());
    }
}

fn mouse_button(message: &MSG, release: bool) -> Option<u16> {
    match (message.message, release) {
        (WM_LBUTTONDOWN, false) | (WM_LBUTTONUP, true) => Some(VK_LBUTTON),
        (WM_RBUTTONDOWN, false) | (WM_RBUTTONUP, true) => Some(VK_RBUTTON),
        (WM_MBUTTONDOWN, false) | (WM_MBUTTONUP, true) => Some(VK_MBUTTON),
        (WM_XBUTTONDOWN, false) | (WM_XBUTTONUP, true) => Some(if message.wParam >> 16 == 1 {
            VK_XBUTTON1
        } else {
            VK_XBUTTON2
        }),
        _ => None,
    }
}

fn set_window_size(window: HWND, resolution: usize) {
    let (width, height) = RESOLUTIONS[resolution];
    unsafe {
        let mut frame = RECT {
            right: width as i32,
            bottom: height as i32,
            ..Default::default()
        };
        AdjustWindowRectEx(&mut frame, WS_OVERLAPPEDWINDOW, 0, 0);
        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(
            MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST),
            &mut monitor,
        ) != 0
        {
            let area = monitor.rcWork;
            let w = (frame.right - frame.left).min(area.right - area.left);
            let h = (frame.bottom - frame.top).min(area.bottom - area.top);
            SetWindowPos(
                window,
                null_mut(),
                (area.right + area.left - w) / 2,
                (area.bottom + area.top - h) / 2,
                w,
                h,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
}

struct FrameStats {
    since: Instant,
    frames: u32,
    fps: f32,
    refresh: Option<u32>,
    refresh_checked: Option<Instant>,
}

impl FrameStats {
    fn new(now: Instant) -> Self {
        Self {
            since: now,
            frames: 0,
            fps: 0.0,
            refresh: None,
            refresh_checked: None,
        }
    }

    fn presented(&mut self, now: Instant) {
        self.frames += 1;
        let elapsed = now.duration_since(self.since);
        if elapsed >= Duration::from_millis(500) {
            self.fps = self.frames as f32 / elapsed.as_secs_f32();
            self.frames = 0;
            self.since = now;
        }
    }

    fn label(&mut self, window: HWND, size: (u32, u32), software: bool) -> String {
        let now = Instant::now();
        if self
            .refresh_checked
            .is_none_or(|checked| now.duration_since(checked) >= Duration::from_secs(1))
        {
            self.refresh = monitor_refresh(window);
            self.refresh_checked = Some(now);
        }
        let refresh = self
            .refresh
            .map_or_else(|| "? Hz".to_owned(), |hz| format!("{hz} Hz"));
        let device = if software { "WARP" } else { "D3D11" };
        format!(
            "{:.0} FPS / {refresh}  {}x{}  {device}",
            self.fps, size.0, size.1
        )
    }
}

fn monitor_refresh(window: HWND) -> Option<u32> {
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    let mut mode = DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    unsafe {
        let monitor = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
        if GetMonitorInfoW(monitor, &mut info.monitorInfo) == 0
            || EnumDisplaySettingsW(info.szDevice.as_ptr(), ENUM_CURRENT_SETTINGS, &mut mode) == 0
            || mode.dmDisplayFrequency <= 1
        {
            return None;
        }
    }
    Some(mode.dmDisplayFrequency)
}

fn toggle_borderless(window: HWND, windowed: &mut Option<WINDOWPLACEMENT>) {
    unsafe {
        if let Some(placement) = windowed.take() {
            SetWindowLongW(window, GWL_STYLE, (WS_OVERLAPPEDWINDOW | WS_VISIBLE) as i32);
            SetWindowPlacement(window, &placement);
            SetWindowPos(
                window,
                null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED,
            );
        } else {
            let mut placement = WINDOWPLACEMENT {
                length: size_of::<WINDOWPLACEMENT>() as u32,
                ..Default::default()
            };
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let monitor = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
            if GetWindowPlacement(window, &mut placement) == 0
                || GetMonitorInfoW(monitor, &mut info) == 0
            {
                return;
            }
            *windowed = Some(placement);
            let visibility = GetWindowLongW(window, GWL_STYLE) as u32 & WS_VISIBLE;
            SetWindowLongW(window, GWL_STYLE, (WS_POPUP | visibility) as i32);
            let area = info.rcMonitor;
            SetWindowPos(
                window,
                HWND_TOP,
                area.left,
                area.top,
                area.right - area.left,
                area.bottom - area.top,
                SWP_FRAMECHANGED,
            );
        }
    }
}

struct Mouse {
    window: HWND,
    captured: bool,
    center: POINT,
}

impl Mouse {
    fn new(window: HWND) -> Self {
        let mouse = RAWINPUTDEVICE {
            usUsagePage: 1,
            usUsage: 2,
            dwFlags: 0,
            hwndTarget: window,
        };
        unsafe {
            RegisterRawInputDevices(&mouse, 1, size_of::<RAWINPUTDEVICE>() as u32);
        }
        Self {
            window,
            captured: false,
            center: POINT::default(),
        }
    }

    fn capture(&mut self) {
        if self.captured {
            return;
        }
        self.captured = true;
        self.clip();
        unsafe {
            ShowCursor(0);
        }
    }

    fn clip(&mut self) {
        unsafe {
            let mut rect = RECT::default();
            if GetClientRect(self.window, &mut rect) == 0 || rect.right == 0 || rect.bottom == 0 {
                return;
            }
            let mut origin = POINT::default();
            if ClientToScreen(self.window, &mut origin) == 0 {
                return;
            }
            rect.left += origin.x;
            rect.right += origin.x;
            rect.top += origin.y;
            rect.bottom += origin.y;
            self.center = POINT {
                x: (rect.left + rect.right) / 2,
                y: (rect.top + rect.bottom) / 2,
            };
            ClipCursor(&rect);
            SetCursorPos(self.center.x, self.center.y);
        }
    }

    fn motion(&mut self, raw: (i32, i32)) -> (i32, i32) {
        let mut cursor = POINT::default();
        unsafe {
            if GetCursorPos(&mut cursor) == 0 {
                return raw;
            }
            let legacy = (cursor.x - self.center.x, cursor.y - self.center.y);
            if legacy != (0, 0) {
                SetCursorPos(self.center.x, self.center.y);
            }
            if raw == (0, 0) { legacy } else { raw }
        }
    }

    fn release(&mut self) {
        if !self.captured {
            return;
        }
        self.captured = false;
        unsafe {
            ClipCursor(std::ptr::null());
            ShowCursor(1);
        }
    }
}

impl Drop for Mouse {
    fn drop(&mut self) {
        self.release();
    }
}

fn raw_motion(data: LPARAM) -> Option<(i32, i32)> {
    unsafe {
        let mut input = RAWINPUT::default();
        let mut size = size_of::<RAWINPUT>() as u32;
        let read = GetRawInputData(
            data as _,
            RID_INPUT,
            (&raw mut input).cast(),
            &mut size,
            size_of::<RAWINPUTHEADER>() as u32,
        );
        if read == u32::MAX || input.header.dwType != RIM_TYPEMOUSE {
            return None;
        }
        let mouse = input.data.mouse;
        (mouse.usFlags & MOUSE_MOVE_ABSOLUTE == 0).then_some((mouse.lLastX, mouse.lLastY))
    }
}

fn key(code: u16) -> bool {
    // GetAsyncKeyState uses the high bit for the current key state.
    unsafe { GetAsyncKeyState(i32::from(code)) < 0 }
}

fn axis(positive: u16, negative: u16) -> f32 {
    (i32::from(key(positive)) - i32::from(key(negative))) as f32
}

fn update_view(camera: &mut Camera, dt: f32) {
    camera.yaw =
        (camera.yaw + axis(VK_RIGHT, VK_LEFT) * dt * 2.2).rem_euclid(std::f32::consts::TAU);
    camera.pitch = (camera.pitch + axis(VK_UP, VK_DOWN) * dt * 1.8).clamp(-1.5, 1.5);
}

fn direction_tapped(last: &mut Option<(u16, Instant)>, key: u16) -> bool {
    let pressed = Instant::now();
    let twice = last.is_some_and(|(previous, at)| {
        previous == key && pressed.duration_since(at) <= Duration::from_millis(250)
    });
    *last = (!twice).then_some((key, pressed));
    twice
}
