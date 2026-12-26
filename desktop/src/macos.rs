//! The pilot uses AppKit points throughout. A flipped global screen coordinate
//! computed from one monitor's backing scale breaks on mixed-DPI desktops.
mod activity;
mod instance;
pub(crate) mod local;
use crate::{codex, dialogues, presence, verifying, Region};
use block2::RcBlock;
use instance::Instance;
use local::Endpoint;
use objc2::{rc::Retained, MainThreadMarker};
use objc2_app_kit::{NSEvent, NSScreen, NSWindow, NSWindowCollectionBehavior as Behavior};
use objc2_foundation::{NSDate, NSPoint, NSRect, NSSize, NSTimer};
use std::{
    ptr::NonNull,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    thread,
    time::Duration,
};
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

// AppKit and the WebView both use points. Keep the bottom edge fixed and
// account for the space reserved on one side of the pet for the menu.
type Route = (f64, f64, f64, f64, bool);

fn route(area: NSRect, frame: NSRect, offset: f64) -> Option<Route> {
    let span = area.size.width - frame.size.width;
    if span < 0. || frame.size.height > area.size.height {
        return None;
    }
    let left = area.origin.x;
    let margin = 10_f64.min(span / 2.);
    let start = frame.origin.x.clamp(left, left + span);
    let right = start + offset < left + span / 2.;
    let end = left + if right { span - margin } else { margin };
    let bottom = area.origin.y;
    let y = frame
        .origin
        .y
        .clamp(bottom, bottom + (area.size.height - frame.size.height));
    // The shared motion code divides the native distance by the scale.
    // Applying backingScaleFactor here would halve the distance on Retina.
    Some((start, y, end, 1., right))
}

#[tauri::command]
fn scoot_path(window: WebviewWindow, offset: f64) -> tauri::Result<Option<Route>> {
    let win = native(&window)?;
    Ok(win
        .screen()
        .and_then(|screen| route(screen.visibleFrame(), win.frame(), offset)))
}

#[tauri::command]
fn scoot_frame(
    window: WebviewWindow,
    state: tauri::State<'_, Mutex<Vec<Region>>>,
    x: f64,
    y: f64,
    bounds: [f64; 4],
) -> tauri::Result<()> {
    let win = native(&window)?;
    if window.state::<Controls>().paused.load(Ordering::Relaxed) {
        return Ok(());
    }
    win.setFrameOrigin(NSPoint::new(x, y));
    // The same silhouette moves with the clip; only its bounds change per frame.
    if let Some(pet) = state.lock().unwrap().first_mut() {
        [pet.x, pet.y, pet.width, pet.height] = bounds;
    }
    Ok(())
}

#[tauri::command]
fn open_release() -> Result<(), &'static str> {
    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::{NSString, NSURL};
    let page = NSString::from_str("https://github.com/ste1lifex/dsh-fam-pet/releases/latest");
    let url = NSURL::URLWithString(&page).ok_or("发布页地址无效")?;
    let workspace = NSWorkspace::sharedWorkspace();
    let opened = if verifying() {
        workspace.URLForApplicationToOpenURL(&url).is_some()
    } else {
        workspace.openURL(&url)
    };
    opened.then_some(()).ok_or("无法打开浏览器")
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

struct Controls {
    toggle: MenuItem<tauri::Wry>,
    activity: Mutex<activity::State>,
    paused: AtomicBool,
    low: AtomicBool,
    sampling: AtomicBool,
}

#[tauri::command]
fn ready(window: WebviewWindow) -> tauri::Result<bool> {
    menu(&window)?;
    activity::install(&window)?;
    Ok(verifying())
}

// Keep the hit test responsive near the pet; avoid waking at drag
// frequency for a pointer on another screen or elsewhere on the desktop.
fn pointer_hz(p: NSPoint, size: NSSize, low: bool, dragging: bool) -> f64 {
    if dragging {
        return 60.;
    }
    let far = p.x < -80. || p.y < -80. || p.x > size.width + 80. || p.y > size.height + 80.;
    match (far, low) {
        (true, true) => 6.,
        (true, false) => 10.,
        (false, true) => 24.,
        (false, false) => 30.,
    }
}

