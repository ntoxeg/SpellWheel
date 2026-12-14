//! Slows the game down while a wheel is open.
//!
//! The slowdown has to be requested again on every tick: [apply] runs after every tick, and if that
//! tick didn't [request] anything (it returned early, panicked, or the player is in a menu, loading
//! or dead), the original speed is restored on the spot, or once the game is unpaused if something
//! else paused it.
//!
//! The camera and the cursor need no special care. The camera is already suppressed while a wheel is
//! open, and the cursor is read from Windows, which doesn't care about the game's speed. The camera
//! is free again as soon as the wheel closes, so also during the ease-out, while the game is still
//! slightly slowed.

use crate::await_seamless::is_seamless_coop_active;
use crate::debugging::run_once;
use crate::in_menus;
use crate::io::is_event_action_held;
use crate::rendering::render_hook::ItemWheelData;
use crate::rendering::wheel_renderer::WheelType;
use crate::settings::Settings;
use crate::sync::MutexExt;
use eldenring::cs::{CSFlipper, WorldChrMan};
use fromsoftware_shared::FromStatic;
use lazy_static::lazy_static;
use std::sync::{Mutex, TryLockError};
use std::time::Instant;

const MIN_FACTOR: f32 = 0.01;
/// Anything above this means that we're most likely not reading the game speed at all
const MAX_PLAUSIBLE_SPEED: f32 = 100.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Request {
    /// Slow down to this game speed. Opening a wheel eases towards it, but switching directly between
    /// two factors is instant.
    Slow(f32),
    /// Ease back to the original game speed
    Release,
}

struct Active {
    original: f32,
    written: f32,
    target: f32,
    /// 0 is the original speed, 1 is the target speed
    progress: f32,
    last_step: Instant,
}

#[derive(Default)]
struct Slowdown {
    active: Option<Active>,
}

lazy_static!(
    static ref REQUEST: Mutex<Option<Request>> = Mutex::new(None);
    static ref SLOWDOWN: Mutex<Slowdown> = Mutex::new(Slowdown::default());
);

fn is_plausible(speed: f32) -> bool {
    speed > 0.0 && speed <= MAX_PLAUSIBLE_SPEED
}

impl Slowdown {
    /// Advances the slowdown and returns the game speed to write, if it has to change.
    /// `ease` is in real seconds. No request means that the original speed is restored immediately, or as
    /// soon as the game is unpaused if something else paused it.
    fn step(&mut self, current: f32, request: Option<Request>, ease: f32, now: Instant) -> Option<f32> {
        let mut active = match (self.active.take(), request) {
            (Some(active), _) => active,
            (None, Some(Request::Slow(_))) => Active {
                original: current,
                written: current,
                target: current,
                progress: 0.0,
                last_step: now,
            },
            (None, _) => return None,
        };

        let changed = current.to_bits() != active.written.to_bits();
        // Something else paused the game. It may have saved the speed that we wrote, in which case only we
        // know the original one, so wait until the game gets unpaused
        if changed && current == 0.0 {
            if !matches!(request, Some(Request::Slow(_))) {
                active.progress = 0.0;
            }
            active.last_step = now;
            self.active = Some(active);
            return None;
        }
        // Something else changed the speed, so that's what has to be restored now
        if changed {
            active.original = current;
        }
        if !is_plausible(active.original) {
            return None;
        }
        // The new original speed may be below the target, and releasing must not speed the game up
        active.target = active.target.min(active.original);

        let elapsed = now.saturating_duration_since(active.last_step).as_secs_f32();
        let delta = if ease > 0.0 { elapsed / ease } else { 1.0 };
        active.last_step = now;

        match request {
            Some(Request::Slow(factor)) => {
                let factor = if factor.is_finite() { factor.clamp(MIN_FACTOR, 1.0) } else { 1.0 };
                active.target = factor.min(active.original);
                active.progress = (active.progress + delta).min(1.0);
            }
            Some(Request::Release) => active.progress = (active.progress - delta).max(0.0),
            None => active.progress = 0.0,
        }

        let t = active.progress * active.progress * (3.0 - 2.0 * active.progress);
        let speed = active.original * (1.0 - t) + active.target * t;

        let is_done = active.progress == 0.0 && !matches!(request, Some(Request::Slow(_)));
        if !is_done {
            active.written = speed;
            self.active = Some(active);
        }

        (speed.to_bits() != current.to_bits()).then_some(speed)
    }

