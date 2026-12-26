//! The pilot uses AppKit points throughout. A flipped global screen coordinate
//! computed from one monitor's backing scale breaks on mixed-DPI desktops.
use crate::{
    codex, dialogues,
    presence::{self, macos::Endpoint},
    verifying, Region,
};
use block2::RcBlock;
use objc2::{rc::Retained, MainThreadMarker};
use objc2_app_kit::{NSEvent, NSScreen, NSWindow, NSWindowCollectionBehavior as Behavior};
use objc2_foundation::{NSDate, NSPoint, NSRect, NSSize, NSTimer};
use std::{ptr::NonNull, sync::Mutex, thread, time::Duration};
use tauri::{
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::TrayIconBuilder,
    Manager, WebviewWindow,
};

// Only the explicit editor can become key. Return to click-through pet
// behavior as soon as the user leaves it.
#[tauri::command]
fn edit_focus(window: WebviewWindow, enabled: bool) -> tauri::Result<bool> {
    let win = native(&window)?;
    window.set_focusable(enabled)?;
    if enabled {
        if !verifying() {
            window.set_focus()?;
        }
    } else if win.isKeyWindow() {
        win.resignKeyWindow();
    }
    Ok(win.canBecomeKeyWindow())
}

fn native(window: &WebviewWindow) -> tauri::Result<Retained<NSWindow>> {
    // Synchronous WKWebView IPC, setup and the timer all run on the UI thread.
    MainThreadMarker::new().ok_or_else(|| std::io::Error::other("Expected main thread"))?;
    let ptr = window.ns_window()?;
    // SAFETY: Tauri owns this live NSWindow. Retain for the duration of the call.
    unsafe { Retained::retain(ptr.cast()) }.ok_or(tauri::Error::WindowNotFound)
}

fn layout(
    area: NSRect,
    old: NSRect,
    width: u32,
    height: u32,
    offset: f64,
    reset: bool,
    snap: f64,
) -> (NSRect, f64, bool) {
    let center = old.origin.x + old.size.width / 2. + offset;
    let right = reset || center >= area.origin.x + area.size.width / 2.;
    let w = (width.clamp(360, 960) as f64).min(area.size.width);
    let h = (height.clamp(430, 900) as f64).min(area.size.height);
    let inset = ((w - width as f64 + 330.) / 2.).clamp(0., 165.);
    let shift = if right { inset } else { -inset };
    let gap = snap.clamp(0., 200.) * 0.18;
    let place = |v: f64, min: f64, max: f64| {
        if v - min < gap {
            min
        } else if max - v < gap {
            max
        } else {
            v.clamp(min, max)
        }
    };
    let x = area.origin.x;
    let y = area.origin.y;
    let max_x = x + (area.size.width - w);
    let max_y = y + (area.size.height - h);
    let origin = if reset {
        NSPoint::new((max_x - 10.).max(x), (y + 10.).min(max_y))
    } else {
        NSPoint::new(
            place(center - w / 2. - shift, x, max_x),
            place(old.origin.y, y, max_y),
        )
    };
    (NSRect::new(origin, NSSize::new(w, h)), shift, right)
}

#[tauri::command]
fn arrange(
    window: WebviewWindow,
    width: u32,
    height: u32,
    offset: f64,
    reset: bool,
    snap: f64,
) -> tauri::Result<(f64, bool)> {
    let win = native(&window)?;
    let mtm = MainThreadMarker::new().unwrap();
    let screen = win
        .screen()
        .or_else(|| NSScreen::mainScreen(mtm))
        .ok_or_else(|| std::io::Error::other("No display"))?;
    let (frame, shift, right) = layout(
        screen.visibleFrame(),
        win.frame(),
        width,
        height,
        offset,
        reset,
        snap,
    );
    win.setFrame_display(frame, true);
    Ok((shift, right))
}

// The pointer can leave both the silhouette and the window during a drag.
// Use AppKit's button state to finish even when WKWebView misses pointerup.
#[derive(Default)]
struct Pointer {
    grab: Option<NSPoint>,
    was_down: bool,
}

#[tauri::command]
fn drag(window: WebviewWindow, state: tauri::State<'_, Mutex<Pointer>>) -> tauri::Result<()> {
    let win = native(&window)?;
    if NSEvent::pressedMouseButtons() & 1 != 0 {
        state.lock().unwrap().grab = Some(win.mouseLocationOutsideOfEventStream());
    }
    Ok(())
}

