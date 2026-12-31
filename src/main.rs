//! water-temp-rgb: colour RGB memory by custom-loop water temperature.
//!
//! Temperature: one register of the Nuvoton NCT6701D hardware monitor (the board's T_Sensor
//! header), read through the PawnIO driver's LpcIO module. Lights: OpenRGB's SDK server.
//! No dependencies beyond the Rust standard library. Must run as administrator.
//!
//!   water-temp-rgb            run forever
//!   water-temp-rgb --once     print the temperature and colour once
//!   water-temp-rgb --demo     sweep 32..52 C without touching the sensor
#![windows_subsystem = "windows"]

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};
use std::sync::Mutex;
use std::ffi::c_void;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::thread::sleep;
use std::time::{Duration, Instant};

// ---------------------------------------------------------------- settings
/// Written next to the executable (as water-temp-rgb.conf) when no config file exists.
/// It is also the source of the built-in defaults.
const DEFAULT_CONFIG: &str = "\
# water-temp-rgb settings. Saved changes apply within a few seconds; no restart needed.
# Lines starting with # are comments. Delete this file to get the defaults back.

# Overall LED brightness, 0.0 to 1.0.
brightness = 0.6

# How quickly the colour follows the water temperature, 0.01 (very slow) to 1.0 (instant).
smoothing = 0.15

# Ripple: a slow wave travelling along each stick. Set depth and hue to 0 for a flat colour.
# Brightness swing, as a fraction of brightness (0 to 0.9).
ripple_depth = 0.25
# Colour swing along the temperature scale, in degrees C.
ripple_hue = 1.5
# Seconds for one wave to pass a LED.
ripple_period = 5
# Wavelength in LEDs (a stick has 10).
ripple_length = 10

# UPS: 1 = while the PC runs on battery, everything switches to a battery display. F1-F12
# become a gauge that empties from the outside toward the middle, green when full through
# yellow to red, while the other rows lose their colour one by one from the bottom. The
# keyboard cannot switch single keys off, so empty keys show white. The memory and mouse
# show the gauge's colour.
ups = 1
# Charge (percent) at which the gauge is fully red. Below it the whole keyboard dims and the
# last two gauge keys blink.
ups_red = 20
# For a preview: pretend to be on battery at this charge, 0 to 100. -1 = off.
ups_test = -1

# Mouse (Logitech PRO 2 LIGHTSPEED): 1 = its logo shows the water colour. The colour is only
# sent when it changes noticeably, to spare the battery.
mouse = 1
mouse_brightness = 1.0

# Keyboard (Keychron Q6 HE). keyboard = 0 leaves the keyboard alone.
keyboard = 1
# Brightness of the white keys (water colour with ripple) and of the black keys (flat, dim).
keyboard_brightness = 0.35
keyboard_black_brightness = 0.12
# Red keys (Esc, Enter, arrows): steady colour and brightness, so the caps stay red.
accent = 255, 140, 60
accent_brightness = 0.5
# Water temperature at which the red keys start pulsing red.
overheat = 47
# Active-profile marker (the F13/F14/F15 key): colour and brightness.
marker = 255, 255, 255
marker_brightness = 0.8
# Colour of W, A, S, D while the joystick profile is active.
stick = 150, 0, 255
# Colour of the flight profile's analog keys (W, A, S, D, Q, E, Space, Left Ctrl) and its marker.
flight = 255, 150, 0
# 1 = W, A, S, D brighten with how far each key is pressed (joystick profile only); 0 = off.
stick_reactive = 1
# How strongly the keys around a pressed stick key take on its colour, 0 to 1 (0 = off).
stick_glow = 0.7
# 1 = every key switches to the `press` colour while Windows sees it held down; 0 = off.
keys_reactive = 1
press = 255, 255, 255
press_brightness = 1.0
# Seconds a key takes to fade back after release (0 = instant).
press_fade = 0.2
# 1 = the F row shows radiator fan speed, mirrored: F1 and F12 light at fan_bar_min percent
# duty, filling inward to F4 and F9 at fan_bar_max. F5-F8 light in the turbo colour while
# turbo cooling is on.
fan_bar = 1
fan_bar_min = 20
fan_bar_max = 80
fan_bar_colour = 255, 255, 255
# 1 = F1-F12 blink red while the pump or the radiator fans read 0 RPM.
fan_alarm = 1
# 1 (or 16) = F16 toggles turbo cooling, 15 = F15 does, for keyboards with no F16; 0 = off.
# While it is on the key pulses in the `turbo` colour.
turbo_key = 1
turbo = 255, 0, 0
# Claude Code activity on the numpad ring (7 8 9 6 3 2 1 4): a light circles while any
# session is working, the ring blinks when one is waiting for you, and it flashes once when
# the last one finishes. Needs the hooks described in the README. 0 = off.
claude = 1
claude_colour = 255, 110, 0
# With Num Lock off, numpad / * - each take one Claude session that is waiting for you or
# has finished: the key glows (swelling if it is waiting), and a tap opens that session in
# the Claude app. With Num Lock on the keys type as usual. 0 = off.
claude_keys = 1
# Where those lights sit, as LED numbers (`--keys` lists every LED of every device by name).
# The ring runs clockwise; the three session keys also need their Windows key codes.
claude_ring = 58, 59, 60, 77, 93, 92, 91, 75
claude_slot_leds = 38, 39, 40
claude_slot_keys = 111, 106, 109
# 1 = unmute the Sound Blaster G3's speaker output when it appears (at login, and when it is
# plugged back in). The G3 reports itself muted every time it powers up. Only the mute is
# cleared, and only in the first seconds after the device appears; the volume is not touched.
unmute_speakers = 0
# 0 = run without the water sensor (no admin rights or driver needed): colours follow
# `fixed_temp`, and turbo, the fan bar and the fan alarm are off. For a PC without a loop.
sensor = 1
fixed_temp = 38
# Keyboard profile to show: -1 = ask the keyboard (follows F13/F14/F15), 0 = none,
# 1, 2 or 3 = force that one. Profile 3 is the joystick profile.
profile = -1
# 1 = F13 and F14 are latching profile switches run by this program: F13 turns the flight
# profile (2) on, F14 the joystick profile (3); pressing the lit one again goes back to
# typing (profile 1). The two keys must send plain F13 and F14 (set in Keychron Launcher),
# not the keyboard's own Profile 1/2/3 codes. 0 = the keyboard's F13/F14/F15 pick 1/2/3.
profile_toggle = 0

# Colour scale: stop = temperature C, red, green, blue (0-255). At least two, coldest first.
# Colours blend smoothly between stops.
stop = 34, 0, 60, 255
stop = 38, 0, 200, 200
stop = 41, 0, 220, 60
stop = 44, 230, 200, 0
stop = 47, 255, 100, 0
stop = 50, 255, 0, 0
";
const POLL: Duration = Duration::from_secs(3);
const FRAME: Duration = Duration::from_millis(100);
/// Loop period while key presses are being followed; the keyboard is redrawn this often
/// only while a key is held or fading.
const TICK: Duration = Duration::from_millis(25);
/// AUXTIN3 on the ASUS ROG STRIX X870-I GAMING WIFI = the T_Sensor header.
const T_SENSOR_REG: u16 = 0x495;
const NUVOTON_CHIP_ID: u64 = 0xD8;
/// Nuvoton global configuration register holding the hardware-monitor I/O space lock.
const IO_SPACE_LOCK_REG: u64 = 0x28;
const IO_SPACE_LOCK_BIT: u64 = 0x10;
const DEVICE_NAME_FILTER: &str = "Vengeance";
const OPENRGB_ADDR: &str = "127.0.0.1:6742";
const PAWNIO_DLL: &str = r"C:\Program Files\PawnIO\PawnIOLib.dll";
const LPCIO_MODULE: &str = r"C:\Program Files\OpenRGB\LpcIO.bin";
/// Mutex other monitoring tools (HWiNFO, LibreHardwareMonitor, ...) use for this bus.
const ISA_MUTEX: &str = r"Global\Access_ISABUS.HTP.Method";

/// The look settings, loaded from the config file.
#[derive(Clone)]
struct Config {
    brightness: f32,
    smoothing: f32,
    ripple_depth: f32,
    ripple_hue: f32,
    ripple_period: f32,
    ripple_length: f32,
    ups: bool,
    ups_red: f32,
    ups_test: f32,
    mouse: bool,
    mouse_brightness: f32,
    keyboard: bool,
    keyboard_brightness: f32,
    keyboard_black_brightness: f32,
    accent: [f32; 3],
    accent_brightness: f32,
    overheat: f32,
    marker: [f32; 3],
    marker_brightness: f32,
    stick: [f32; 3],
    flight: [f32; 3],
    claude: bool,
    claude_colour: [f32; 3],
    claude_keys: bool,
    unmute_speakers: bool,
    claude_ring: Vec<usize>,
    claude_slot_leds: [usize; 3],
    claude_slot_keys: [u32; 3],
    sensor: bool,
    fixed_temp: f32,
    turbo_key: bool,
    turbo_f15: bool,
    fan_bar: bool,
    fan_alarm: bool,
    fan_bar_min: f32,
    fan_bar_max: f32,
    fan_bar_colour: [f32; 3],
    turbo: [f32; 3],
    profile: i8,
    profile_toggle: bool,
    stick_reactive: bool,
    stick_glow: f32,
    keys_reactive: bool,
    press: [f32; 3],
    press_brightness: f32,
    press_fade: f32,
    /// Temperature (C) -> RGB, in rising temperature order.
    stops: Vec<(f32, [f32; 3])>,
}

impl Config {
    fn defaults() -> Config {
        let mut c = Config {
            brightness: 0.0,
            smoothing: 1.0,
            ripple_depth: 0.0,
            ripple_hue: 0.0,
            ripple_period: 1.0,
            ripple_length: 1.0,
            ups: false,
            ups_red: 20.0,
            ups_test: -1.0,
            mouse: false,
            mouse_brightness: 0.0,
            keyboard: false,
            keyboard_brightness: 0.0,
            keyboard_black_brightness: 0.0,
            accent: [0.0; 3],
            accent_brightness: 0.0,
            overheat: 100.0,
            marker: [0.0; 3],
            marker_brightness: 0.0,
            stick: [0.0; 3],
            flight: [0.0; 3],
            claude: false,
            claude_colour: [0.0; 3],
            claude_keys: false,
            unmute_speakers: false,
            claude_ring: Vec::new(),
            claude_slot_leds: [usize::MAX; 3],
            claude_slot_keys: [0; 3],
            sensor: true,
            fixed_temp: 38.0,
            turbo_key: false,
            turbo_f15: false,
            fan_bar: false,
            fan_alarm: false,
            fan_bar_min: 0.0,
            fan_bar_max: 100.0,
            fan_bar_colour: [0.0; 3],
            turbo: [0.0; 3],
            profile: 0,
            profile_toggle: false,
            stick_reactive: false,
            stick_glow: 0.0,
            keys_reactive: false,
            press: [0.0; 3],
            press_brightness: 0.0,
            press_fade: 0.0,
            stops: Vec::new(),
        };
        c.apply(DEFAULT_CONFIG);
        c
    }