    fn write(&mut self, request: Option<Request>, ease: f32) {
        let Ok(flipper) = (unsafe { CSFlipper::instance_mut() }) else {
            return;
        };

        let current = flipper.game_speed;
        // 0.0 means that another mod paused the game, which must not use up the only warning
        let is_invalid = current != 0.0 && !is_plausible(current);
        if self.active.is_none() && matches!(request, Some(Request::Slow(_))) && is_invalid {
            run_once!("implausible game speed" => {
                tracing::warn!("Not slowing the game down: {current} doesn't look like a valid game speed");
            });
        }
        if let Some(speed) = self.step(current, request, ease, Instant::now()) {
            flipper.game_speed = speed;
        }
    }
}

fn is_player_alive() -> bool {
    unsafe { WorldChrMan::instance() }.ok()
        .and_then(|world_chr_man| world_chr_man.main_player.as_ref())
        .is_some_and(|player| player.chr_ins.modules.data.hp > 0)
}

/// Everything apart from the wheel and the settings that decides whether to slow the game down
struct Gates {
    in_menus: bool,
    player_alive: bool,
    seamless_loaded: bool,
    wheel_has_items: bool,
    event_action_held: bool,
}

fn decide(wheel_type: WheelType, settings: &Settings, is_active: bool, gates: Gates) -> Option<Request> {
    // Slowing down only one of the players would desync a co-op session
    if !settings.slowdown_enabled || gates.in_menus || !gates.player_alive || gates.seamless_loaded {
        return None;
    }
    let factor = match wheel_type {
        // Nothing is drawn for an empty wheel, so it counts as closed
        _ if !gates.wheel_has_items => None,
        WheelType::Spells => Some(settings.slowdown_factor),
        WheelType::QuickItems => Some(settings.item_slowdown_factor.unwrap_or(settings.slowdown_factor)),
        WheelType::None => None,
    };
    match factor {
        // Most likely using a pouch item, which also opens the wheel if the switch key is an arrow key
        Some(_) if gates.event_action_held && !is_active => None,
        Some(factor) => Some(Request::Slow(factor)),
        None => is_active.then_some(Request::Release),
    }
}

/// Requests a slowdown for the current tick if `wheel_type` is an open wheel.
pub fn request(wheel_type: WheelType, settings: &Settings) {
    let is_active = SLOWDOWN.lock_or_recover().active.is_some();
    // decide() checks the setting too, since that's what stops an active slowdown if it gets disabled
    if !is_active && (wheel_type == WheelType::None || !settings.slowdown_enabled) {
        return;
    }
    let gates = Gates {
        in_menus: in_menus(),
        player_alive: is_player_alive(),
        seamless_loaded: is_seamless_coop_active(),
        wheel_has_items: ItemWheelData::get(|data| match wheel_type {
            WheelType::Spells => !data.spells.is_empty(),
            WheelType::QuickItems => !data.quick_items.is_empty(),
            WheelType::None => false,
        }),
        // Only matters for starting, so don't read the bindings again on every tick
        event_action_held: !is_active && is_event_action_held(),
    };
    *REQUEST.lock_or_recover() = decide(wheel_type, settings, is_active, gates);
}

/// Applies what the last tick requested. Must be called after every tick, even if it failed.
pub fn apply() {
    let request = REQUEST.lock_or_recover().take();
    let mut slowdown = SLOWDOWN.lock_or_recover();
    if slowdown.active.is_none() && !matches!(request, Some(Request::Slow(_))) {
        return;
    }
    slowdown.write(request, Settings::read_or_default().slowdown_ease_time);
}