fn sample_pointer(window: &WebviewWindow, win: &NSWindow, p: NSPoint, buttons: usize) {
    let state = window.state::<Mutex<Pointer>>();
    let mut pointer = state.lock().unwrap();
    if !win.isVisible() {
        *pointer = Pointer::default();
        return;
    }
    let held = std::mem::replace(&mut pointer.was_down, buttons != 0);
    if buttons & 1 == 0 {
        if pointer.grab.take().is_some() {
            drop(pointer);
            let _ = window.eval("window.dispatchEvent(new Event('fam-drag-end'))");
            return;
        }
    } else if let Some(grab) = pointer.grab {
        let origin = win.frame().origin;
        drop(pointer);
        win.setFrameOrigin(NSPoint::new(
            (origin.x + p.x - grab.x).round(),
            (origin.y + p.y - grab.y).round(),
        ));
        return;
    }
    // Never change the target in the middle of a click or slider gesture.
    if held || buttons != 0 {
        return;
    }
    let y = win.frame().size.height - p.y;
    let areas = window.state::<Mutex<Vec<Region>>>();
    let ignore = !areas.lock().unwrap().iter().any(|area| area.hit(p.x, y));
    if win.ignoresMouseEvents() != ignore {
        win.setIgnoresMouseEvents(ignore);
    }
}

#[tauri::command]
fn ready(window: WebviewWindow) -> tauri::Result<bool> {
    let win = native(&window)?;
    win.setIgnoresMouseEvents(true);
    win.orderFrontRegardless();
    let callback = RcBlock::new(move |timer: NonNull<NSTimer>| {
        // SAFETY: the run loop passes its own live timer.
        let timer = unsafe { timer.as_ref() };
        let Ok(win) = native(&window) else {
            timer.invalidate();
            return;
        };
        let buttons = NSEvent::pressedMouseButtons();
        sample_pointer(
            &window,
            &win,
            win.mouseLocationOutsideOfEventStream(),
            buttons,
        );
        // Drag at 60 Hz. A stationary pet only needs a coarse hover check.
        if buttons == 0 {
            timer.setFireDate(&NSDate::dateWithTimeIntervalSinceNow(1. / 30.));
        }
    });
    // SAFETY: only captures a thread-safe Tauri handle. Schedule on main loop.
    unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(1. / 60., true, &callback) };
    Ok(verifying())
}

// Exercise the actual AppKit hit switch and movement code with local points.
// No global event injection, cursor movement, or access to other apps.
#[tauri::command]
fn verify_input(window: WebviewWindow) -> tauri::Result<bool> {
    if !verifying() {
        return Ok(false);
    }
    let win = native(&window)?;
    let frame = win.frame();
    let state = window.state::<Mutex<Pointer>>();
    let areas = window.state::<Mutex<Vec<Region>>>();
    let inside = areas.lock().unwrap().first().and_then(|area| {
        let i = area.mask.iter().position(|&v| v == 1)?;
        Some(NSPoint::new(
            area.x + (i % 64) as f64 * area.width / 64. + area.width / 128.,
            frame.size.height - area.y - (i / 64) as f64 * area.height / 52. - area.height / 104.,
        ))
    });
    let Some(inside) = inside else {
        return Ok(false);
    };
    let outside = NSPoint::new(1., 1.);
    *state.lock().unwrap() = Pointer::default();
    sample_pointer(&window, &win, outside, 0);
    let clear = win.ignoresMouseEvents();
    sample_pointer(&window, &win, inside, 0);
    let solid = !win.ignoresMouseEvents();
    state.lock().unwrap().grab = Some(inside);
    sample_pointer(&window, &win, NSPoint::new(inside.x - 24., inside.y), 1);
    let moved = win.frame().origin;
    sample_pointer(&window, &win, outside, 0);
    sample_pointer(&window, &win, inside, 0);
    let released = state.lock().unwrap().grab.is_none() && win.frame().origin == moved;
    win.setFrameOrigin(frame.origin);
    Ok(clear && solid && released && (moved.x - frame.origin.x + 24.).abs() < 1.)
}

// Retry only the active muted clip from the host when WebKit declines
// autoplay (e.g. on battery). No arbitrary JavaScript is accepted over IPC.
#[tauri::command]
fn play_current(window: WebviewWindow) -> tauri::Result<()> {
    window.eval("window.dispatchEvent(new Event('fam-play-current'))")
}

#[tauri::command]
fn report(window: WebviewWindow, mut result: serde_json::Value) {
    if !verifying() {
        eprintln!("Startup error: {result}");
        return;
    }
    if let Ok(win) = native(&window) {
        result["transparent"] = (!win.isOpaque() && !win.hasShadow()).into();
        result["key"] = (win.isKeyWindow() || win.canBecomeKeyWindow()).into();
        result["displays"] = NSScreen::screens(MainThreadMarker::new().unwrap())
            .len()
            .into();
        result["tray"] = window.app_handle().tray_by_id("pet").is_some().into();
    }
    let check_dsh = std::env::args().any(|arg| arg == "--verify-dsh");
    let ok = result["ok"] == true
        && (!check_dsh || result["liveDSH"] == true)
        && result["transparent"] == true
        && result["key"] == false
        && result["tray"] == true;
    result["ok"] = ok.into();
    println!("WEBVIEW_TEST {result}");
    window.app_handle().exit(if ok { 0 } else { 1 });
}