fn start_pointer_timer(window: WebviewWindow) {
    if window
        .state::<Controls>()
        .sampling
        .swap(true, Ordering::Relaxed)
    {
        return;
    }
    let callback = RcBlock::new(move |timer: NonNull<NSTimer>| {
        // SAFETY: the run loop passes its own live timer.
        let timer = unsafe { timer.as_ref() };
        let controls = window.state::<Controls>();
        if controls.paused.load(Ordering::Relaxed) {
            controls.sampling.store(false, Ordering::Relaxed);
            timer.invalidate();
            return;
        }
        let Ok(win) = native(&window) else {
            // A transient lookup failure after wake must not leave sampling
            // set forever with no live timer to restore click-through.
            timer.setFireDate(&NSDate::dateWithTimeIntervalSinceNow(0.5));
            return;
        };
        let buttons = NSEvent::pressedMouseButtons();
        let p = win.mouseLocationOutsideOfEventStream();
        let size = win.frame().size;
        let hz = pointer_hz(
            p,
            size,
            controls.low.load(Ordering::Relaxed),
            buttons & 1 != 0
                && window
                    .state::<Mutex<Pointer>>()
                    .lock()
                    .unwrap()
                    .grab
                    .is_some(),
        );
        sample_pointer(&window, &win, p, buttons);
        timer.setFireDate(&NSDate::dateWithTimeIntervalSinceNow(1. / hz));
    });
    // SAFETY: only captures a thread-safe Tauri handle. Schedule on main loop.
    unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(1. / 60., true, &callback) };
}

// WKWebView can report a constant screenX/screenY for this accessory
// window. Measure the real native origin for the movement self-test.
#[tauri::command]
fn verify_origin(window: WebviewWindow) -> tauri::Result<Option<(f64, f64)>> {
    if !verifying() {
        return Ok(None);
    }
    let origin = native(&window)?.frame().origin;
    Ok(Some((origin.x, origin.y)))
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
        result["restored"] = (win.isVisible()
            && window.state::<Controls>().toggle.text().ok().as_deref() == Some("隐藏桌宠"))
        .into();
        result["tray"] = window.app_handle().tray_by_id("pet").is_some().into();
    }
    let check_dsh = std::env::args().any(|arg| arg == "--verify-dsh");
    let ok = result["ok"] == true
        && (!check_dsh || result["liveDSH"] == true)
        && result["transparent"] == true
        && result["key"] == false
        && result["restored"] == true
        && result["tray"] == true;
    result["ok"] = ok.into();
    println!("WEBVIEW_TEST {result}");
    window.app_handle().exit(if ok { 0 } else { 1 });
}

// Run only on the AppKit main thread. User intent is distinct from a
// temporarily occluded window or a Space that isn't currently visible.
fn set_hidden(window: &WebviewWindow, hidden: bool) -> tauri::Result<()> {
    let controls = window.state::<Controls>();
    let changed = {
        let mut state = controls.activity.lock().unwrap();
        if hidden {
            state.pending = None;
        }
        std::mem::replace(&mut state.hidden, hidden) != hidden
    };
    if changed {
        controls.toggle.set_text(if hidden {
            "显示桌宠"
        } else {
            "隐藏桌宠"
        })?;
    }
    activity::refresh(window, 11)
}

fn reveal(window: &WebviewWindow) {
    // A reopen received before ready() is satisfied by the initial show.
    if window.try_state::<Controls>().is_some() {
        let _ = set_hidden(window, false);
    }
}