/// Restores the original game speed when the DLL gets unloaded.
pub fn restore_on_unload() {
    // Waiting for another thread while unloading could deadlock
    let mut slowdown = match SLOWDOWN.try_lock() {
        Ok(slowdown) => slowdown,
        Err(TryLockError::Poisoned(err)) => err.into_inner(),
        Err(TryLockError::WouldBlock) => return,
    };
    if slowdown.active.is_some() {
        slowdown.write(None, 0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::offset_of;
    use std::time::Duration;

    /// Stands in for the game: holds the speed and a clock that only moves when told to
    struct Game {
        speed: f32,
        now: Instant,
        slowdown: Slowdown,
    }

    impl Game {
        fn new(speed: f32) -> Self {
            Self { speed, now: Instant::now(), slowdown: Slowdown::default() }
        }

        /// Advances the clock by `secs`, then steps
        fn step(&mut self, secs: f32, request: Option<Request>, ease: f32) -> f32 {
            self.now += Duration::from_secs_f32(secs);
            if let Some(speed) = self.slowdown.step(self.speed, request, ease, self.now) {
                self.speed = speed;
            }
            self.speed
        }

        fn is_active(&self) -> bool {
            self.slowdown.active.is_some()
        }
    }

    const SLOW: Option<Request> = Some(Request::Slow(0.25));
    const RELEASE: Option<Request> = Some(Request::Release);

    #[test]
    fn game_speed_offset() {
        // Game version 2.7.2
        assert_eq!(offset_of!(CSFlipper, game_speed), 0x2CC);
    }

    #[test]
    fn instant_without_ease() {
        let mut game = Game::new(1.0);
        assert_eq!(game.step(0.0, SLOW, 0.0), 0.25);
        assert_eq!(game.step(0.016, SLOW, 0.0), 0.25);
        assert_eq!(game.step(0.016, RELEASE, 0.0), 1.0);
        assert!(!game.is_active());
    }

    #[test]
    fn restores_previous_speed_exactly() {
        for original in [1.3_f32, 0.7, 2.0, 0.1 + 0.2] {
            for ease in [0.0, 0.1] {
                let mut game = Game::new(original);
                for _ in 0..20 {
                    game.step(0.013, SLOW, ease);
                }
                assert_eq!(game.speed, 0.25);
                for _ in 0..20 {
                    game.step(0.013, RELEASE, ease);
                }
                assert_eq!(game.speed.to_bits(), original.to_bits());
                assert!(!game.is_active());
            }
        }
    }

    #[test]
    fn eases_in_and_out() {
        let mut game = Game::new(1.0);
        assert_eq!(game.step(0.0, SLOW, 1.0), 1.0);
        let quarter = game.step(0.25, SLOW, 1.0);
        assert!(quarter < 1.0);
        assert!((game.step(0.25, SLOW, 1.0) - 0.625).abs() < 1e-4);
        assert_eq!(game.step(0.6, SLOW, 1.0), 0.25);

        assert!((game.step(0.5, RELEASE, 1.0) - 0.625).abs() < 1e-4);
        assert!(game.is_active());
        assert_eq!(game.step(0.6, RELEASE, 1.0), 1.0);
        assert!(!game.is_active());
    }

    #[test]
    fn reverses_mid_ease() {
        let mut game = Game::new(1.0);
        game.step(0.0, SLOW, 1.0);
        let halfway = game.step(0.5, SLOW, 1.0);
        let releasing = game.step(0.1, RELEASE, 1.0);
        assert!(releasing > halfway && releasing < 1.0);
        assert!((game.step(0.1, SLOW, 1.0) - halfway).abs() < 1e-4);
    }

    #[test]
    fn no_request_restores_immediately() {
        for secs in [0.5, 2.0] {
            let mut game = Game::new(1.0);
            game.step(0.0, SLOW, 1.0);
            assert!(game.step(secs, SLOW, 1.0) < 1.0);
            assert_eq!(game.step(0.0, None, 1.0), 1.0);
            assert!(!game.is_active());
        }

        // While easing out
        let mut game = Game::new(1.0);
        game.step(0.0, SLOW, 0.0);
        assert!(game.step(0.5, RELEASE, 1.0) < 1.0);
        assert_eq!(game.step(0.0, None, 1.0), 1.0);
        assert!(!game.is_active());
    }

    #[test]
    fn does_nothing_when_idle() {
        let mut game = Game::new(1.0);
        for request in [None, RELEASE] {
            assert_eq!(game.slowdown.step(1.0, request, 0.0, game.now), None);
            assert!(!game.is_active());
        }
    }

    #[test]
    fn adopts_external_changes() {
        let mut game = Game::new(1.0);
        game.step(0.0, SLOW, 0.0);
        game.speed = 2.0;
        assert_eq!(game.step(0.016, SLOW, 0.0), 0.25);
        assert_eq!(game.step(0.016, RELEASE, 0.0), 2.0);

        // Must not be overwritten when restoring either
        let mut game = Game::new(1.0);
        game.step(0.0, SLOW, 0.0);
        game.speed = 2.0;
        assert_eq!(game.step(0.016, None, 0.0), 2.0);
        assert!(!game.is_active());
    }

    #[test]
    fn external_change_below_target_while_releasing() {
        let mut game = Game::new(1.0);
        game.step(0.0, SLOW, 0.0);
        assert!(game.step(0.1, RELEASE, 1.0) < 1.0);
        game.speed = 0.1;
        for _ in 0..20 {
            assert!((game.step(0.1, RELEASE, 1.0) - 0.1).abs() < 1e-6);
        }
        assert_eq!(game.speed, 0.1);
        assert!(!game.is_active());
    }

    /// Slowed down from 1.3 to 0.25, and then paused by something else
    fn paused_game() -> Game {
        let mut game = Game::new(1.3);
        assert_eq!(game.step(0.0, SLOW, 0.0), 0.25);
        game.speed = 0.0;
        game
    }

    // What the game gets unpaused to, and what has to be restored then: the other mod either saved the
    // speed that we wrote, or it assumes normal speed
    const UNPAUSED: [(f32, f32); 2] = [(0.25, 1.3), (1.0, 1.0)];

    #[test]
    fn wheel_closed_while_paused() {
        for request in [RELEASE, None] {
            for (unpaused, original) in UNPAUSED {
                let mut game = paused_game();
                for _ in 0..3 {
                    assert_eq!(game.step(0.016, request, 1.0), 0.0);
                    assert!(game.is_active());
                }
                game.speed = unpaused;
                assert_eq!(game.step(0.016, RELEASE, 1.0), original);
                assert!(!game.is_active());
            }
        }
    }

    #[test]
    fn wheel_open_across_pause() {
        for (unpaused, original) in UNPAUSED {
            let mut game = paused_game();
            for _ in 0..3 {
                assert_eq!(game.step(0.016, SLOW, 1.0), 0.0);
                assert!(game.is_active());
            }
            game.speed = unpaused;
            assert_eq!(game.step(0.016, SLOW, 1.0), 0.25);
            assert!(game.step(0.5, RELEASE, 1.0) < original);
            assert_eq!(game.step(0.6, RELEASE, 1.0), original);
            assert!(!game.is_active());
        }
    }

    #[test]
    fn pause_does_not_advance_the_ease() {
        let mut game = Game::new(1.0);
        game.step(0.0, SLOW, 1.0);
        let halfway = game.step(0.5, SLOW, 1.0);
        game.speed = 0.0;
        assert_eq!(game.step(10.0, SLOW, 1.0), 0.0);
        game.speed = halfway;
        assert_eq!(game.step(0.0, SLOW, 1.0), halfway);
        assert_eq!(game.step(0.6, SLOW, 1.0), 0.25);
    }

    #[test]
    fn never_speeds_up() {
        let mut game = Game::new(0.1);
        assert_eq!(game.step(0.0, SLOW, 0.0), 0.1);
        assert_eq!(game.step(0.016, Some(Request::Slow(5.0)), 0.0), 0.1);
        assert_eq!(game.step(0.016, RELEASE, 0.0), 0.1);

        let mut game = Game::new(1.0);
        assert_eq!(game.step(0.0, Some(Request::Slow(5.0)), 0.0), 1.0);
    }

    #[test]
    fn refuses_implausible_speeds() {
        for speed in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -1.0, 1e9] {
            let mut game = Game::new(speed);
            assert_eq!(game.step(0.0, SLOW, 0.0).to_bits(), speed.to_bits());
            assert!(!game.is_active());
        }

        // While slowed down. 0.0 is a pause then
        for speed in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 1e9] {
            let mut game = Game::new(1.0);
            game.step(0.0, SLOW, 0.0);
            game.speed = speed;
            assert_eq!(game.step(0.016, SLOW, 0.0).to_bits(), speed.to_bits());
            assert!(!game.is_active());
        }
    }

    #[test]
    fn survives_invalid_settings() {
        for ease in [f32::NAN, -1.0, f32::NEG_INFINITY] {
            let mut game = Game::new(1.0);
            assert_eq!(game.step(0.0, SLOW, ease), 0.25);
            assert_eq!(game.step(0.016, RELEASE, ease), 1.0);
        }
        for (factor, expected) in [(f32::NAN, 1.0), (f32::INFINITY, 1.0), (-1.0, MIN_FACTOR), (0.0, MIN_FACTOR)] {
            let mut game = Game::new(1.0);
            assert_eq!(game.step(0.0, Some(Request::Slow(factor)), 0.0), expected);
            assert_eq!(game.step(0.016, RELEASE, 0.0), 1.0);
        }
    }

    #[test]
    fn limits_the_factor() {
        // The original speed is above 1.0, so it can't be what limits the factor
        for (factor, expected) in [(5.0, 1.0), (f32::NAN, 1.0), (0.0, 0.01)] {
            let mut game = Game::new(2.0);
            assert_eq!(game.step(0.0, Some(Request::Slow(factor)), 0.0), expected);
        }
    }

    #[test]
    fn switches_between_wheels() {
        let mut game = Game::new(1.0);
        game.step(0.0, SLOW, 0.1);
        assert_eq!(game.step(0.2, SLOW, 0.1), 0.25);
        assert_eq!(game.step(0.016, Some(Request::Slow(0.5)), 0.1), 0.5);
        assert_eq!(game.step(0.2, RELEASE, 0.1), 1.0);
        assert!(!game.is_active());
    }

    /// Nothing is in the way of slowing down
    const GATES: Gates = Gates {
        in_menus: false,
        player_alive: true,
        seamless_loaded: false,
        wheel_has_items: true,
        event_action_held: false,
    };
    const NO_ITEMS: Gates = Gates { wheel_has_items: false, ..GATES };

    fn decide_default(wheel_type: WheelType, is_active: bool, gates: Gates) -> Option<Request> {
        decide(wheel_type, &Settings::default(), is_active, gates)
    }

    #[test]
    fn slows_down_by_the_factor_of_the_wheel() {
        let mut settings = Settings::default();
        settings.slowdown_factor = 0.3;
        for is_active in [false, true] {
            settings.item_slowdown_factor = None;
            assert_eq!(decide(WheelType::Spells, &settings, is_active, GATES), Some(Request::Slow(0.3)));
            assert_eq!(decide(WheelType::QuickItems, &settings, is_active, GATES), Some(Request::Slow(0.3)));

            settings.item_slowdown_factor = Some(0.5);
            assert_eq!(decide(WheelType::Spells, &settings, is_active, GATES), Some(Request::Slow(0.3)));
            assert_eq!(decide(WheelType::QuickItems, &settings, is_active, GATES), Some(Request::Slow(0.5)));
        }
    }

    #[test]
    fn releases_when_the_wheel_closes() {
        assert_eq!(decide_default(WheelType::None, true, NO_ITEMS), RELEASE);
        assert_eq!(decide_default(WheelType::None, false, NO_ITEMS), None);
    }

    #[test]
    fn disabled_setting_requests_nothing() {
        let mut settings = Settings::default();
        settings.slowdown_enabled = false;
        for is_active in [false, true] {
            assert_eq!(decide(WheelType::Spells, &settings, is_active, GATES), None);
            assert_eq!(decide(WheelType::None, &settings, is_active, NO_ITEMS), None);
        }
    }

    // No request means that an active slowdown doesn't even ease out
    #[test]
    fn requests_nothing_in_menus() {
        for is_active in [false, true] {
            assert_eq!(decide_default(WheelType::Spells, is_active, Gates { in_menus: true, ..GATES }), None);
            assert_eq!(decide_default(WheelType::None, is_active, Gates { in_menus: true, ..NO_ITEMS }), None);
        }
    }

    #[test]
    fn requests_nothing_when_dead() {
        for is_active in [false, true] {
            assert_eq!(decide_default(WheelType::Spells, is_active, Gates { player_alive: false, ..GATES }), None);
            assert_eq!(decide_default(WheelType::None, is_active, Gates { player_alive: false, ..NO_ITEMS }), None);
        }
    }

    #[test]
    fn requests_nothing_with_seamless() {
        for is_active in [false, true] {
            assert_eq!(decide_default(WheelType::Spells, is_active, Gates { seamless_loaded: true, ..GATES }), None);
            assert_eq!(decide_default(WheelType::None, is_active, Gates { seamless_loaded: true, ..NO_ITEMS }), None);
        }
    }

    #[test]
    fn empty_wheel_counts_as_closed() {
        for wheel_type in [WheelType::Spells, WheelType::QuickItems] {
            assert_eq!(decide_default(wheel_type, false, NO_ITEMS), None);
            assert_eq!(decide_default(wheel_type, true, NO_ITEMS), RELEASE);
        }
    }

    #[test]
    fn event_action_only_blocks_starting() {
        for wheel_type in [WheelType::Spells, WheelType::QuickItems] {
            assert_eq!(decide_default(wheel_type, false, Gates { event_action_held: true, ..GATES }), None);
            assert_eq!(decide_default(wheel_type, true, Gates { event_action_held: true, ..GATES }), SLOW);
        }
        assert_eq!(decide_default(WheelType::None, true, Gates { event_action_held: true, ..NO_ITEMS }), RELEASE);
    }
}