    /// Applies `key = value` lines on top of the current values. Returns what was ignored.
    fn apply(&mut self, text: &str) -> Vec<String> {
        let mut warnings = Vec::new();
        let mut stops = Vec::new();
        for (n, raw) in text.lines().enumerate() {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let parsed = line.split_once('=').and_then(|(key, value)| {
                let numbers: Option<Vec<f32>> = value
                    .split(',')
                    .map(|x| x.trim().parse::<f32>().ok().filter(|f| f.is_finite()))
                    .collect();
                Some((key.trim().to_ascii_lowercase(), numbers?))
            });
            let ok = match parsed.as_ref().map(|(k, v)| (k.as_str(), v.as_slice())) {
                Some(("brightness", [v])) => { self.brightness = v.clamp(0.0, 1.0); true }
                Some(("smoothing", [v])) => { self.smoothing = v.clamp(0.01, 1.0); true }
                Some(("ripple_depth", [v])) => { self.ripple_depth = v.clamp(0.0, 0.9); true }
                Some(("ripple_hue", [v])) => { self.ripple_hue = v.clamp(0.0, 10.0); true }
                Some(("ripple_period", [v])) => { self.ripple_period = v.clamp(0.5, 600.0); true }
                Some(("ripple_length", [v])) => { self.ripple_length = v.clamp(1.0, 1000.0); true }
                Some(("keys_reactive", [v])) => { self.keys_reactive = *v != 0.0; true }
                Some(("press_brightness", [v])) => { self.press_brightness = v.clamp(0.0, 1.0); true }
                Some(("press_fade", [v])) => { self.press_fade = v.clamp(0.0, 5.0); true }
                Some(("press", [r, g, b])) => { self.press = [*r, *g, *b].map(|c| c.clamp(0.0, 255.0)); true }
                Some(("stick_glow", [v])) => { self.stick_glow = v.clamp(0.0, 1.0); true }
                Some(("stick_reactive", [v])) => { self.stick_reactive = *v != 0.0; true }
                Some(("ups", [v])) => { self.ups = *v != 0.0; true }
                Some(("ups_red", [v])) => { self.ups_red = v.clamp(1.0, 90.0); true }
                Some(("ups_test", [v])) => { self.ups_test = v.clamp(-1.0, 100.0); true }
                Some(("mouse", [v])) => { self.mouse = *v != 0.0; true }
                Some(("mouse_brightness", [v])) => { self.mouse_brightness = v.clamp(0.0, 1.0); true }
                Some(("keyboard", [v])) => { self.keyboard = *v != 0.0; true }
                Some(("keyboard_brightness", [v])) => { self.keyboard_brightness = v.clamp(0.0, 1.0); true }
                Some(("keyboard_black_brightness", [v])) => { self.keyboard_black_brightness = v.clamp(0.0, 1.0); true }
                Some(("accent_brightness", [v])) => { self.accent_brightness = v.clamp(0.0, 1.0); true }
                Some(("marker_brightness", [v])) => { self.marker_brightness = v.clamp(0.0, 1.0); true }
                Some(("overheat", [v])) => { self.overheat = *v; true }
                Some(("profile_toggle", [v])) => { self.profile_toggle = *v != 0.0; true }
                Some(("profile", [v])) => { self.profile = v.clamp(-1.0, 3.0) as i8; true }
                Some(("accent", [r, g, b])) => { self.accent = [*r, *g, *b].map(|c| c.clamp(0.0, 255.0)); true }
                Some(("marker", [r, g, b])) => { self.marker = [*r, *g, *b].map(|c| c.clamp(0.0, 255.0)); true }
                Some(("fan_alarm", [v])) => { self.fan_alarm = *v != 0.0; true }
                Some(("fan_bar", [v])) => { self.fan_bar = *v != 0.0; true }
                Some(("fan_bar_min", [v])) => { self.fan_bar_min = v.clamp(0.0, 100.0); true }
                Some(("fan_bar_max", [v])) => { self.fan_bar_max = v.clamp(0.0, 100.0); true }
                Some(("fan_bar_colour", [r, g, b])) => { self.fan_bar_colour = [*r, *g, *b].map(|c| c.clamp(0.0, 255.0)); true }
                Some(("claude", [v])) => { self.claude = *v != 0.0; true }
                Some(("claude_ring", v)) if (1..=32).contains(&v.len()) => { self.claude_ring = v.iter().map(|x| *x as usize).collect(); true }
                Some(("claude_slot_leds", [a, b, c])) => { self.claude_slot_leds = [*a, *b, *c].map(|x| x as usize); true }
                Some(("claude_slot_keys", [a, b, c])) => { self.claude_slot_keys = [*a, *b, *c].map(|x| x.clamp(0.0, 255.0) as u32); true }
                Some(("sensor", [v])) => { self.sensor = *v != 0.0; true }
                Some(("fixed_temp", [v])) => { self.fixed_temp = v.clamp(0.0, 100.0); true }
                Some(("unmute_speakers", [v])) => { self.unmute_speakers = *v != 0.0; true }
                Some(("claude_keys", [v])) => { self.claude_keys = *v != 0.0; true }
                Some(("claude_colour", [r, g, b])) => { self.claude_colour = [*r, *g, *b].map(|c| c.clamp(0.0, 255.0)); true }
                Some(("turbo_key", [v])) => { self.turbo_key = *v != 0.0; self.turbo_f15 = *v == 15.0; true }
                Some(("turbo", [r, g, b])) => { self.turbo = [*r, *g, *b].map(|c| c.clamp(0.0, 255.0)); true }
                Some(("flight", [r, g, b])) => { self.flight = [*r, *g, *b].map(|c| c.clamp(0.0, 255.0)); true }
                Some(("stick", [r, g, b])) => { self.stick = [*r, *g, *b].map(|c| c.clamp(0.0, 255.0)); true }
                Some(("stop", [t, r, g, b])) => {
                    stops.push((*t, [*r, *g, *b].map(|c| c.clamp(0.0, 255.0))));
                    true
                }
                _ => false,
            };
            if !ok {
                warnings.push(format!("config line {} ignored: {line}", n + 1));
            }
        }
        if !stops.is_empty() {
            if stops.len() >= 2 && stops.windows(2).all(|w| w[0].0 < w[1].0) {
                self.stops = stops;
            } else {
                warnings.push("config: need at least two stops, coldest first; colour scale unchanged".into());
            }
        }
        warnings
    }

    /// Loads the file, creating it with the defaults when missing.
    fn load(path: &std::path::Path) -> (Config, Vec<String>) {
        let mut config = Config::defaults();
        if !path.exists() {
            let _ = std::fs::write(path, DEFAULT_CONFIG);
        }
        let warnings = match std::fs::read_to_string(path) {
            Ok(text) => config.apply(&text),
            Err(e) => vec![format!("config: {e}")],
        };
        (config, warnings)
    }

    /// Full-brightness colour for temperature `t` on the scale.
    fn scale(&self, t: f32) -> [f32; 3] {
        let stops = &self.stops;
        let mut c = if t <= stops[0].0 { stops[0].1 } else { stops[stops.len() - 1].1 };
        for pair in stops.windows(2) {
            let ((t0, c0), (t1, c1)) = (pair[0], pair[1]);
            if t >= t0 && t <= t1 {
                let f = (t - t0) / (t1 - t0);
                c = [0, 1, 2].map(|i| c0[i] + (c1[i] - c0[i]) * f);
                break;
            }
        }
        c
    }

    fn colour(&self, t: f32) -> [u8; 3] {
        dim(self.scale(t), self.brightness)
    }

    /// Rippled colour at wave position `pos` (in wavelengths), before brightness.
    fn wave(&self, t: f32, seconds: f32, pos: f32) -> [f32; 3] {
        let tau = std::f32::consts::TAU;
        let bright = (tau * (seconds / self.ripple_period - pos)).sin();
        let hue = (tau * (seconds / (self.ripple_period * 1.6) + pos * 0.7)).sin();
        let gain = 1.0 + self.ripple_depth * bright;
        self.scale(t + self.ripple_hue * hue).map(|v| v * gain)
    }

    /// Battery display colour for `percent` charge: green when full, yellow half-way to
    /// `ups_red`, red at and below it.
    fn battery(&self, percent: f32) -> [f32; 3] {
        let f = ((percent - self.ups_red) / (100.0 - self.ups_red)).clamp(0.0, 1.0);
        if f > 0.5 {
            [255.0 * (1.0 - f) * 2.0, 220.0, 0.0]
        } else {
            [255.0, 220.0 * f * 2.0, 0.0]
        }
    }

    /// Brightness factor of the battery display: a slow pulse, a blink once charge is low.
    fn battery_beat(&self, percent: f32, seconds: f32) -> f32 {
        if percent <= self.ups_red {
            if (seconds * 2.0).fract() < 0.5 { 1.0 } else { 0.1 }
        } else {
            0.75 + 0.25 * (std::f32::consts::TAU * seconds / 3.0).sin()
        }
    }

    /// Colour of one memory LED. `led` counts along the stick, `stick` across.
    fn ripple(&self, t: f32, seconds: f32, led: usize, stick: usize) -> [u8; 3] {
        if let Some(percent) = on_battery() {
            return dim(self.battery(percent), self.brightness * self.battery_beat(percent, seconds));
        }
        let pos = led as f32 / self.ripple_length + stick as f32 * 0.25;
        dim(self.wave(t, seconds, pos), self.brightness)
    }

    /// Lays the Claude Code activity lights over a key's usual colour.
    fn claude_lights(&self, mut base: [u8; 3], led: usize, seconds: f32) -> [u8; 3] {
        if !self.claude {
            return base;
        }
        let orange = dim(self.claude_colour, self.marker_brightness);
        let blend = |base: [u8; 3], mix: f32| [0, 1, 2].map(|c| (base[c] as f32 + (orange[c] as f32 - base[c] as f32) * mix) as u8);
        // Waiting for the user: a slow swell.
        let swell = 0.5 - 0.5 * (std::f32::consts::TAU * seconds * 0.9).cos();
        if let Some(place) = self.claude_ring.iter().position(|&k| k == led) {
            // Each of the three looks has its own level that eases in and out, so the ring
            // cross-fades with the key's usual colour and between looks.
            let [working, waiting, done] = [0, 1, 2].map(|i| CLAUDE[i].load(Ordering::Relaxed) as f32 / 255.0);
            // Working: a comet circles, easing in ahead of its head and trailing off behind.
            let keys = self.claude_ring.len() as f32;
            let behind = (seconds * 5.0 - place as f32).rem_euclid(keys);
            let tail = (keys - 1.0).min(3.5).max(0.5);
            let comet = if behind > keys - 1.0 { behind - (keys - 1.0) } else { (1.0 - behind / tail).max(0.0) };
            base = blend(base, (working * comet).max(waiting * swell).max(done));
        }
        if let (true, Some(slot)) = (self.claude_keys, self.claude_slot_leds.iter().position(|&k| k == led)) {
            let level = SLOT_LEVEL[slot].load(Ordering::Relaxed) as f32 / 255.0;
            // A session waiting on the user swells; a finished one glows steadily.
            let waiting = SLOT_KIND[slot].load(Ordering::Relaxed) == 2;
            base = blend(base, level * if waiting { 0.25 + 0.75 * swell } else { 1.0 });
        }
        base
    }

    /// Colour of one LED of a keyboard whose layout the program does not know: the water
    /// colour everywhere, with the Claude Code lights on top.
    fn plain_key(&self, t: f32, seconds: f32, led: usize) -> [u8; 3] {
        self.claude_lights(self.ripple(t, seconds, led, 0), led, seconds)
    }

    /// Colour of one keyboard LED, by its index in the Q6 HE's LED order.
    fn key(&self, t: f32, seconds: f32, led: usize, profile: u8, depth: [f32; 8], pressed: f32) -> [u8; 3] {
        if let Some(percent) = on_battery() {
            // Battery display. The keyboard keeps only each key's hue and saturation and
            // lights every key at one board-wide brightness, so a key sent black shows plain
            // white: "off" below means white. The F row is the gauge: six mirrored pairs, the
            // outermost going white first and F6/F7 last. The other rows keep their usual
            // colours until they go white one by one, bottom row first; all are white at the
            // red threshold, below which the whole board dims (see `KEYBOARD_DIM`) and the
            // middle pair blinks between red and white.
            let base = if (1..=12).contains(&led) {
                let from_centre = if led <= 6 { 6 - led } else { led - 7 } as f32;
                let lit = if from_centre == 0.0 {
                    percent > self.ups_red || (seconds * 2.0).fract() < 0.5
                } else {
                    percent / 100.0 * 6.0 - from_centre > 0.5
                };
                if lit { dim(self.battery(percent), self.marker_brightness) } else { [0, 0, 0] }
            } else {
                let left = ((percent - self.ups_red) / (100.0 - self.ups_red)).clamp(0.0, 1.0);
                let row = KEY_ROWS.iter().rposition(|&start| led >= start).unwrap_or(0) as f32;
                if left * 6.0 > row { self.key_base(t, seconds, led, profile, depth) } else { [0, 0, 0] }
            };
            let target = dim(self.press, self.press_brightness);
            return [0, 1, 2].map(|c| (base[c] as f32 + (target[c] as f32 - base[c] as f32) * pressed.max(0.0)) as u8);
        }
        let mut base = self.key_base(t, seconds, led, profile, depth);
        base = self.claude_lights(base, led, seconds);
        // In the analog profiles the analog keys show their depth instead.
        let analog = self.stick_reactive && analog_keys(profile).iter().any(|k| k.0 == led);
        if pressed <= 0.0 || analog {
            return base;
        }
        let target = dim(self.press, self.press_brightness);
        [0, 1, 2].map(|c| (base[c] as f32 + (target[c] as f32 - base[c] as f32) * pressed) as u8)
    }