fn menu(window: &WebviewWindow) -> tauri::Result<()> {
    let app = window.app_handle();
    let item = |id, label| MenuItem::with_id(app, id, label, true, None::<&str>);
    let settings = item("settings", "设置…")?;
    let home = item("home", "归位")?;
    let quit = item("quit", "退出梵·醺儿")?;
    let sep = PredefinedMenuItem::separator(app)?;
    let menu = Menu::with_items(app, &[&settings, &home, &sep, &quit])?;
    let win = window.clone();
    TrayIconBuilder::with_id("pet")
        .icon(app.default_window_icon().expect("Missing icon").clone())
        .tooltip("梵·醺儿")
        .menu(&menu)
        .on_menu_event(move |app, event| match event.id().as_ref() {
            "quit" => app.exit(0),
            "settings" => {
                let _ = win.eval("window.dispatchEvent(new Event('fam-settings'))");
            }
            "home" => {
                let _ = win.eval("window.dispatchEvent(new Event('fam-home'))");
            }
            _ => {}
        })
        .build(app)?;
    Ok(())
}

pub fn run() {
    tauri::Builder::default()
        .activate_ignoring_other_apps(false)
        .manage(Mutex::new(Vec::<Region>::new()))
        .manage(Mutex::new(Pointer::default()))
        .manage(Mutex::new(codex::Monitor::new()))
        .manage(presence::Feed::default())
        .setup(|app| {
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            let window =
                tauri::WebviewWindowBuilder::from_config(app, &app.config().app.windows[0])?
                    .build()?;
            let win = native(&window)?;
            win.setHasShadow(false);
            win.setCollectionBehavior(
                Behavior::CanJoinAllSpaces | Behavior::FullScreenNone | Behavior::IgnoresCycle,
            );
            menu(&window)?;
            if !verifying() || std::env::args().any(|arg| arg == "--verify-dsh") {
                match Endpoint::start(app.state::<presence::Feed>().inner().clone()) {
                    Ok(endpoint) => {
                        app.manage(endpoint);
                    }
                    Err(e)
                        if matches!(
                            e.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::AddrInUse
                        ) =>
                    {
                        app.handle().exit(if verifying() { 1 } else { 0 });
                    }
                    Err(e) => eprintln!("DSH connection unavailable: {}", e.kind()),
                }
            }
            if verifying() {
                let handle = app.handle().clone();
                thread::spawn(move || {
                    thread::sleep(Duration::from_secs(75));
                    eprintln!("WKWebView verification timed out");
                    handle.exit(2);
                });
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            ready,
            arrange,
            drag,
            report,
            play_current,
            verify_input,
            crate::sample,
            dialogues::read_lines,
            dialogues::write_lines,
            edit_focus,
            crate::regions,
            crate::topmost,
            crate::quit
        ])
        .build(tauri::generate_context!())
        .expect("Cannot start WKWebView")
        .run(|app, event| {
            if let tauri::RunEvent::Exit = event {
                if let Some(endpoint) = app.try_state::<Endpoint>() {
                    endpoint.cleanup();
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
        NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
    }

    #[test]
    fn changing_menu_side_preserves_anchor_on_negative_display() {
        let screen = rect(-1920., -200., 1920., 1050.);
        let old = rect(-1720., -100., 690., 672.);
        let (new, shift, right) = layout(screen, old, 690, 672, 165., false, 0.);
        assert!(!right);
        assert_eq!(new.origin.x + shift, old.origin.x + 165.);
        assert_eq!(new.origin.y, old.origin.y);
        assert_eq!(layout(screen, new, 690, 672, shift, false, 0.).0, new);
    }

    #[test]
    fn small_work_area_and_retina_mask_use_points() {
        let area = rect(100., 24., 670., 640.);
        let (frame, shift, right) = layout(area, area, 690, 672, 0., true, 0.);
        assert_eq!(frame, area);
        assert!(right);
        assert_eq!(shift, 155.);
        let mut region = Region {
            x: 200.,
            y: 300.,
            width: 128.,
            height: 104.,
            mask: vec![0; 64 * 52],
        };
        region.mask[26 * 64 + 32] = 1;
        assert!(region.hit(264., 352.));
        assert!(!region.hit(200., 300.));
        assert!(!region.hit(328., 352.));
    }
}