fn menu_action(window: &WebviewWindow, id: &str) -> tauri::Result<()> {
    match id {
        "quit" => window.app_handle().exit(0),
        "toggle" => {
            let hidden = window.state::<Controls>().activity.lock().unwrap().hidden;
            set_hidden(window, !hidden)?;
        }
        "settings" | "updates" | "home" => {
            window.state::<Controls>().activity.lock().unwrap().pending = Some(match id {
                "settings" => "window.dispatchEvent(new Event('fam-settings'))",
                "updates" => "window.dispatchEvent(new Event('fam-updates'))",
                _ => "window.dispatchEvent(new Event('fam-home'))",
            });
            set_hidden(window, false)?;
        }
        _ => {}
    }
    Ok(())
}

// Exercise the same handlers as the menu without sending global mouse events.
// An ordered-out WKWebView can suspend timers, so wake from the native side.
#[tauri::command]
fn verify_menu(window: WebviewWindow, via: String) -> tauri::Result<Option<bool>> {
    // Default self-tests stay offline. Only this explicit flag exercises
    // GitHub through the real menu action and WKWebView networking.
    if verifying() && via == "updates" && std::env::args().any(|a| a == "--verify-updates") {
        menu_action(&window, "updates")?;
        return Ok(Some(true));
    }
    if !verifying()
        || !matches!(
            via.as_str(),
            "toggle" | "settings" | "home" | "sleep" | "launch" | "reopen"
        )
    {
        return Ok(None);
    }
    if !matches!(via.as_str(), "toggle" | "settings" | "home" | "sleep")
        && window.try_state::<Instance>().is_none()
    {
        return Ok(None);
    }
    let win = native(&window)?;
    let toggle = &window.state::<Controls>().toggle;
    let visible = win.isVisible() && toggle.text()? == "隐藏桌宠";
    let hidden = if via == "sleep" {
        window.state::<Mutex<Pointer>>().lock().unwrap().grab = Some(NSPoint::new(0., 0.));
        activity::simulate_sleep(false);
        true
    } else {
        menu_action(&window, "toggle")?;
        !win.isVisible() && toggle.text()? == "显示桌宠"
    };
    let wake = window.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(450));
        let stopped = !wake.state::<Controls>().sampling.load(Ordering::Relaxed);
        println!("MENU_TEST {via} pointer_stopped={stopped}");
        match via.as_str() {
            "sleep" => {
                let _ = wake.run_on_main_thread(|| activity::simulate_sleep(true));
            }
            "launch" | "reopen" => {
                let Ok(exe) = std::env::current_exe() else {
                    return;
                };
                if via == "launch" {
                    let _ = std::process::Command::new(&exe).status();
                } else if let Some(bundle) = exe
                    .ancestors()
                    .nth(3)
                    .filter(|p| p.extension().is_some_and(|ext| ext == "app"))
                {
                    let _ = std::process::Command::new("/usr/bin/open")
                        .arg("-g")
                        .arg(bundle)
                        .status();
                }
            }
            _ => {
                let w = wake.clone();
                let _ = wake.run_on_main_thread(move || {
                    let _ = menu_action(&w, &via);
                });
            }
        }
    });
    Ok(Some(visible && hidden))
}

fn menu(window: &WebviewWindow) -> tauri::Result<()> {
    let app = window.app_handle();
    let item = |id, label| MenuItem::with_id(app, id, label, true, None::<&str>);
    let toggle = item("toggle", "隐藏桌宠")?;
    let settings = item("settings", "设置…")?;
    let updates = item("updates", "检查更新")?;
    let home = item("home", "归位")?;
    let quit = item("quit", "退出梵·醺儿")?;
    let sep = PredefinedMenuItem::separator(app)?;
    let menu = Menu::with_items(app, &[&toggle, &settings, &updates, &home, &sep, &quit])?;
    app.manage(Controls {
        toggle,
        activity: Mutex::new(activity::State::default()),
        paused: AtomicBool::new(false),
        low: AtomicBool::new(false),
        sampling: AtomicBool::new(false),
    });
    let win = window.clone();
    TrayIconBuilder::with_id("pet")
        .icon(app.default_window_icon().expect("Missing icon").clone())
        .tooltip("梵·醺儿")
        .menu(&menu)
        .on_menu_event(move |_, event| {
            let id = event.id().as_ref().to_owned();
            let window = win.clone();
            let _ = win.run_on_main_thread(move || {
                if let Err(e) = menu_action(&window, &id) {
                    eprintln!("Menu action failed: {e}");
                }
            });
        })
        .build(app)?;
    Ok(())
}