    /// Colour of one keyboard LED before the key-press highlight.
    fn key_base(&self, t: f32, seconds: f32, led: usize, profile: u8, depth: [f32; 8]) -> [u8; 3] {
        let tau = std::f32::consts::TAU;
        if KEYS_RED.contains(&led) {
            return if t >= self.overheat {
                dim([255.0, 0.0, 0.0], 0.55 + 0.45 * (tau * seconds).sin())
            } else {
                dim(self.accent, self.accent_brightness)
            };
        }
        let turbo = TURBO_ON.load(Ordering::Relaxed);
        if (1..=12).contains(&led) && self.fan_alarm && FAN_FAULT.load(Ordering::Relaxed) {
            // Pump or radiator fans stopped: the whole F1-F12 row blinks red.
            return dim([255.0, 0.0, 0.0], if (seconds * 2.0).fract() < 0.5 { 1.0 } else { 0.05 });
        }
        if self.fan_bar && (5..=8).contains(&led) && turbo {
            // The middle four keys are the 100% step, lit only by turbo.
            return dim(self.turbo, 0.6 + 0.3 * (tau * seconds / 2.5).sin());
        }
        // Fan-speed bar, mirrored: F1 and F12 light first, then inward to F4 and F9.
        let step = match led {
            1..=4 => Some(led - 1),
            9..=12 => Some(12 - led),
            _ => None,
        };
        if let (true, Some(i)) = (self.fan_bar && FAN_DUTY_KNOWN.load(Ordering::Relaxed), step) {
            let percent = FAN_DUTY.load(Ordering::Relaxed) as f32 / 2.55;
            let span = (self.fan_bar_max - self.fan_bar_min).max(1.0);
            let level = 1.0 + 3.0 * ((percent - self.fan_bar_min) / span).clamp(0.0, 1.0);
            // Steps fill one after another; the one being reached fades in.
            let fill = (level - i as f32).clamp(0.0, 1.0);
            let off = dim(self.scale(t), self.keyboard_black_brightness);
            let lit = dim(self.fan_bar_colour, self.marker_brightness);
            return [0, 1, 2].map(|c| (off[c] as f32 + (lit[c] as f32 - off[c] as f32) * fill) as u8);
        }
        if led == KEY_TURBO - self.turbo_f15 as usize && turbo {
            return dim(self.turbo, 0.6 + 0.3 * (tau * seconds / 2.5).sin());
        }
        // Colour of the active analog profile: flight (2) or joystick (3).
        let analog_colour = if profile == 2 { self.flight } else { self.stick };
        if let Some(i) = analog_keys(profile).iter().position(|k| k.0 == led) {
            let pulse = (tau * seconds / 3.0).sin();
            if !self.stick_reactive {
                return dim(analog_colour, 0.6 + 0.25 * pulse);
            }
            // Resting: a dim slow pulse. Pressed: brighter with depth, whitening near the bottom.
            let d = press(depth[i]);
            let idle = 0.22 + 0.06 * pulse;
            let white = d * d; // pure white at the bottom
            return dim(analog_colour.map(|c| c + (255.0 - c) * white), idle + (1.0 - idle) * d);
        }
        // With latching keys, F13 marks profile 2 and F14 profile 3; typing has no marker.
        let marker = match (self.profile_toggle, profile) {
            (true, 2 | 3) => Some(KEYS_PROFILE[profile as usize - 2]),
            (false, 1..=3) => Some(KEYS_PROFILE[profile as usize - 1]),
            _ => None,
        };
        let marked = marker == Some(led);
        // Num Lock is left alone: the keyboard's firmware draws its own indicator on that key.
        if marked && profile >= 2 {
            // An analog profile's marker pulses in that profile's colour so it is hard to miss.
            let beat = 0.5 + 0.5 * (tau * seconds / 1.2).sin();
            return dim(analog_colour.map(|c| c + (255.0 - c) * 0.25 * beat), 0.3 + 0.7 * beat);
        }
        if marked {
            return dim(self.marker, self.marker_brightness);
        }
        // Keys next to a pressed stick key pick up some of its colour.
        let glow = if profile == 3 && self.stick_reactive {
            let near = (0..4).filter(|&i| STICK_NEIGHBOURS[i].contains(&led));
            self.stick_glow * near.map(|i| press(depth[i])).fold(0.0, f32::max)
        } else {
            0.0
        };
        let lit = |base: [u8; 3]| {
            let target = dim(self.stick.map(|c| c + (255.0 - c) * 0.3), 1.0);
            [0, 1, 2].map(|c| (base[c] as f32 + (target[c] as f32 - base[c] as f32) * glow) as u8)
        };
        if KEYS_BLACK.contains(&led) || KEYS_BLACK_MORE.contains(&led) {
            return lit(dim(self.scale(t), self.keyboard_black_brightness));
        }
        // White keys: the ripple runs left to right, slightly later on each lower row.
        let row = KEY_ROWS.iter().rposition(|&start| led >= start).unwrap_or(0);
        let (start, end) = (KEY_ROWS[row], KEY_ROWS.get(row + 1).copied().unwrap_or(KEY_COUNT));
        let across = (led - start) as f32 / (end - start).max(1) as f32;
        let pos = across * 21.0 / self.ripple_length.max(1.0) * 0.5 + row as f32 * 0.08;
        lit(dim(self.wave(t, seconds, pos), self.keyboard_brightness))
    }
}

/// Press response, 0 to 1: full by half travel, with most of the change in the first
/// millimetre.
fn press(depth: f32) -> f32 {
    (depth * 2.0).clamp(0.0, 1.0).sqrt()
}

/// Board-wide keyboard brightness wanted, in percent of its normal setting; 255 = leave it alone.
static KEYBOARD_DIM: AtomicU8 = AtomicU8::new(255);

/// UPS charge in percent while the PC runs on battery; 255 while on mains power.
static UPS_PERCENT: AtomicU8 = AtomicU8::new(255);

/// The UPS charge if the battery display should be showing.
fn on_battery() -> Option<f32> {
    match UPS_PERCENT.load(Ordering::Relaxed) {
        255 => None,
        percent => Some(percent as f32),
    }
}

fn dim(c: [f32; 3], brightness: f32) -> [u8; 3] {
    c.map(|v| (v * brightness).clamp(0.0, 255.0) as u8)
}

// Keychron Q6 HE (ANSI) LED order as OpenRGB reports it: six rows, left to right.
const KEY_COUNT: usize = 108;
const KEY_ROWS: [usize; 6] = [0, 20, 41, 62, 78, 95];
/// Esc, Enter, Up, Left, Down, Right.
const KEYS_RED: [usize; 6] = [0, 74, 90, 103, 104, 105];
/// F5-F8, the three keys by the knob, `, Backspace, Ins/Home/PgUp, Tab, \, Del/End/PgDn,
/// Caps Lock, both Shifts and the bottom-row modifiers.
const KEYS_BLACK: [usize; 24] = [
    5, 6, 7, 8, 13, 14, 15, 20, 33, 34, 35, 36, 41, 54, 55, 56, 57, 62, 78, 89, 95, 96, 97, 99,
];
const KEYS_BLACK_MORE: [usize; 3] = [100, 101, 102];
/// F13, F14, F15: the keys that select profiles 1, 2 and 3.
const KEYS_PROFILE: [usize; 3] = [16, 17, 18];
/// W, A, S, D.
/// F16: the turbo cooling key (F15, one LED earlier, with `turbo_key = 15`).
const KEY_TURBO: usize = 19;
/// Whether turbo cooling is on.
static TURBO_ON: AtomicBool = AtomicBool::new(false);

/// Analog keys of the joystick profile (3): LED index and matrix (row, column) of W, A, S, D.
const KEYS_STICK: [(usize, (u8, u8)); 4] = [(43, (2, 2)), (63, (3, 1)), (64, (3, 2)), (65, (3, 3))];
/// Analog keys of the flight profile (2): W, A, S, D, Q, E, Space, Left Ctrl.
const KEYS_FLIGHT: [(usize, (u8, u8)); 8] = [
    (43, (2, 2)), (63, (3, 1)), (64, (3, 2)), (65, (3, 3)),
    (42, (2, 1)), (44, (2, 3)), (98, (5, 6)), (95, (5, 0)),
];

/// The keys that are analog in `profile`, in the order their depths are stored.
fn analog_keys(profile: u8) -> &'static [(usize, (u8, u8))] {
    match profile {
        2 => &KEYS_FLIGHT,
        3 => &KEYS_STICK,
        _ => &[],
    }
}
/// Keys around W, A, S and D (same order): 2 3 Q E / Q Caps Shift Z / Z X / E R F X C.
const STICK_NEIGHBOURS: [&[usize]; 4] =
    [&[22, 23, 42, 44], &[42, 62, 78, 79], &[79, 80], &[44, 45, 66, 80, 81]];
/// Windows virtual-key code for each LED's key, in LED order (0 = none). Numpad Enter shares
/// its code with Enter and Fn has none, so those two never light.
#[rustfmt::skip]
const KEY_CODES: [u8; KEY_COUNT] = [
    0x1B, 0x70, 0x71, 0x72, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7A, 0x7B, 0x2C, 0, 0, 0x7C, 0x7D, 0x7E, 0x7F,
    0xC0, 0x31, 0x32, 0x33, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x30, 0xBD, 0xBB, 0x08, 0x2D, 0x24, 0x21, 0x90, 0x6F, 0x6A, 0x6D,
    0x09, 0x51, 0x57, 0x45, 0x52, 0x54, 0x59, 0x55, 0x49, 0x4F, 0x50, 0xDB, 0xDD, 0xDC, 0x2E, 0x23, 0x22, 0x67, 0x68, 0x69, 0x6B,
    0x14, 0x41, 0x53, 0x44, 0x46, 0x47, 0x48, 0x4A, 0x4B, 0x4C, 0xBA, 0xDE, 0x0D, 0x64, 0x65, 0x66,
    0xA0, 0x5A, 0x58, 0x43, 0x56, 0x42, 0x4E, 0x4D, 0xBC, 0xBE, 0xBF, 0xA1, 0x26, 0x61, 0x62, 0x63, 0,
    0xA2, 0x5B, 0xA4, 0x20, 0xA5, 0x5C, 0, 0xA3, 0x25, 0x28, 0x27, 0x60, 0x6E,
];
/// Media keys the F7-F12 positions send in the keyboard's media layer (LED 7 onwards).
const MEDIA_CODES: [u8; 6] = [0xB1, 0xB3, 0xB0, 0xAD, 0xAE, 0xAF];

/// Updates each key's highlight level: 1 while Windows reports it held, fading after release.
/// Key state is only used for the lights; it is never stored or sent anywhere.
fn poll_keys(levels: &mut [f32; KEY_COUNT], fade_step: f32) -> bool {
    let mut any = false;
    for (led, level) in levels.iter_mut().enumerate() {
        // SAFETY: GetAsyncKeyState takes no pointers; the top bit means "currently down".
        let down = |code: u8| code != 0 && unsafe { GetAsyncKeyState(code as i32) } < 0;
        let media = led.checked_sub(7).and_then(|i| MEDIA_CODES.get(i)).copied().unwrap_or(0);
        *level = if down(KEY_CODES[led]) || down(media) { 1.0 } else { (*level - fade_step).max(0.0) };
        any |= *level > 0.0;
    }
    any
}

const KEYBOARD_NAME_FILTER: &str = "Keychron";

fn config_path() -> std::path::PathBuf {
    std::env::current_exe().map(|p| p.with_extension("conf")).unwrap_or_else(|_| "water-temp-rgb.conf".into())
}

fn modified(path: &std::path::Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

// ---------------------------------------------------------------- Windows FFI
type Handle = *mut c_void;

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> Handle;
    fn GetProcAddress(module: Handle, name: *const u8) -> *const c_void;
    fn CreateMutexW(attrs: *const c_void, initial_owner: i32, name: *const u16) -> Handle;
    fn WaitForSingleObject(handle: Handle, ms: u32) -> u32;
    fn ReleaseMutex(handle: Handle) -> i32;
    fn AttachConsole(pid: u32) -> i32;
    fn CreateFileW(name: *const u16, access: u32, share: u32, security: *const c_void,
                   disposition: u32, flags: u32, template: Handle) -> Handle;
    fn WriteFile(file: Handle, data: *const u8, len: u32, written: *mut u32, overlapped: *mut c_void) -> i32;
    fn ReadFile(file: Handle, data: *mut u8, len: u32, read: *mut u32, overlapped: *mut c_void) -> i32;
    fn CloseHandle(handle: Handle) -> i32;
}

#[repr(C)]
struct Guid(u32, u16, u16, [u8; 8]);
/// The device interface class of HID devices.
const HID_CLASS: Guid = Guid(0x4d1e55b2, 0xf16f, 0x11cf, [0x88, 0xcb, 0x00, 0x11, 0x11, 0x00, 0x00, 0x30]);
#[repr(C)]
struct InterfaceData {
    size: u32,
    class: Guid,
    flags: u32,
    reserved: usize,
}
#[repr(C)]
struct Overlapped {
    internal: [usize; 2],
    offset: [u32; 2],
    event: Handle,
}

#[link(name = "setupapi")]
extern "system" {
    fn SetupDiGetClassDevsW(class: *const Guid, enumerator: *const u16, parent: Handle, flags: u32) -> Handle;
    fn SetupDiEnumDeviceInterfaces(set: Handle, device: *const c_void, class: *const Guid, index: u32, data: *mut InterfaceData) -> i32;
    fn SetupDiGetDeviceInterfaceDetailW(set: Handle, data: *const InterfaceData, detail: *mut u8, size: u32, required: *mut u32, device: *mut c_void) -> i32;
    fn SetupDiDestroyDeviceInfoList(set: Handle) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateEventW(attrs: *const c_void, manual: i32, initial: i32, name: *const u16) -> Handle;
    fn GetOverlappedResult(file: Handle, overlapped: *mut Overlapped, transferred: *mut u32, wait: i32) -> i32;
    fn CancelIo(file: Handle) -> i32;
}

#[repr(C)]
#[derive(Default)]
struct PowerStatus {
    ac_line: u8, // 0 = on battery, 1 = on mains, 255 = unknown
    battery_flag: u8,
    battery_percent: u8, // 255 = unknown
    system_flag: u8,
    life_time: u32,
    full_life_time: u32,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetSystemPowerStatus(status: *mut PowerStatus) -> i32;
}

/// UPS charge in percent if Windows reports the PC is running on battery.
fn battery_power() -> Option<u8> {
    let mut status = PowerStatus::default();
    // SAFETY: `status` is a valid, correctly laid out SYSTEM_POWER_STATUS.
    let ok = unsafe { GetSystemPowerStatus(&mut status) } != 0;
    (ok && status.ac_line == 0 && status.battery_percent <= 100).then_some(status.battery_percent)
}

#[link(name = "user32")]
extern "system" {
    fn GetAsyncKeyState(key: i32) -> i16;
    fn GetKeyState(key: i32) -> i16;
    fn RegisterHotKey(window: *mut c_void, id: i32, modifiers: u32, key: u32) -> i32;
    fn UnregisterHotKey(window: *mut c_void, id: i32) -> i32;
    fn PeekMessageW(msg: *mut Msg, window: *mut c_void, min: u32, max: u32, remove: u32) -> i32;
}

