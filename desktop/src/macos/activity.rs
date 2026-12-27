// AppKit delivers all changes on its main queue. Keep independent pause causes:
// a display wake must not unhide the pet during system sleep or fullscreen.
use super::{native, start_pointer_timer, Controls, Pointer};
use block2::{Block, RcBlock};
use objc2_app_kit::NSWindow;
use std::{
    sync::atomic::Ordering::Relaxed,
    time::{Duration, Instant},
};
use tauri::{Manager, WebviewWindow};

unsafe extern "C" {
    fn fam_watch_activity(pet: *const NSWindow, callback: *mut Block<dyn Fn(u32)>);
    fn fam_stop_activity();
    fn fam_defer_checks(defer: bool);
    fn fam_low_power() -> bool;
    fn fam_fullscreen(pet: *const NSWindow) -> i32;
    fn fam_test_sleep(wake: bool);
}

#[derive(Default)]
pub(super) struct State {
    pub hidden: bool,
    sleeping: bool,
    display_off: bool,
    inactive: bool,
    covered: bool,
    pub pending: Option<&'static str>,
    last_check: Option<Instant>,
    relayout: bool,
}

impl State {
    fn observe(&mut self, event: u32) {
        match event {
            1 => self.sleeping = true,
            2 => self.sleeping = false,
            3 => self.display_off = true,
            4 => self.display_off = false,
            5 => self.inactive = true,
            6 => self.inactive = false,
            _ => {}
        }
    }

    fn unavailable(&self) -> bool {
        self.hidden || self.sleeping || self.display_off || self.inactive
    }

    fn paused(&self) -> bool {
        self.unavailable() || self.covered
    }
}

pub(super) fn install(window: &WebviewWindow) -> tauri::Result<()> {
    let win = native(window)?;
    let handle = window.clone();
    let callback = RcBlock::new(move |event: u32| {
        if let Err(e) = refresh(&handle, event) {
            eprintln!("Activity change failed: {e}");
        }
    });
    // SAFETY: the observers copy the block and only invoke it on the main
    // queue. The window is owned by Tauri for the observer lifetime.
    unsafe { fam_watch_activity(&*win, RcBlock::as_ptr(&callback)) };
    refresh(window, 10)
}

pub(super) fn stop() {
    // SAFETY: invoked during application exit on the main thread.
    unsafe { fam_stop_activity() };
}

pub(super) fn simulate_sleep(wake: bool) {
    if crate::verifying() {
        // SAFETY: posts only an in-process notification on the main thread.
        unsafe { fam_test_sleep(wake) };
    }
}

pub(super) fn refresh(window: &WebviewWindow, event: u32) -> tauri::Result<()> {
    let controls = window.state::<Controls>();
    let win = native(window)?;
    if matches!(event, 9 | 10) {
        // SAFETY: reads NSProcessInfo on the main thread.
        let low = unsafe { fam_low_power() };
        controls.low.store(low, Relaxed);
        window.eval(format!(
            "window.dispatchEvent(new CustomEvent('fam-power',{{detail:{low}}}))"
        ))?;
    }
    let wake = matches!(event, 2 | 4 | 6);
    let (pause, pending, fullscreen, relayout) = {
        let mut state = controls.activity.lock().unwrap();
        let was_unavailable = state.unavailable();
        state.observe(event);
        state.relayout |= wake || event == 8;
        if was_unavailable != state.unavailable() || event == 11 {
            // SAFETY: AppKit timer on the main thread. No fallback wakeups
            // while manually hidden, asleep or in another user session.
            unsafe { fam_defer_checks(state.unavailable()) };
        }
        if !state.unavailable() {
            // Coalesce bursts during a Space transition. A slower fallback
            // handles borderless windows changing size in the same Space.
            let min_ms = match event {
                0 if controls.low.load(Relaxed) => 3200,
                7 => 100,
                _ => 0,
            };
            if state
                .last_check
                .is_some_and(|t| t.elapsed() < Duration::from_millis(min_ms))
            {
                return Ok(());
            }
            state.last_check = Some(Instant::now());
            // SAFETY: valid NSWindow on the main thread. Missing display
            // metadata after wake is transient; retry on the next tick.
            match unsafe { fam_fullscreen(&*win) } {
                0 => state.covered = false,
                1 => state.covered = true,
                _ if event == 10 => state.covered = false,
                _ => return Ok(()),
            }
        }
        let pause = state.paused();
        let pending = if pause { None } else { state.pending.take() };
        let relayout = !pause && std::mem::take(&mut state.relayout);
        (pause, pending, state.covered, relayout)
    };
    let changed = controls.paused.swap(pause, Relaxed) != pause;
    if changed || wake || event == 10 {
        *window.state::<std::sync::Mutex<Pointer>>().lock().unwrap() = Pointer::default();
        win.setIgnoresMouseEvents(true);
    }
    if pause && changed {
        window.set_focusable(false)?;
        window.eval("window.dispatchEvent(new Event('fam-pause'))")?;
        win.orderOut(None);
    } else if !pause {
        if changed || wake || matches!(event, 10 | 11) {
            win.orderFrontRegardless();
            start_pointer_timer(window.clone());
        }
        if changed {
            window.eval("window.dispatchEvent(new Event('fam-resume'))")?;
        }
        if relayout {
            window.eval("window.dispatchEvent(new Event('fam-recover'))")?;
        }
        if let Some(script) = pending {
            window.eval(script)?;
        }
    }
    if changed && (crate::verifying() || std::env::args().any(|a| a == "--trace-activity")) {
        println!("PET_ACTIVITY paused={pause} fullscreen={fullscreen} event={event}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn independent_sleep_display_and_fullscreen() {
        let mut state = State::default();
        state.observe(1);
        state.observe(3);
        state.observe(2);
        assert!(state.paused());
        state.covered = true;
        state.observe(4);
        assert!(state.paused());
        state.covered = false;
        assert!(!state.paused());
        state.observe(5);
        state.hidden = true;
        state.observe(6);
        assert!(state.paused());
        state.observe(1);
        state.observe(2);
        assert!(state.paused());
        state.hidden = false;
        assert!(!state.paused());
    }
}