pub fn run() {
    let instance = if !verifying() || std::env::args().any(|arg| arg == "--verify-instance") {
        match Instance::start() {
            Ok(Some(owner)) => Some(owner),
            Ok(None) => return,
            Err(e) => {
                eprintln!("Cannot claim desktop instance: {e}");
                return;
            }
        }
    } else {
        None
    };
    tauri::Builder::default()
        .activate_ignoring_other_apps(false)
        .manage(Mutex::new(Vec::<Region>::new()))
        .manage(Mutex::new(Pointer::default()))
        .manage(Mutex::new(codex::Monitor::new()))
        .manage(presence::Feed::default())
        .setup(move |app| {
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            let window =
                tauri::WebviewWindowBuilder::from_config(app, &app.config().app.windows[0])?
                    .build()?;
            let win = native(&window)?;
            win.setHasShadow(false);
            win.setCollectionBehavior(
                Behavior::CanJoinAllSpaces | Behavior::FullScreenNone | Behavior::IgnoresCycle,
            );
            if let Some((owner, listener)) = instance {
                app.manage(owner);
                Instance::listen(listener, window.clone())?;
            }
            if !verifying() || std::env::args().any(|arg| arg == "--verify-dsh") {
                match presence::macos::start(app.state::<presence::Feed>().inner().clone()) {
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
            scoot_path,
            scoot_frame,
            open_release,
            drag,
            report,
            play_current,
            verify_input,
            verify_origin,
            verify_menu,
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
            if let tauri::RunEvent::Reopen { .. } = event {
                if let Some(window) = app.get_webview_window("main") {
                    reveal(&window);
                }
            }
            if let tauri::RunEvent::Exit = event {
                activity::stop();
                if let Some(instance) = app.try_state::<Instance>() {
                    instance.cleanup();
                }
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
    fn scoot_round_trip_stays_on_negative_display_in_points() {
        let area = rect(-1920., -200., 1920., 1050.);
        let frame = rect(-700., -190., 690., 672.);
        let left = route(area, frame, 165.).unwrap();
        assert_eq!(left, (-700., -190., -1910., 1., false));
        let other = rect(left.2, left.1, 690., 672.);
        let right = route(area, other, -165.).unwrap();
        assert_eq!(right, (-1910., -190., -700., 1., true));
        // Same native window, pet on opposite sides of the midpoint.
        let middle = rect(-1305., 0., 690., 672.);
        assert!(route(area, middle, -165.).unwrap().4);
        assert!(!route(area, middle, 165.).unwrap().4);
    }

    #[test]
    fn scoot_respects_dock_and_small_work_areas() {
        let area = rect(64., 40., 670., 640.);
        // A narrow screen leaves only the in-window portion of the route.
        assert_eq!(route(area, area, 155.), Some((64., 40., 64., 1., false)));
        let dragged = rect(40., 50., 600., 640.);
        assert_eq!(
            route(area, dragged, -100.),
            Some((64., 40., 124., 1., true))
        );
        assert!(route(area, rect(0., 0., 690., 672.), 165.).is_none());
    }

    #[test]
    fn pointer_rate_keeps_drag_responsive() {
        let size = NSSize::new(720., 680.);
        let far = NSPoint::new(-800., 200.);
        assert_eq!(pointer_hz(far, size, true, true), 60.);
        assert_eq!(pointer_hz(far, size, true, false), 6.);
        assert_eq!(
            pointer_hz(NSPoint::new(100., 200.), size, false, false),
            30.
        );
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