#[repr(C)]
struct Msg {
    window: *mut c_void,
    message: u32,
    wparam: usize,
    lparam: isize,
    time: u32,
    point: [i32; 2],
    private: u32,
}


type OpenFn = unsafe extern "system" fn(*mut Handle) -> i32;
type LoadFn = unsafe extern "system" fn(Handle, *const u8, usize) -> i32;
type ExecFn =
    unsafe extern "system" fn(Handle, *const u8, *const u64, usize, *mut u64, usize, *mut usize) -> i32;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

// ---------------------------------------------------------------- sensor
// Fan control registers of the NCT67xx family, per channel (as in LibreHardwareMonitor).
const FAN_MODE_REG: [u16; 7] = [0x102, 0x202, 0x302, 0x802, 0x902, 0xA02, 0xB02];
const FAN_COMMAND_REG: [u16; 7] = [0x109, 0x209, 0x309, 0x809, 0x909, 0xA09, 0xB09];
const FAN_OUTPUT_REG: [u16; 7] = [0x001, 0x003, 0x011, 0x013, 0x015, 0x017, 0x029];
const FAN_COUNT_REG: [u16; 7] = [0x4B0, 0x4B2, 0x4B4, 0x4B6, 0x4B8, 0x4BA, 0x4CC];
/// What turbo cooling drives: (fan channel, duty 0-255). On the ROG STRIX X870-I, channel 0
/// is CHA_FAN (radiator fans) and channel 6 is AIO_PUMP (pump), as shown by `--fans`.
/// An empty list makes the F16 key only light.
const TURBO: &[(usize, u8)] = &[(0, 255), (6, 255)];
/// Fan channel of the radiator fans, for the fan-speed bar (`None` turns the bar off).
const RADIATOR_CHANNEL: Option<usize> = Some(0);
/// Radiator fan duty as last read, 0-255 (meaningful only once `FAN_DUTY_KNOWN` is set).
static FAN_DUTY: AtomicU8 = AtomicU8::new(0);
static FAN_DUTY_KNOWN: AtomicBool = AtomicBool::new(false);
/// Fan channel of the pump, for the fault alarm (`None` turns the alarm off).
const PUMP_CHANNEL: Option<usize> = Some(6);
/// Set while the pump or the radiator fans read 0 RPM.
static FAN_FAULT: AtomicBool = AtomicBool::new(false);

struct Sensor {
    exec: ExecFn,
    pawnio: Handle,
    mutex: Handle,
    base: u16,
}

impl Sensor {
    fn open() -> Result<Sensor, String> {
        // SAFETY: plain Win32 calls with valid, NUL-terminated strings; the function pointers
        // come from PawnIOLib's documented exports and are checked for null before use.
        unsafe {
            let dll = LoadLibraryW(wide(PAWNIO_DLL).as_ptr());
            if dll.is_null() {
                return Err(format!("cannot load {PAWNIO_DLL}"));
            }
            let sym = |name: &[u8]| -> Result<*const c_void, String> {
                let p = GetProcAddress(dll, name.as_ptr());
                if p.is_null() { Err("PawnIOLib export missing".into()) } else { Ok(p) }
            };
            let open: OpenFn = std::mem::transmute(sym(b"pawnio_open\0")?);
            let load: LoadFn = std::mem::transmute(sym(b"pawnio_load\0")?);
            let exec: ExecFn = std::mem::transmute(sym(b"pawnio_execute\0")?);

            let mut pawnio: Handle = std::ptr::null_mut();
            if open(&mut pawnio) != 0 {
                return Err("cannot open PawnIO (not running as administrator?)".into());
            }
            let blob = std::fs::read(LPCIO_MODULE).map_err(|e| format!("{LPCIO_MODULE}: {e}"))?;
            if load(pawnio, blob.as_ptr(), blob.len()) != 0 {
                return Err("PawnIO rejected the LpcIO module".into());
            }
            let mutex = CreateMutexW(std::ptr::null(), 0, wide(ISA_MUTEX).as_ptr());
            let mut s = Sensor { exec, pawnio, mutex, base: 0 };
            s.base = s.locked(|s| s.find_base())?;
            Ok(s)
        }
    }

    fn call(&self, name: &[u8], input: &[u64], want_output: bool) -> Result<u64, String> {
        let (mut out, mut returned) = ([0u64; 1], 0usize);
        // SAFETY: `name` is NUL-terminated, the slices outlive the call and sizes match.
        let hr = unsafe {
            (self.exec)(
                self.pawnio,
                name.as_ptr(),
                input.as_ptr(),
                input.len(),
                out.as_mut_ptr(),
                usize::from(want_output),
                &mut returned,
            )
        };
        if hr != 0 {
            let n = String::from_utf8_lossy(&name[..name.len() - 1]).into_owned();
            return Err(format!("{n} failed: 0x{:08X}", hr as u32));
        }
        Ok(out[0])
    }
    fn inb(&self, port: u16) -> Result<u8, String> {
        Ok(self.call(b"ioctl_pio_inb\0", &[port as u64], true)? as u8)
    }
    fn outb(&self, port: u16, value: u8) -> Result<(), String> {
        self.call(b"ioctl_pio_outb\0", &[port as u64, value as u64], false).map(|_| ())
    }

    /// Runs `f` while holding the cross-process ISA bus mutex.
    fn locked<T>(&mut self, f: impl FnOnce(&mut Sensor) -> Result<T, String>) -> Result<T, String> {
        // SAFETY: `mutex` is a handle we created; 0 = acquired, 0x80 = acquired (abandoned).
        let got = unsafe { WaitForSingleObject(self.mutex, 2000) };
        if got != 0 && got != 0x80 {
            return Err("sensor bus busy".into());
        }
        let r = f(self);
        unsafe { ReleaseMutex(self.mutex) };
        r
    }

    /// Finds the hardware monitor's I/O base via the Super I/O configuration registers.
    fn find_base(&mut self) -> Result<u16, String> {
        for (slot, port) in [(0u64, 0x2Eu16), (1, 0x4E)] {
            self.call(b"ioctl_select_slot\0", &[slot], false)?;
            self.outb(port, 0x87)?; // enter configuration mode
            self.outb(port, 0x87)?;
            let found = (|| -> Result<Option<u16>, String> {
                if self.call(b"ioctl_superio_inb\0", &[0x20], true)? & 0xFF != NUVOTON_CHIP_ID {
                    return Ok(None);
                }
                // After a cold boot the firmware leaves the monitor's I/O space locked (bit 4 of
                // global register 0x28) and every monitor register reads 0xFF. Monitoring tools
                // clear this bit; do the same.
                let options = self.call(b"ioctl_superio_inb\0", &[IO_SPACE_LOCK_REG], true)?;
                if options & IO_SPACE_LOCK_BIT != 0 {
                    self.call(b"ioctl_superio_outb\0", &[IO_SPACE_LOCK_REG, options & !IO_SPACE_LOCK_BIT], false)?;
                }
                self.call(b"ioctl_find_bars\0", &[], false)?;
                self.call(b"ioctl_superio_outb\0", &[0x07, 0x0B], false)?; // hardware-monitor device
                let base = self.call(b"ioctl_superio_inw\0", &[0x60], true)? as u16 & 0xFFF8;
                Ok((base >= 0x100).then_some(base))
            })();
            self.outb(port, 0xAA)?; // leave configuration mode
            if let Some(base) = found? {
                return Ok(base);
            }
        }
        Err("Nuvoton hardware monitor not found".into())
    }

    /// Diagnostic dump: configuration registers and a few raw monitor registers.
    fn probe(&mut self) -> Result<String, String> {
        self.locked(|s| {
            let mut out = format!("base 0x{:04X}\n", s.base);
            for (slot, port) in [(0u64, 0x2Eu16), (1, 0x4E)] {
                s.call(b"ioctl_select_slot\0", &[slot], false)?;
                s.outb(port, 0x87)?;
                s.outb(port, 0x87)?;
                let r = (|| -> Result<String, String> {
                    let sio = |r: u64| s.call(b"ioctl_superio_inb\0", &[r], true).map(|v| v as u8);
                    let id = sio(0x20)?;
                    if id as u64 != NUVOTON_CHIP_ID {
                        return Ok(format!("slot {slot}: chip id 0x{id:02X}\n"));
                    }
                    let (rev, r28, r2f) = (sio(0x21)?, sio(0x28)?, sio(0x2F)?);
                    s.call(b"ioctl_superio_outb\0", &[0x07, 0x0B], false)?;
                    Ok(format!(
                        "slot {slot}: id 0x{id:02X} rev 0x{rev:02X} reg28 0x{r28:02X} reg2F 0x{r2f:02X} \
                         LDN0B: act(30) 0x{:02X} base(60) 0x{:02X}{:02X} alt(64) 0x{:02X}{:02X}\n",
                        sio(0x30)?, sio(0x60)?, sio(0x61)?, sio(0x64)?, sio(0x65)?
                    ))
                })();
                s.outb(port, 0xAA)?;
                out += &r?;
            }
            // Selecting a slot clears the module's allowed-port list, so detect again.
            s.base = s.find_base()?;
            let (index, data) = (s.base + 5, s.base + 6);
            s.outb(index, 0x4E)?;
            let old_bank = s.inb(data)?;
            out += &format!("bank reg 0x{old_bank:02X}\n");
            for reg in [0x027u16, 0x04F, 0x073, 0x409, 0x490, 0x491, 0x495, 0x4A2] {
                s.outb(index, 0x4E)?;
                s.outb(data, (reg >> 8) as u8)?;
                s.outb(index, reg as u8)?;
                out += &format!("reg 0x{reg:03X} = 0x{:02X}\n", s.inb(data)?);
            }
            s.outb(index, 0x4E)?;
            s.outb(data, old_bank)?;
            Ok(out)
        })
    }

    /// Reads the water temperature in degrees C.
    fn read(&mut self) -> Result<Option<f32>, String> {
        let mut raw = self.locked(|s| s.read_raw())?;
        if raw == 0xFF {
            // Locked again (for example after sleep): unlock and retry once.
            raw = self.locked(|s| {
                s.base = s.find_base()?;
                s.read_raw()
            })?;
        }
        if (5..=95).contains(&raw) {
            Ok(Some(raw as f32))
        } else {
            Err(format!("sensor returned implausible value 0x{raw:02X}"))
        }
    }

    /// Reads or (with `write`) writes one banked monitor register, restoring the bank after.
    fn register(&self, reg: u16, write: Option<u8>) -> Result<u8, String> {
        let (index, data) = (self.base + 5, self.base + 6);
        self.outb(index, 0x4E)?; // bank select register
        let old_bank = self.inb(data)?;
        self.outb(data, (reg >> 8) as u8)?;
        self.outb(index, reg as u8)?;
        let value = match write {
            Some(v) => self.outb(data, v).map(|_| v),
            None => self.inb(data),
        };
        self.outb(index, 0x4E)?;
        self.outb(data, old_bank)?;
        value
    }

    /// Speed of one fan channel in RPM (0 = stopped or not connected).
    fn rpm(&self, ch: usize) -> Result<u32, String> {
        let (high, low) = (self.register(FAN_COUNT_REG[ch], None)?, self.register(FAN_COUNT_REG[ch] + 1, None)?);
        let count = (high as u32) << 5 | (low as u32 & 0x1F);
        Ok(if count > 0x15 && count < 0x1FFF { 1_350_000 / count } else { 0 })
    }

    /// For the fan bar and fault alarm: the radiator fans' duty, and whether the radiator
    /// fans or the pump are stopped. `None` until the channels are known.
    fn fan_status(&mut self) -> Result<Option<(u8, bool)>, String> {
        let (Some(fans), Some(pump)) = (RADIATOR_CHANNEL, PUMP_CHANNEL) else {
            return Ok(None);
        };
        self.locked(|s| {
            let duty = s.register(FAN_OUTPUT_REG[fans], None)?;
            Ok(Some((duty, s.rpm(fans)? == 0 || s.rpm(pump)? == 0)))
        })
    }

    /// Diagnostic, read-only: every fan channel's control mode, duty and speed.
    fn fans(&mut self) -> Result<String, String> {
        self.locked(|s| {
            let mut out = String::from("ch  mode  command  output  rpm\n");
            for ch in 0..7 {
                let (mode, command) = (s.register(FAN_MODE_REG[ch], None)?, s.register(FAN_COMMAND_REG[ch], None)?);
                let output = s.register(FAN_OUTPUT_REG[ch], None)?;
                let rpm = s.rpm(ch)?;
                out += &format!("{ch}   0x{mode:02X}  {command:3}      {output:3}     {rpm}\n");
            }
            Ok(out)
        })
    }

    /// Puts the turbo channels in manual mode at their turbo duty. Returns what to restore:
    /// (channel, mode, command) as the firmware had them.
    fn turbo_on(&mut self) -> Result<Vec<(usize, u8, u8)>, String> {
        self.locked(|s| {
            let mut saved = Vec::new();
            for &(ch, _) in TURBO {
                saved.push((ch, s.register(FAN_MODE_REG[ch], None)?, s.register(FAN_COMMAND_REG[ch], None)?));
            }
            // A chip that reads back 0xFF is locked or absent; do not write to it.
            if saved.iter().any(|&(_, mode, _)| mode == 0xFF) {
                return Err("fan control registers unreadable".into());
            }
            for &(ch, duty) in TURBO {
                s.register(FAN_MODE_REG[ch], Some(0))?; // manual mode
                s.register(FAN_COMMAND_REG[ch], Some(duty))?;
            }
            Ok(saved)
        })
    }

    /// Hands the channels back to the firmware's own fan curves.
    fn turbo_off(&mut self, saved: &[(usize, u8, u8)]) -> Result<(), String> {
        self.locked(|s| {
            for &(ch, mode, command) in saved {
                if ch < 7 {
                    s.register(FAN_MODE_REG[ch], Some(mode))?;
                    s.register(FAN_COMMAND_REG[ch], Some(command))?;
                }
            }
            Ok(())
        })
    }

    fn read_raw(&mut self) -> Result<u8, String> {
        let (index, data) = (self.base + 5, self.base + 6);
        self.outb(index, 0x4E)?; // bank select register
        let old_bank = self.inb(data)?;
        self.outb(data, (T_SENSOR_REG >> 8) as u8)?;
        self.outb(index, T_SENSOR_REG as u8)?;
        let value = self.inb(data);
        self.outb(index, 0x4E)?;
        self.outb(data, old_bank)?;
        value
    }
}

// ---------------------------------------------------------------- keyboard profile
/// Active keyboard profile as last reported by the keyboard: 1-3, or 0 when unknown.
static PROFILE: AtomicU8 = AtomicU8::new(0);
/// Windows device path of the keyboard's raw HID interface, learned from OpenRGB.
static KEYBOARD_PATH: Mutex<String> = Mutex::new(String::new());

/// How far the active profile's analog keys are pressed, in 1/60 mm (about 240 at the
/// bottom), in the order of `analog_keys`.
static DEPTH: [AtomicU8; 8] = [const { AtomicU8::new(0) }; 8];
/// Profile whose analog key depths the main loop wants right now (0 = none).
static WANT_DEPTH: AtomicU8 = AtomicU8::new(0);

/// Key travel in 1/60 mm (Keychron: `A9 30 row col`; byte 2 is a status, byte 6 the travel).
fn query_depth(file: Handle, (row, col): (u8, u8)) -> Option<u8> {
    let r = query(file, &[0xA9, 0x30, row, col]);
    // The reply overwrites byte 2 with a status, so match on the first two bytes only.
    r.filter(|r| r[2] == 0).map(|r| r[6])
}

/// The keyboard's current lighting effect number, or 255 when unknown.
static EFFECT: AtomicU8 = AtomicU8::new(255);

/// Sends a read-only request over the keyboard's raw HID handle and returns the 32-byte
/// reply that echoes it.
fn query(file: Handle, request: &[u8]) -> Option<[u8; 32]> {
    let mut out = [0u8; 33]; // report id 0, then 32 bytes
    out[1..=request.len()].copy_from_slice(request);
    let mut n = 0u32;
    // SAFETY: `file` is an open handle and both buffers outlive the calls.
    unsafe {
        if WriteFile(file, out.as_ptr(), 33, &mut n, std::ptr::null_mut()) == 0 {
            return None;
        }
        // The keyboard also acknowledges every lighting packet on this interface, so many
        // unrelated reports are queued ahead of ours.
        for _ in 0..512 {
            let mut reply = [0u8; 33];
            if ReadFile(file, reply.as_mut_ptr(), 33, &mut n, std::ptr::null_mut()) == 0 {
                return None;
            }
            if n == 33 && reply[1..3] == request[..2] {
                return reply[1..].try_into().ok();
            }
        }
    }
    None
}

/// Set from the config: F13 and F14 latch profiles 2 and 3 (see `profile_toggle`).
static PROFILE_TOGGLE: AtomicBool = AtomicBool::new(false);
/// Windows key codes of F13 and F14, and the profile each one latches.
const TOGGLE_KEYS: [(i32, u8); 2] = [(0x7C, 2), (0x7D, 3)];

/// Makes `profile` (1-3) the active one with Keychron's "select profile" request
/// (`A9 11 index`), which does what the keyboard's own profile keys do.
fn select_profile(file: Handle, profile: u8) -> bool {
    query(file, &[0xA9, 0x11, profile - 1]).is_some_and(|r| r[2] == 0)
}

/// Active profile, 1-3. Keychron's firmware answers `A9 10` with the 0-based index in
/// byte 2 and the profile count in byte 3.
fn query_profile(file: Handle) -> Option<u8> {
    let r = query(file, &[0xA9, 0x10])?;
    (r[2] < 3 && r[3] == 3).then_some(r[2] + 1)
}

/// Current lighting effect number (VIA: get value, RGB matrix channel, effect).
fn query_effect(file: Handle) -> Option<u8> {
    Some(query(file, &[0x08, 0x03, 0x02])?[3])
}

/// Background thread: keeps `PROFILE` current, and applies `KEYBOARD_DIM`. The brightness
/// change is not saved to the keyboard's memory; replugging the keyboard undoes it.
fn watch_profile() {
    loop {
        let path = KEYBOARD_PATH.lock().map(|p| p.clone()).unwrap_or_default();
        if !path.is_empty() {
            // SAFETY: NUL-terminated path; the handle is checked and closed below.
            let file = unsafe {
                // read + write access, shared with other programs, open existing
                CreateFileW(wide(&path).as_ptr(), 0xC000_0000, 3, std::ptr::null(), 3, 0, std::ptr::null_mut())
            };
            if !file.is_null() && file as isize != -1 {
                let mut applied = 255u8;
                let mut normal: Option<u8> = None;
                let mut held = [false; 2];
                while let (Some(profile), Some(effect)) = (query_profile(file), query_effect(file)) {
                    PROFILE.store(profile, Ordering::Relaxed);
                    EFFECT.store(effect, Ordering::Relaxed);
                    let want = KEYBOARD_DIM.load(Ordering::Relaxed);
                    if want != applied {
                        // VIA: 08 = get value, 07 = set value; channel 3 = RGB matrix, value 1 = brightness.
                        if normal.is_none() {
                            normal = query(file, &[0x08, 0x03, 0x01]).map(|r| r[3]);
                        }
                        if let Some(full) = normal {
                            let value = if want == 255 { full } else { (full as u32 * want.min(100) as u32 / 100).max(3) as u8 };
                            if query(file, &[0x07, 0x03, 0x01, value]).is_some() {
                                // The keyboard reads back one step under what was set; when
                                // restoring, make up the difference so repeats do not creep.
                                if want == 255 {
                                    if let Some(got) = query(file, &[0x08, 0x03, 0x01]).map(|r| r[3]) {
                                        if got < full {
                                            query(file, &[0x07, 0x03, 0x01, full.saturating_add(full - got)]);
                                        }
                                    }
                                }
                                applied = want;
                                if want == 255 {
                                    normal = None;
                                }
                            }
                        }
                    }
                    // Between profile checks, follow the stick keys closely when asked to.
                    let until = Instant::now() + Duration::from_millis(250);
                    while Instant::now() < until {
                        // A new press of F13 or F14 latches its profile, or lets go of it.
                        let toggle = PROFILE_TOGGLE.load(Ordering::Relaxed);
                        for (was, (code, target)) in held.iter_mut().zip(TOGGLE_KEYS) {
                            // SAFETY: GetAsyncKeyState takes no pointers; the top bit means "down".
                            let down = toggle && unsafe { GetAsyncKeyState(code) } < 0;
                            if down && !*was {
                                let want = if PROFILE.load(Ordering::Relaxed) == target { 1 } else { target };
                                if select_profile(file, want) {
                                    PROFILE.store(want, Ordering::Relaxed);
                                }
                            }
                            *was = down;
                        }
                        let keys = analog_keys(WANT_DEPTH.load(Ordering::Relaxed));
                        if !keys.is_empty() {
                            for (slot, key) in DEPTH.iter().zip(keys) {
                                slot.store(query_depth(file, key.1).unwrap_or(0), Ordering::Relaxed);
                            }
                            sleep(Duration::from_millis(12));
                        } else {
                            sleep(Duration::from_millis(50));
                        }
                    }
                }
                // SAFETY: `file` is the handle opened above.
                unsafe { CloseHandle(file) };
            }
            PROFILE.store(0, Ordering::Relaxed);
            EFFECT.store(255, Ordering::Relaxed);
        }
        sleep(POLL);
    }
}

// ---------------------------------------------------------------- Claude Code activity
/// Levels (0-255) of the ring's three looks: working, waiting for the user, just finished.
static CLAUDE: [AtomicU8; 3] = [AtomicU8::new(0), AtomicU8::new(0), AtomicU8::new(0)];

/// Folder of one small state file per Claude Code session, next to the program.
fn claude_dir() -> std::path::PathBuf {
    std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("claude"))).unwrap_or_else(|| "claude".into())
}

/// Hook mode (`--claude <state>`): records the state of the session whose hook input arrives
/// on stdin. Needs no rights and touches no hardware; only the state word is stored.
fn claude_report(state: &str) {
    use std::io::Read;
    let mut input = String::new();
    let _ = std::io::stdin().take(1 << 20).read_to_string(&mut input);
    // The hook input is JSON; the session id is a plain string, so no parser is needed.
    let id: String = input
        .split_once("\"session_id\"")
        .and_then(|(_, rest)| rest.split('"').nth(1))
        .unwrap_or("unknown")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .take(64)
        .collect();
    let dir = claude_dir();
    let _ = std::fs::create_dir_all(&dir);
    let file = dir.join(if id.is_empty() { "unknown" } else { &id });
    // The Claude app's own id for this session, when the app started it; a link can open it.
    let app = std::env::var("CLAUDE_CODE_HOST_SESSION_ID").ok().filter(|id| app_id_ok(id)).unwrap_or_default();
    let _ = match state {
        "working" | "waiting" | "idle" => std::fs::write(&file, format!("{state}\n{app}")),
        _ => std::fs::remove_file(&file),
    };
    // Tidy up after sessions that never said goodbye.
    for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        if file_age(&entry.path()).is_some_and(|age| age > Duration::from_secs(86_400)) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Only ids of this exact shape are ever put in a link.
fn app_id_ok(id: &str) -> bool {
    id.strip_prefix("local_").is_some_and(|rest| {
        (1..=64).contains(&rest.len()) && rest.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    })
}

#[link(name = "user32")]
extern "system" {
    fn GetShellWindow() -> *mut c_void;
    fn GetWindowThreadProcessId(window: *mut c_void, process: *mut u32) -> u32;
}
#[link(name = "kernel32")]
extern "system" {
    #[link_name = "OpenProcess"]
    fn open_process(access: u32, inherit: i32, process: u32) -> *mut c_void;
    #[link_name = "CloseHandle"]
    fn close_handle(handle: *mut c_void) -> i32;
}
#[link(name = "advapi32")]
extern "system" {
    fn OpenProcessToken(process: *mut c_void, access: u32, token: *mut *mut c_void) -> i32;
    fn DuplicateTokenEx(token: *mut c_void, access: u32, attributes: *const c_void, level: u32, kind: u32, new: *mut *mut c_void) -> i32;
    fn CreateProcessWithTokenW(
        token: *mut c_void, logon: u32, app: *const u16, command: *mut u16, flags: u32,
        environment: *const c_void, directory: *const u16, startup: *const u64, info: *mut [usize; 3],
    ) -> i32;
}

/// Opens a link the way a double-click would, with the desktop shell's ordinary rights and
/// never this program's elevated ones: the handler is started under a copy of the shell's
/// own token. Without the right to do that (not elevated) a plain start is already ordinary.
fn open_link(link: &str) {
    let mut command = wide(&format!("rundll32.exe url.dll,FileProtocolHandler {link}"));
    // SAFETY: every pointer is to a live local; handles are checked and closed.
    let started = unsafe {
        let mut process_id = 0u32;
        GetWindowThreadProcessId(GetShellWindow(), &mut process_id);
        let process = open_process(0x0400, 0, process_id);
        let (mut token, mut copy) = (std::ptr::null_mut(), std::ptr::null_mut());
        let mut ok = !process.is_null() && OpenProcessToken(process, 0x0002, &mut token) != 0;
        ok = ok && DuplicateTokenEx(token, 0x018B, std::ptr::null(), 2, 1, &mut copy) != 0;
        if ok {
            let mut startup = [0u64; 13];
            startup[0] = 104;
            let mut info = [0usize; 3];
            ok = CreateProcessWithTokenW(
                copy, 0, std::ptr::null(), command.as_mut_ptr(), 0,
                std::ptr::null(), std::ptr::null(), startup.as_ptr(), &mut info,
            ) != 0;
            if ok {
                close_handle(info[0] as *mut c_void);
                close_handle(info[1] as *mut c_void);
            }
        }
        for handle in [copy, token, process] {
            if !handle.is_null() {
                close_handle(handle);
            }
        }
        ok
    };
    if !started {
        let _ = std::process::Command::new("rundll32.exe").args(["url.dll,FileProtocolHandler", link]).spawn();
    }
}

/// The sessions on numpad / * -: state file and app session id.
static SLOTS: Mutex<[Option<(std::path::PathBuf, String)>; 3]> = Mutex::new([None, None, None]);
/// 0 empty, 1 finished, 2 waiting for the user.
static SLOT_KIND: [AtomicU8; 3] = [AtomicU8::new(0), AtomicU8::new(0), AtomicU8::new(0)];
static SLOT_LEVEL: [AtomicU8; 3] = [AtomicU8::new(0), AtomicU8::new(0), AtomicU8::new(0)];
static CLAUDE_KEYS: AtomicBool = AtomicBool::new(false);
/// Windows key codes of the three session keys, from the config.
static SLOT_VK: [AtomicU32; 3] = [AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0)];

// ---------------------------------------------------------------- speaker unmute
/// Set from the config: clear the mute on the speakers named below when they appear.
static UNMUTE: AtomicBool = AtomicBool::new(false);
/// Both must be in the endpoint's name, as in "Speakers (Sound Blaster G3)".
const UNMUTE_NAME: [&str; 2] = ["Speakers", "Sound Blaster G3"];
/// How long after the device appears its mute is cleared; later, a mute is the user's own.
const UNMUTE_WINDOW: Duration = Duration::from_secs(15);

#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(reserved: *const c_void, model: u32) -> i32;
    fn CoCreateInstance(class: *const Guid, outer: *const c_void, context: u32, iid: *const Guid, out: *mut *mut c_void) -> i32;
    fn PropVariantClear(value: *mut [usize; 3]) -> i32;
}
const MM_ENUMERATOR_CLASS: Guid = Guid(0xBCDE0395, 0xE52F, 0x467C, [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E]);
const MM_ENUMERATOR: Guid = Guid(0xA95664D2, 0x9614, 0x4F35, [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6]);
const ENDPOINT_VOLUME: Guid = Guid(0x5CDF2C82, 0x841E, 0x4546, [0x97, 0x22, 0x0C, 0xF7, 0x40, 0x78, 0x22, 0x9A]);
/// PKEY_Device_FriendlyName.
#[repr(C)]
struct PropertyKey(Guid, u32);
const FRIENDLY_NAME: PropertyKey = PropertyKey(Guid(0xa45c254e, 0xdf1c, 0x4efd, [0x80, 0x20, 0x67, 0xd1, 0x46, 0xa8, 0x50, 0xe0]), 14);

/// A COM interface pointer, released when dropped.
struct Com(*mut c_void);
impl Com {
    /// The method at `index` in the interface's table, as a function of type `F`.
    /// SAFETY: the caller names the right index and signature for this interface.
    unsafe fn method<F: Copy>(&self, index: usize) -> F {
        let table = *(self.0 as *const *const *const c_void);
        std::mem::transmute_copy(&*table.add(index))
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: slot 2 of every COM interface is Release(this).
        unsafe { self.method::<unsafe extern "system" fn(*mut c_void) -> u32>(2)(self.0) };
    }
}

/// The wanted speakers, if present: (name, muted). With `clear`, a mute is removed.
/// COM must be initialised on the calling thread.
fn speakers(clear: bool) -> Option<(String, bool)> {
    type Out = *mut *mut c_void;
    // SAFETY: each call follows the documented Core Audio signature for the slot used, every
    // out-pointer is a live local, and results are checked before the pointers are used.
    unsafe {
        let mut raw = std::ptr::null_mut();
        if CoCreateInstance(&MM_ENUMERATOR_CLASS, std::ptr::null(), 23, &MM_ENUMERATOR, &mut raw) < 0 {
            return None;
        }
        let enumerator = Com(raw);
        // IMMDeviceEnumerator::EnumAudioEndpoints(render, active)
        let list: unsafe extern "system" fn(*mut c_void, u32, u32, Out) -> i32 = enumerator.method(3);
        if list(enumerator.0, 0, 1, &mut raw) < 0 {
            return None;
        }
        let devices = Com(raw);
        let mut count = 0u32;
        let get_count: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32 = devices.method(3);
        get_count(devices.0, &mut count);
        for index in 0..count {
            let item: unsafe extern "system" fn(*mut c_void, u32, Out) -> i32 = devices.method(4);
            if item(devices.0, index, &mut raw) < 0 {
                continue;
            }
            let device = Com(raw);
            let open: unsafe extern "system" fn(*mut c_void, u32, Out) -> i32 = device.method(4);
            if open(device.0, 0, &mut raw) < 0 {
                continue;
            }
            let store = Com(raw);
            // A PROPVARIANT: the type in the first two bytes, a string pointer in the second word.
            let mut value = [0usize; 3];
            let get: unsafe extern "system" fn(*mut c_void, *const PropertyKey, *mut [usize; 3]) -> i32 = store.method(5);
            if get(store.0, &FRIENDLY_NAME, &mut value) < 0 {
                continue;
            }
            let mut name = String::new();
            if value[0] as u16 == 31 && value[1] != 0 {
                let text = value[1] as *const u16;
                let length = (0..512).take_while(|&i| *text.add(i) != 0).count();
                name = String::from_utf16_lossy(std::slice::from_raw_parts(text, length));
            }
            PropVariantClear(&mut value);
            if !UNMUTE_NAME.iter().all(|part| name.contains(part)) {
                continue;
            }
            let activate: unsafe extern "system" fn(*mut c_void, *const Guid, u32, *const c_void, Out) -> i32 = device.method(3);
            if activate(device.0, &ENDPOINT_VOLUME, 23, std::ptr::null(), &mut raw) < 0 {
                continue;
            }
            let volume = Com(raw);
            let mut muted = 0i32;
            let get_mute: unsafe extern "system" fn(*mut c_void, *mut i32) -> i32 = volume.method(15);
            if get_mute(volume.0, &mut muted) < 0 {
                continue;
            }
            if muted != 0 && clear {
                let set_mute: unsafe extern "system" fn(*mut c_void, i32, *const Guid) -> i32 = volume.method(14);
                set_mute(volume.0, 0, std::ptr::null());
            }
            return Some((name, muted != 0));
        }
        None
    }
}

/// Background thread: clears the speakers' mute for a short while after they appear.
fn watch_mute() {
    // SAFETY: plain COM initialisation for this thread (multithreaded model).
    unsafe { CoInitializeEx(std::ptr::null(), 0) };
    let mut seen: Option<Instant> = None;
    loop {
        sleep(Duration::from_secs(1));
        if !UNMUTE.load(Ordering::Relaxed) {
            seen = None;
            continue;
        }
        let fresh = seen.map_or(true, |at| at.elapsed() < UNMUTE_WINDOW);
        match speakers(fresh) {
            Some(_) => seen = seen.or(Some(Instant::now())),
            None => seen = None, // unplugged: the next arrival starts a new window
        }
    }
}

/// Background thread: while Num Lock is off, claims numpad / * - for the slots that hold a
/// session, and on a tap asks the Claude app to open it. The link is opened with the shell's
/// ordinary rights, not this program's.
fn watch_slot_keys() {
    let mut held = [0u32; 3]; // the key code claimed for each slot, 0 = none
    loop {
        sleep(Duration::from_millis(30));
        // SAFETY: plain calls; `msg` is a valid MSG-sized buffer and no window is involved.
        unsafe {
            let mut msg: Msg = std::mem::zeroed();
            while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, 1) != 0 {
                if msg.message != 0x0312 || msg.wparam >= 3 {
                    continue;
                }
                let taken = SLOTS.lock().ok().and_then(|mut slots| slots[msg.wparam].take());
                if let Some((file, app)) = taken.filter(|(_, app)| app_id_ok(app)) {
                    let _ = std::fs::write(&file, format!("seen\n{app}"));
                    SLOT_KIND[msg.wparam].store(0, Ordering::Relaxed);
                    open_link(&format!("claude://code/continue?session={app}"));
                }
            }
            let armed = CLAUDE_KEYS.load(Ordering::Relaxed) && GetKeyState(0x90) & 1 == 0;
            for slot in 0..3 {
                let code = SLOT_VK[slot].load(Ordering::Relaxed);
                let want = if armed && SLOT_KIND[slot].load(Ordering::Relaxed) != 0 { code } else { 0 };
                if want != held[slot] {
                    if held[slot] != 0 {
                        UnregisterHotKey(std::ptr::null_mut(), slot as i32);
                        held[slot] = 0;
                    }
                    if want != 0 && RegisterHotKey(std::ptr::null_mut(), slot as i32, 0x4000, want) != 0 {
                        held[slot] = want;
                    }
                }
            }
        }
    }
}

fn file_age(path: &std::path::Path) -> Option<Duration> {
    std::fs::metadata(path).ok()?.modified().ok()?.elapsed().ok()
}

/// Background thread: keeps `CLAUDE` current from the session state files, easing each level
/// toward its target so changes cross-fade. A state that has not been refreshed for a while
/// is ignored, so a closed or crashed session cannot leave the ring running.
fn watch_claude() {
    let dir = claude_dir();
    let (mut state, mut before) = (0, 0);
    let mut flash_until = Instant::now();
    let mut levels = [0.0f32; 3];
    let mut slot_levels = [0.0f32; 3];
    for pass in 0u64.. {
        sleep(TICK);
        if pass % 10 == 0 {
            state = 0;
            // Sessions that could take a key: (age, file, app id, kind), oldest first.
            let mut ready = Vec::new();
            for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                let path = entry.path();
                let Some(age) = file_age(&path) else { continue };
                let text = std::fs::read_to_string(&path).unwrap_or_default();
                let mut lines = text.lines();
                let word = lines.next().unwrap_or("").trim();
                let app = lines.next().unwrap_or("").trim().to_string();
                state = state.max(match word {
                    "working" if age < Duration::from_secs(900) => 1,
                    "waiting" if age < Duration::from_secs(3600) => 2,
                    _ => 0,
                });
                let kind = match word { "idle" => 1, "waiting" => 2, _ => 0 };
                if kind != 0 && age < Duration::from_secs(43_200) && app_id_ok(&app) {
                    ready.push((age, path, app, kind));
                }
            }
            ready.sort_by(|a, b| b.0.cmp(&a.0));
            if let Ok(mut slots) = SLOTS.lock() {
                // A session keeps its key until it clears; free keys go to the oldest others.
                for slot in slots.iter_mut() {
                    if slot.as_ref().is_some_and(|(file, _)| !ready.iter().any(|r| &r.1 == file)) {
                        *slot = None;
                    }
                }
                for (_, file, app, _) in &ready {
                    if !slots.iter().flatten().any(|(held, _)| held == file) {
                        if let Some(free) = slots.iter_mut().find(|slot| slot.is_none()) {
                            *free = Some((file.clone(), app.clone()));
                        }
                    }
                }
                for (i, slot) in slots.iter().enumerate() {
                    let kind = slot.as_ref().and_then(|(file, _)| ready.iter().find(|r| &r.1 == file)).map_or(0, |r| r.3);
                    SLOT_KIND[i].store(kind, Ordering::Relaxed);
                }
            }
            if before == 1 && state == 0 {
                flash_until = Instant::now() + Duration::from_millis(700);
            }
            before = state;
        }
        let targets = [state == 1, state == 2, state == 0 && Instant::now() < flash_until];
        for i in 0..3 {
            // About 0.4 s to fade in, 0.8 s to fade out.
            let step = if targets[i] { 1.0 / 16.0 } else { -1.0 / 32.0 };
            levels[i] = (levels[i] + step).clamp(0.0, 1.0);
            CLAUDE[i].store((levels[i] * 255.0) as u8, Ordering::Relaxed);
            let step = if SLOT_KIND[i].load(Ordering::Relaxed) != 0 { 1.0 / 16.0 } else { -1.0 / 32.0 };
            slot_levels[i] = (slot_levels[i] + step).clamp(0.0, 1.0);
            SLOT_LEVEL[i].store((slot_levels[i] * 255.0) as u8, Ordering::Relaxed);
        }
    }
}

// ---------------------------------------------------------------- mouse
/// Part of the device path of the mouse receiver's long-report HID++ interface.
const MOUSE_PATH_FILTER: &str = "vid_046d&pid_c54d&mi_02&col02";
/// Colour the mouse should show, as 0x01RRGGBB (0 = nothing to show yet or mouse disabled).
static MOUSE_COLOUR: AtomicU32 = AtomicU32::new(0);

/// Finds the Windows device path of the first present HID interface whose path contains `filter`.
fn find_hid(filter: &str) -> Option<String> {
    // SAFETY: standard SetupAPI enumeration; buffers are sized as the API requires and the
    // device list is destroyed before returning.
    unsafe {
        // present devices | device interfaces
        let set = SetupDiGetClassDevsW(&HID_CLASS, std::ptr::null(), std::ptr::null_mut(), 0x02 | 0x10);
        if set as isize == -1 {
            return None;
        }
        let mut found = None;
        for index in 0..512 {
            let mut data = InterfaceData { size: std::mem::size_of::<InterfaceData>() as u32, class: Guid(0, 0, 0, [0; 8]), flags: 0, reserved: 0 };
            if SetupDiEnumDeviceInterfaces(set, std::ptr::null(), &HID_CLASS, index, &mut data) == 0 {
                break;
            }
            // Detail buffer: a u32 size field (8 on 64-bit Windows) followed by the path.
            let mut detail = [0u32; 300];
            detail[0] = 8;
            if SetupDiGetDeviceInterfaceDetailW(set, &data, detail.as_mut_ptr().cast(), 1200, std::ptr::null_mut(), std::ptr::null_mut()) == 0 {
                continue;
            }
            let chars = std::slice::from_raw_parts(detail.as_ptr().cast::<u16>().add(2), 596);
            let path = String::from_utf16_lossy(&chars[..chars.iter().position(|&c| c == 0).unwrap_or(0)]);
            if path.to_ascii_lowercase().contains(filter) {
                found = Some(path);
                break;
            }
        }
        SetupDiDestroyDeviceInfoList(set);
        found
    }
}

/// An open HID++ (Logitech) long-report channel to the mouse behind a wireless receiver.
struct Mouse {
    file: Handle,
    event: Handle,
}

impl Mouse {
    fn open() -> Option<Mouse> {
        let path = find_hid(MOUSE_PATH_FILTER)?;
        // SAFETY: NUL-terminated path; handles are checked here and closed in Drop.
        unsafe {
            // read + write, shared, open existing, overlapped (so reads can time out)
            let file = CreateFileW(wide(&path).as_ptr(), 0xC000_0000, 3, std::ptr::null(), 3, 0x4000_0000, std::ptr::null_mut());
            if file.is_null() || file as isize == -1 {
                return None;
            }
            let event = CreateEventW(std::ptr::null(), 1, 0, std::ptr::null());
            Some(Mouse { file, event })
        }
    }

    /// One overlapped read or write of a 20-byte report, giving up after `ms`.
    fn transfer(&self, buffer: &mut [u8; 20], write: bool, ms: u32) -> bool {
        let mut o = Overlapped { internal: [0; 2], offset: [0; 2], event: self.event };
        let mut n = 0u32;
        // SAFETY: `buffer` and `o` outlive the operation: it either completes or is cancelled
        // and waited for before this function returns.
        unsafe {
            let o_ptr = (&mut o as *mut Overlapped).cast::<c_void>();
            let started = if write {
                WriteFile(self.file, buffer.as_ptr(), 20, &mut n, o_ptr)
            } else {
                ReadFile(self.file, buffer.as_mut_ptr(), 20, &mut n, o_ptr)
            };
            if started != 0 {
                return true;
            }
            if WaitForSingleObject(self.event, ms) != 0 {
                CancelIo(self.file);
                GetOverlappedResult(self.file, &mut o, &mut n, 1);
                return false;
            }
            GetOverlappedResult(self.file, &mut o, &mut n, 0) != 0 && n == 20
        }
    }

    /// Sends one HID++ 2.0 request to the mouse and returns the reply's parameter bytes.
    fn request(&self, feature: u8, function: u8, params: &[u8]) -> Option<[u8; 16]> {
        const DEVICE: u8 = 1; // the mouse paired to the receiver
        const SOFTWARE_ID: u8 = 0x07; // tags our requests so other programs' replies are skipped
        let mut out = [0u8; 20];
        out[..4].copy_from_slice(&[0x11, DEVICE, feature, function << 4 | SOFTWARE_ID]);
        out[4..4 + params.len()].copy_from_slice(params);
        if !self.transfer(&mut out, true, 500) {
            return None;
        }
        let deadline = Instant::now() + Duration::from_millis(800);
        while Instant::now() < deadline {
            let mut reply = [0u8; 20];
            if !self.transfer(&mut reply, false, 800) {
                return None;
            }
            if reply[..4] == out[..4] {
                return reply[4..].try_into().ok();
            }
            if reply[1] == DEVICE && reply[2] == 0xFF && reply[3..5] == out[2..4] {
                return None; // the mouse reported an error (asleep, unsupported...)
            }
        }
        None
    }

    /// Finds the RGB effects feature (0x8071) and its fixed-colour effect; returns their indexes.
    fn lighting(&self) -> Option<(u8, u8)> {
        let feature = self.request(0x00, 0, &[0x80, 0x71])?[0];
        if feature == 0 {
            return None;
        }
        // Zone 0's effects: bytes 2-3 of each answer are the effect ID; 0x0001 is "fixed".
        (0..8u8).find_map(|effect| {
            let info = self.request(feature, 0, &[0x00, effect, 0x00])?;
            (info[2..4] == [0x00, 0x01]).then_some((feature, effect))
        })
    }

    /// Takes software control of the lighting if needed and shows a fixed colour. Nothing
    /// is saved to the mouse's own memory.
    fn show(&self, (feature, effect): (u8, u8), [r, g, b]: [u8; 3]) -> Option<()> {
        if self.request(feature, 5, &[0x00])?[1..3] != [0x03, 0x05] {
            self.request(feature, 5, &[0x01, 0x03, 0x05])?;
        }
        // zone 0, the fixed effect, its ten parameter bytes (colour first), then "do not save"
        self.request(feature, 1, &[0x00, effect, r, g, b, 0, 0, 0, 0, 0, 0, 0, 0x01]).map(|_| ())
    }

}

impl Drop for Mouse {
    fn drop(&mut self) {
        // SAFETY: both handles were opened by `open` and are not used after this.
        unsafe {
            CloseHandle(self.file);
            CloseHandle(self.event);
        }
    }
}

/// Background thread: keeps the mouse logo on `MOUSE_COLOUR`. The colour is sent when it
/// changes noticeably and otherwise repeated every ten seconds: after the mouse has idled or
/// slept it plays its own effect again while still reporting software control, so there is
/// no way to ask whether the colour is still showing.
fn watch_mouse() {
    let mut mouse: Option<(Mouse, (u8, u8))> = None;
    let mut shown: Option<[u8; 3]> = None;
    let mut sent = Instant::now();
    loop {
        sleep(POLL);
        let wanted = MOUSE_COLOUR.load(Ordering::Relaxed);
        if wanted == 0 {
            continue;
        }
        let colour = [(wanted >> 16) as u8, (wanted >> 8) as u8, wanted as u8];
        if mouse.is_none() {
            mouse = Mouse::open().and_then(|m| m.lighting().map(|l| (m, l)));
            shown = None;
        }
        let Some((m, lighting)) = mouse.as_ref() else {
            sleep(POLL * 3); // not plugged in, asleep or switched off: look again later
            continue;
        };
        let changed = shown.is_none_or(|old| (0..3).any(|c| old[c].abs_diff(colour[c]) >= 8));
        if changed || sent.elapsed() >= Duration::from_secs(10) {
            sent = Instant::now();
            match m.show(*lighting, colour) {
                Some(()) => shown = Some(colour),
                None => mouse = None, // reopen and retry on a later pass
            }
        }
    }
}

// ---------------------------------------------------------------- OpenRGB client
struct Lights {
    stream: TcpStream,
    /// (device index, LED count, kind: 0 light strip, 1 the Q6 HE, 2 another keyboard)
    devices: Vec<(u32, u16, u8)>,
    /// When direct mode was last requested.
    asserted: Instant,
    /// Effect numbers of the keyboard's own (non-direct) lighting modes.
    own_effects: Vec<u32>,
}

fn send(s: &mut TcpStream, device: u32, id: u32, payload: &[u8]) -> std::io::Result<()> {
    let mut packet = Vec::with_capacity(16 + payload.len());
    packet.extend_from_slice(b"ORGB");
    for v in [device, id, payload.len() as u32] {
        packet.extend_from_slice(&v.to_le_bytes());
    }
    packet.extend_from_slice(payload);
    s.write_all(&packet)
}

/// Waits for the reply to request `id`, skipping unrelated notifications.
fn reply(s: &mut TcpStream, id: u32) -> std::io::Result<Vec<u8>> {
    loop {
        let mut header = [0u8; 16];
        s.read_exact(&mut header)?;
        let got = u32::from_le_bytes(header[8..12].try_into().unwrap());
        let size = u32::from_le_bytes(header[12..16].try_into().unwrap()) as usize;
        if size > 1 << 20 {
            return Err(std::io::Error::other("oversized packet"));
        }
        let mut body = vec![0u8; size];
        s.read_exact(&mut body)?;
        if got == id {
            return Ok(body);
        }
    }
}

/// Cursor over a controller description (protocol version 0 layout).
struct Cur<'a>(&'a [u8]);
impl<'a> Cur<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }
    fn string(&mut self) -> Option<String> {
        let n = self.u16()? as usize;
        let b = self.take(n)?;
        Some(String::from_utf8_lossy(b.strip_suffix(&[0]).unwrap_or(b)).into_owned())
    }
}

/// Returns (name, location, LED count, own effects, LED names) from a controller description.
fn parse_controller(blob: &[u8]) -> Option<(String, String, u16, Vec<u32>, Vec<String>)> {
    let mut c = Cur(blob);
    c.take(8)?; // data size, device type
    let name = c.string()?;
    for _ in 0..3 {
        c.string()?; // description, version, serial
    }
    let location = c.string()?;
    let modes = c.u16()?;
    c.take(4)?; // active mode
    let mut effects = Vec::new();
    for _ in 0..modes {
        let mode = c.string()?;
        let value = u32::from_le_bytes(c.take(4)?.try_into().ok()?);
        if mode != "Direct" {
            effects.push(value);
        }
        c.take(32)?; // eight more 32-bit fields
        let colours = c.u16()? as usize;
        c.take(colours * 4)?;
    }
    let zones = c.u16()?;
    for _ in 0..zones {
        c.string()?;
        c.take(16)?; // type, min, max, count
        let matrix = c.u16()? as usize;
        c.take(matrix)?;
    }
    let leds = c.u16()?;
    // LED names follow; a description cut short still gives the count.
    let mut names = Vec::new();
    for _ in 0..leds {
        let Some(led) = c.string() else { break };
        names.push(led);
        if c.take(4).is_none() {
            break;
        }
    }
    Some((name, location, leds, effects, names))
}

impl Lights {
    fn connect(with_keyboard: bool) -> std::io::Result<Lights> {
        let mut s = TcpStream::connect(OPENRGB_ADDR)?;
        s.set_read_timeout(Some(Duration::from_secs(3)))?;
        s.set_write_timeout(Some(Duration::from_secs(3)))?;
        send(&mut s, 0, 50, b"water-temp-rgb\0")?; // client name
        send(&mut s, 0, 0, &[])?; // controller count
        let count = reply(&mut s, 0)?;
        let count = u32::from_le_bytes(count.get(..4).and_then(|b| b.try_into().ok()).unwrap_or([0; 4]));
        let mut devices = Vec::new();
        let mut own_effects = Vec::new();
        for i in 0..count.min(64) {
            send(&mut s, i, 1, &[])?; // controller data
            if let Some((name, location, leds, effects, _)) = parse_controller(&reply(&mut s, 1)?) {
                // A Keychron with the Q6 HE's LED count gets the full layout; any other
                // Keychron is lit plainly.
                let any_keyboard = name.contains(KEYBOARD_NAME_FILTER);
                let keyboard = any_keyboard && leds as usize == KEY_COUNT;
                if (name.contains(DEVICE_NAME_FILTER) || (any_keyboard && with_keyboard)) && leds > 0 {
                    send(&mut s, i, 1100, &[])?; // switch to direct ("custom") mode
                    devices.push((i, leds, if keyboard { 1 } else if any_keyboard { 2 } else { 0 }));
                    if keyboard {
                        own_effects = effects;
                    }
                    if let (true, Some(path), Ok(mut slot)) =
                        (keyboard, location.strip_prefix("HID: "), KEYBOARD_PATH.lock())
                    {
                        *slot = path.to_string();
                    }
                }
            }
        }
        if devices.is_empty() {
            return Err(std::io::Error::other("no matching RGB device in OpenRGB"));
        }
        Ok(Lights { stream: s, devices, asserted: Instant::now(), own_effects })
    }

    /// Sends one animation frame for water temperature `t`.
    fn frame(&mut self, config: &Config, t: f32, seconds: f32, keyboard_only: bool, pressed: &[f32; KEY_COUNT]) -> std::io::Result<()> {
        let profile = match config.profile {
            -1 => PROFILE.load(Ordering::Relaxed),
            forced => forced as u8,
        };
        // The keyboard's firmware drops back to its own saved effect after a profile switch.
        // Notice that and ask for direct mode again.
        let effect = EFFECT.load(Ordering::Relaxed) as u32;
        if self.own_effects.contains(&effect) && self.asserted.elapsed() > Duration::from_secs(1) {
            for &(device, _, kind) in &self.devices {
                if kind == 1 {
                    send(&mut self.stream, device, 1100, &[])?;
                }
            }
            self.asserted = Instant::now();
        }
        let depth = DEPTH.each_ref().map(|d| d.load(Ordering::Relaxed) as f32 / 230.0);
        let mut stick = 0;
        for &(device, leds, kind) in &self.devices {
            if keyboard_only && kind == 0 {
                continue;
            }
            let keyboard = kind == 1;
            let mut p = Vec::with_capacity(6 + leds as usize * 4);
            p.extend_from_slice(&(6 + leds as u32 * 4).to_le_bytes());
            p.extend_from_slice(&leds.to_le_bytes());
            for led in 0..leds as usize {
                let [r, g, b] = if keyboard {
                    config.key(t, seconds, led, profile, depth, pressed[led])
                } else if kind == 2 {
                    config.plain_key(t, seconds, led)
                } else {
                    config.ripple(t, seconds, led, stick)
                };
                p.extend_from_slice(&[r, g, b, 0]);
            }
            send(&mut self.stream, device, 1050, &p)?; // update LEDs
            stick += usize::from(kind == 0);
        }
        Ok(())
    }
}

/// Every device OpenRGB offers, with each LED's number and name: what `claude_ring` and
/// `claude_slot_leds` in the config refer to.
fn list_leds() -> std::io::Result<String> {
    let mut s = TcpStream::connect(OPENRGB_ADDR)?;
    s.set_read_timeout(Some(Duration::from_secs(3)))?;
    send(&mut s, 0, 50, b"water-temp-rgb\0")?;
    send(&mut s, 0, 0, &[])?;
    let count = reply(&mut s, 0)?;
    let count = u32::from_le_bytes(count.get(..4).and_then(|b| b.try_into().ok()).unwrap_or([0; 4]));
    let mut text = String::new();
    for i in 0..count.min(64) {
        send(&mut s, i, 1, &[])?;
        if let Some((name, _, leds, _, names)) = parse_controller(&reply(&mut s, 1)?) {
            text += &format!("{name}: {leds} LEDs\n");
            for (led, key) in names.iter().enumerate() {
                text += &format!("  {led:3}  {key}\n");
            }
        }
    }
    Ok(text)
}

// ---------------------------------------------------------------- main
/// Prints to the console we were started from (this is a windowless program).
fn say(msg: &str) {
    // When output is piped or redirected, plain stdout works; otherwise this fails quietly.
    if writeln!(std::io::stdout(), "{msg}").is_ok() && std::io::stdout().flush().is_ok() {
        return;
    }
    // SAFETY: AttachConsole takes no pointers; u32::MAX means "parent process".
    unsafe { AttachConsole(u32::MAX) };
    if let Ok(mut con) = std::fs::OpenOptions::new().write(true).open("CONOUT$") {
        let _ = writeln!(con, "{msg}");
    }
}

/// Keeps the last error next to the executable so a background failure is visible.
fn log_error(msg: &str) {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::fs::write(exe.with_extension("log"), format!("{msg}\n"));
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let demo = args.iter().any(|a| a == "--demo");

    if let Some(at) = args.iter().position(|a| a == "--open-session") {
        // Test aid: opens one session in the Claude app, exactly as a key tap would.
        if let Some(app) = args.get(at + 1).filter(|id| app_id_ok(id)) {
            open_link(&format!("claude://code/continue?session={app}"));
        }
        return;
    }
    if let Some(at) = args.iter().position(|a| a == "--claude") {
        claude_report(args.get(at + 1).map(String::as_str).unwrap_or(""));
        return;
    }

    if args.iter().any(|a| a == "--probe") {
        match Sensor::open().and_then(|mut s| s.probe()) {
            Ok(text) => say(&text),
            Err(e) => say(&format!("error: {e}")),
        }
        return;
    }
    if args.iter().any(|a| a == "--speakers") {
        // Shows the speakers `unmute_speakers` acts on; with `--unmute`, clears their mute once.
        // SAFETY: plain COM initialisation for this thread.
        unsafe { CoInitializeEx(std::ptr::null(), 0) };
        say(&match speakers(args.iter().any(|a| a == "--unmute")) {
            Some((name, muted)) => format!("{name}: {}", if muted { "muted" } else { "not muted" }),
            None => format!("no active output named {} ({})", UNMUTE_NAME[0], UNMUTE_NAME[1]),
        });
        return;
    }
    if args.iter().any(|a| a == "--keys") {
        say(&list_leds().unwrap_or_else(|e| format!("OpenRGB: {e}")));
        return;
    }
    if args.iter().any(|a| a == "--profile") {
        let found = Lights::connect(true).map_err(|e| e.to_string());
        let path = KEYBOARD_PATH.lock().map(|p| p.clone()).unwrap_or_default();
        // SAFETY: NUL-terminated path; the result is checked inside query_profile's calls.
        let file = unsafe {
            CreateFileW(wide(&path).as_ptr(), 0xC000_0000, 3, std::ptr::null(), 3, 0, std::ptr::null_mut())
        };
        say(&format!(
            "OpenRGB: {}\nkeyboard path: {path}\nopened: {}\nprofile: {:?}\neffect: {:?}",
            found.map(|l| format!("{} device(s)", l.devices.len())).unwrap_or_else(|e| e),
            !file.is_null() && file as isize != -1,
            query_profile(file),
            query_effect(file),
        ));
        // `--profile --raw "05 02 00 0d 00 68"` sends those bytes (hex) and prints the reply.
        if let Some(text) = args.iter().position(|a| a == "--raw").and_then(|i| args.get(i + 1)) {
            let bytes: Vec<u8> = text.split_whitespace().filter_map(|b| u8::from_str_radix(b, 16).ok()).collect();
            if (2..=32).contains(&bytes.len()) {
                let reply = query(file, &bytes).map(|r| r.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" "));
                say(&format!("raw: {}", reply.unwrap_or_else(|| "no reply".into())));
            }
        }
        // `--profile --select N` also switches to profile N (1-3) and reports the result.
        let wanted = args.iter().position(|a| a == "--select").and_then(|i| args.get(i + 1)).and_then(|n| n.parse::<u8>().ok());
        if let Some(n) = wanted.filter(|n| (1..=3).contains(n)) {
            say(&format!("select {n}: {}\nprofile now: {:?}", select_profile(file, n), query_profile(file)));
        }
        return;
    }
    if args.iter().any(|a| a == "--fans") {
        match Sensor::open().and_then(|mut s| s.fans()) {
            Ok(text) => say(&text),
            Err(e) => say(&format!("error: {e}")),
        }
        return;
    }
    if args.iter().any(|a| a == "--once") {
        match Sensor::open().and_then(|mut s| s.read()) {
            Ok(Some(t)) => say(&format!("T_Sensor {t:.0} C  colour {:?}", Config::load(&config_path()).0.colour(t))),
            Ok(None) => say("no reading"),
            Err(e) => say(&format!("error: {e}")),
        }
        return;
    }

    let mut sensor = None;
    let mut lights: Option<Lights> = None;
    let mut smoothed: Option<f32> = None;
    let mut sweep = 32.0f32;
    let mut last_error = String::new();
    let mut fail = |e: String| {
        if e != last_error {
            log_error(&e);
            last_error = e;
        }
    };
    let path = config_path();
    let (mut config, warnings) = Config::load(&path);
    let mut config_time = modified(&path);
    if let Some(w) = warnings.into_iter().next() {
        fail(w);
    }
    std::thread::spawn(watch_profile);
    std::thread::spawn(watch_mouse);
    std::thread::spawn(watch_claude);
    std::thread::spawn(watch_slot_keys);
    std::thread::spawn(watch_mute);
    let started = Instant::now();
    let mut next_poll = started;
    let mut next_connect = started;
    let mut next_full = started;
    // Turbo cooling: what to restore, also kept on disk so a restart can hand the fans back.
    let turbo_file = path.with_extension("turbo");
    let mut turbo_saved: Vec<(usize, u8, u8)> = std::fs::read_to_string(&turbo_file)
        .map(|text| {
            let n: Vec<u8> = text.split_whitespace().filter_map(|v| v.parse().ok()).collect();
            n.chunks_exact(3).map(|c| (c[0] as usize, c[1], c[2])).collect()
        })
        .unwrap_or_default();
    let mut turbo_restore = !turbo_saved.is_empty(); // left on by a previous run
    let mut turbo_key_down = false;
    let mut stopped_polls = 0u32;
    let mut fast = false;
    let mut pressed = [0.0f32; KEY_COUNT];

    loop {
        let now = Instant::now();
        if now >= next_poll {
            next_poll = now + if demo { Duration::from_millis(300) } else { POLL };
            if modified(&path) != config_time {
                let (new, warnings) = Config::load(&path);
                if new.keyboard != config.keyboard {
                    lights = None; // device list changes
                }
                config = new;
                config_time = modified(&path);
                if let Some(w) = warnings.into_iter().next() {
                    fail(w);
                }
            }
            let reading = if demo {
                sweep = if sweep < 52.0 { sweep + 0.5 } else { 32.0 };
                Some(sweep)
            } else if !config.sensor {
                FAN_DUTY_KNOWN.store(false, Ordering::Relaxed);
                FAN_FAULT.store(false, Ordering::Relaxed);
                Some(config.fixed_temp)
            } else {
                if sensor.is_none() {
                    match Sensor::open() {
                        Ok(s) => sensor = Some(s),
                        Err(e) => fail(e),
                    }
                }
                if let Some(Ok(Some((duty, stopped)))) = sensor.as_mut().map(Sensor::fan_status) {
                    FAN_DUTY.store(duty, Ordering::Relaxed);
                    FAN_DUTY_KNOWN.store(duty != 0xFF, Ordering::Relaxed);
                    // Two stopped readings in a row, so one bad sample does not raise the alarm.
                    stopped_polls = if stopped && duty != 0xFF { stopped_polls + 1 } else { 0 };
                    FAN_FAULT.store(stopped_polls >= 2, Ordering::Relaxed);
                }
                match sensor.as_mut().map(Sensor::read) {
                    Some(Ok(t)) => t,
                    Some(Err(e)) => {
                        fail(e);
                        None
                    }
                    None => None,
                }
            };
            if let Some(t) = reading {
                smoothed = Some(smoothed.map_or(t, |old| old + config.smoothing * (t - old)));
            }
        }

        // UPS: checked every pass (a cheap call), so a power cut shows within a moment.
        let battery = match config.ups_test {
            test if test >= 0.0 => Some(test as u8),
            _ if config.ups => battery_power(),
            _ => None,
        };
        UPS_PERCENT.store(battery.unwrap_or(255), Ordering::Relaxed);
        // In the last stretch the whole keyboard dims: full at `ups_red`, a tenth when empty.
        let dimmed = match battery {
            Some(percent) if (percent as f32) < config.ups_red => (10.0 + 90.0 * percent as f32 / config.ups_red) as u8,
            _ => 255,
        };
        KEYBOARD_DIM.store(dimmed, Ordering::Relaxed);
        if let Some(t) = smoothed {
            let mouse_colour = match battery {
                Some(percent) => config.battery(percent as f32),
                None => config.scale(t),
            };
            let [r, g, b] = dim(mouse_colour, config.mouse_brightness);
            let packed = 1 << 24 | (r as u32) << 16 | (g as u32) << 8 | b as u32;
            MOUSE_COLOUR.store(if config.mouse { packed } else { 0 }, Ordering::Relaxed);
            if lights.is_none() && now >= next_connect {
                match Lights::connect(config.keyboard) {
                    Ok(l) => lights = Some(l),
                    Err(e) => {
                        fail(format!("OpenRGB: {e}"));
                        next_connect = now + POLL;
                    }
                }
            }
            if let Some(l) = lights.as_mut() {
                // Every FRAME all devices are updated; in between, only the keyboard, and only
                // while something on it is changing quickly.
                let full = now >= next_full;
                if full {
                    next_full = now + FRAME;
                }
                if full || fast {
                    if let Err(e) = l.frame(&config, t, started.elapsed().as_secs_f32(), !full, &pressed) {
                        fail(format!("OpenRGB: {e}"));
                        lights = None; // reconnect after a pause
                        next_connect = now + POLL;
                    }
                }
            }
        }
        // The turbo key (F16, or F15) toggles turbo cooling on each new press.
        // SAFETY: GetAsyncKeyState takes no pointers; the top bit means "currently down".
        let down = config.turbo_key && config.sensor && unsafe { GetAsyncKeyState(if config.turbo_f15 { 0x7E } else { 0x7F }) } < 0;
        let toggled = down && !turbo_key_down;
        turbo_key_down = down;
        if (toggled || turbo_restore) && !demo && config.sensor {
            let want = toggled && !TURBO_ON.load(Ordering::Relaxed);
            if sensor.is_none() {
                sensor = Sensor::open().map_err(&mut fail).ok();
            }
            let result = match (sensor.as_mut(), want) {
                (Some(s), true) => s.turbo_on().map(|saved| turbo_saved = saved),
                (Some(s), false) => s.turbo_off(&turbo_saved).map(|_| turbo_saved.clear()),
                (None, _) => Err("turbo: sensor chip not available".into()),
            };
            match result {
                Ok(()) => {
                    turbo_restore = false;
                    TURBO_ON.store(want, Ordering::Relaxed);
                    let text: String = turbo_saved.iter().map(|(c, m, v)| format!("{c} {m} {v}\n")).collect();
                    let _ = if text.is_empty() { std::fs::remove_file(&turbo_file) } else { std::fs::write(&turbo_file, text) };
                }
                Err(e) => fail(e),
            }
        }
        let on = config.keyboard && lights.is_some();
        // Follow key presses, and in the joystick profile the stick keys' depth.
        let typing = on
            && config.keys_reactive
            && poll_keys(&mut pressed, TICK.as_secs_f32() / config.press_fade.max(0.001));
        let shown = match config.profile {
            -1 => PROFILE.load(Ordering::Relaxed),
            forced => forced as u8,
        };
        let stick = on && config.stick_reactive && !analog_keys(shown).is_empty();
        WANT_DEPTH.store(if stick { shown } else { 0 }, Ordering::Relaxed);
        fast = typing || stick || battery.is_some() || CLAUDE.iter().any(|level| level.load(Ordering::Relaxed) > 0)
            || (0..3).any(|i| {
                let level = SLOT_LEVEL[i].load(Ordering::Relaxed);
                (level > 0 && level < 255) || (level > 0 && SLOT_KIND[i].load(Ordering::Relaxed) == 2)
            });
        CLAUDE_KEYS.store(config.claude && config.claude_keys, Ordering::Relaxed);
        UNMUTE.store(config.unmute_speakers, Ordering::Relaxed);
        PROFILE_TOGGLE.store(config.profile_toggle, Ordering::Relaxed);
        for slot in 0..3 {
            SLOT_VK[slot].store(config.claude_slot_keys[slot], Ordering::Relaxed);
        }
        sleep(if on && (config.keys_reactive || stick) { TICK } else { FRAME });
    }
}
