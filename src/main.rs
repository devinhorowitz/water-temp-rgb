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

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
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
# Keyboard profile to show: -1 = ask the keyboard (follows F13/F14/F15), 0 = none,
# 1, 2 or 3 = force that one. Profile 3 is the joystick profile.
profile = -1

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
    keyboard: bool,
    keyboard_brightness: f32,
    keyboard_black_brightness: f32,
    accent: [f32; 3],
    accent_brightness: f32,
    overheat: f32,
    marker: [f32; 3],
    marker_brightness: f32,
    stick: [f32; 3],
    profile: i8,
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
            keyboard: false,
            keyboard_brightness: 0.0,
            keyboard_black_brightness: 0.0,
            accent: [0.0; 3],
            accent_brightness: 0.0,
            overheat: 100.0,
            marker: [0.0; 3],
            marker_brightness: 0.0,
            stick: [0.0; 3],
            profile: 0,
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
                Some(("keyboard", [v])) => { self.keyboard = *v != 0.0; true }
                Some(("keyboard_brightness", [v])) => { self.keyboard_brightness = v.clamp(0.0, 1.0); true }
                Some(("keyboard_black_brightness", [v])) => { self.keyboard_black_brightness = v.clamp(0.0, 1.0); true }
                Some(("accent_brightness", [v])) => { self.accent_brightness = v.clamp(0.0, 1.0); true }
                Some(("marker_brightness", [v])) => { self.marker_brightness = v.clamp(0.0, 1.0); true }
                Some(("overheat", [v])) => { self.overheat = *v; true }
                Some(("profile", [v])) => { self.profile = v.clamp(-1.0, 3.0) as i8; true }
                Some(("accent", [r, g, b])) => { self.accent = [*r, *g, *b].map(|c| c.clamp(0.0, 255.0)); true }
                Some(("marker", [r, g, b])) => { self.marker = [*r, *g, *b].map(|c| c.clamp(0.0, 255.0)); true }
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

    /// Colour of one memory LED. `led` counts along the stick, `stick` across.
    fn ripple(&self, t: f32, seconds: f32, led: usize, stick: usize) -> [u8; 3] {
        let pos = led as f32 / self.ripple_length + stick as f32 * 0.25;
        dim(self.wave(t, seconds, pos), self.brightness)
    }

    /// Colour of one keyboard LED, by its index in the Q6 HE's LED order.
    fn key(&self, t: f32, seconds: f32, led: usize, profile: u8, depth: [f32; 4], pressed: f32) -> [u8; 3] {
        let base = self.key_base(t, seconds, led, profile, depth);
        // In the joystick profile the stick keys show their analog depth instead.
        let analog = profile == 3 && self.stick_reactive && KEYS_STICK.contains(&led);
        if pressed <= 0.0 || analog {
            return base;
        }
        let target = dim(self.press, self.press_brightness);
        [0, 1, 2].map(|c| (base[c] as f32 + (target[c] as f32 - base[c] as f32) * pressed) as u8)
    }

    /// Colour of one keyboard LED before the key-press highlight.
    fn key_base(&self, t: f32, seconds: f32, led: usize, profile: u8, depth: [f32; 4]) -> [u8; 3] {
        let tau = std::f32::consts::TAU;
        if KEYS_RED.contains(&led) {
            return if t >= self.overheat {
                dim([255.0, 0.0, 0.0], 0.55 + 0.45 * (tau * seconds).sin())
            } else {
                dim(self.accent, self.accent_brightness)
            };
        }
        if let (3, Some(i)) = (profile, KEYS_STICK.iter().position(|&k| k == led)) {
            let pulse = (tau * seconds / 3.0).sin();
            if !self.stick_reactive {
                return dim(self.stick, 0.6 + 0.25 * pulse);
            }
            // Resting: a dim slow pulse. Pressed: brighter with depth, whitening near the bottom.
            let d = press(depth[i]);
            let idle = 0.22 + 0.06 * pulse;
            let white = d * d; // pure white at the bottom
            return dim(self.stick.map(|c| c + (255.0 - c) * white), idle + (1.0 - idle) * d);
        }
        let marked = (1..=3).contains(&profile) && led == KEYS_PROFILE[profile as usize - 1];
        // Num Lock is left alone: the keyboard's firmware draws its own indicator on that key.
        if marked && profile == 3 {
            // The joystick profile's marker pulses in the stick colour so it is hard to miss.
            let beat = 0.5 + 0.5 * (tau * seconds / 1.2).sin();
            return dim(self.stick.map(|c| c + (255.0 - c) * 0.25 * beat), 0.3 + 0.7 * beat);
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
const KEYS_STICK: [usize; 4] = [43, 63, 64, 65];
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

#[link(name = "user32")]
extern "system" {
    fn GetAsyncKeyState(key: i32) -> i16;
}


type OpenFn = unsafe extern "system" fn(*mut Handle) -> i32;
type LoadFn = unsafe extern "system" fn(Handle, *const u8, usize) -> i32;
type ExecFn =
    unsafe extern "system" fn(Handle, *const u8, *const u64, usize, *mut u64, usize, *mut usize) -> i32;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

// ---------------------------------------------------------------- sensor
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

/// How far W, A, S and D are pressed, in 1/60 mm (about 240 at the bottom).
static DEPTH: [AtomicU8; 4] = [AtomicU8::new(0), AtomicU8::new(0), AtomicU8::new(0), AtomicU8::new(0)];
/// Matrix (row, column) of W, A, S, D on the Q6 HE, in the order of `KEYS_STICK`.
const STICK_MATRIX: [(u8, u8); 4] = [(2, 2), (3, 1), (3, 2), (3, 3)];
/// Whether the main loop wants key depths right now.
static WANT_DEPTH: AtomicBool = AtomicBool::new(false);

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

/// Background thread: keeps `PROFILE` current. Read-only; never changes keyboard settings.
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
                while let (Some(profile), Some(effect)) = (query_profile(file), query_effect(file)) {
                    PROFILE.store(profile, Ordering::Relaxed);
                    EFFECT.store(effect, Ordering::Relaxed);
                    // Between profile checks, follow the stick keys closely when asked to.
                    let until = Instant::now() + Duration::from_millis(250);
                    while Instant::now() < until {
                        if WANT_DEPTH.load(Ordering::Relaxed) {
                            for (slot, key) in DEPTH.iter().zip(STICK_MATRIX) {
                                slot.store(query_depth(file, key).unwrap_or(0), Ordering::Relaxed);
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

// ---------------------------------------------------------------- OpenRGB client
struct Lights {
    stream: TcpStream,
    /// (device index, LED count, is the keyboard)
    devices: Vec<(u32, u16, bool)>,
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

/// Returns (name, location, LED count) from a controller description.
fn parse_controller(blob: &[u8]) -> Option<(String, String, u16, Vec<u32>)> {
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
    Some((name, location, c.u16()?, effects))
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
            if let Some((name, location, leds, effects)) = parse_controller(&reply(&mut s, 1)?) {
                let keyboard = name.contains(KEYBOARD_NAME_FILTER) && leds as usize == KEY_COUNT;
                if (name.contains(DEVICE_NAME_FILTER) || (keyboard && with_keyboard)) && leds > 0 {
                    send(&mut s, i, 1100, &[])?; // switch to direct ("custom") mode
                    devices.push((i, leds, keyboard));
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
            for &(device, _, keyboard) in &self.devices {
                if keyboard {
                    send(&mut self.stream, device, 1100, &[])?;
                }
            }
            self.asserted = Instant::now();
        }
        let depth = DEPTH.each_ref().map(|d| d.load(Ordering::Relaxed) as f32 / 230.0);
        let mut stick = 0;
        for &(device, leds, keyboard) in &self.devices {
            if keyboard_only && !keyboard {
                continue;
            }
            let mut p = Vec::with_capacity(6 + leds as usize * 4);
            p.extend_from_slice(&(6 + leds as u32 * 4).to_le_bytes());
            p.extend_from_slice(&leds.to_le_bytes());
            for led in 0..leds as usize {
                let [r, g, b] = if keyboard {
                    config.key(t, seconds, led, profile, depth, pressed[led])
                } else {
                    config.ripple(t, seconds, led, stick)
                };
                p.extend_from_slice(&[r, g, b, 0]);
            }
            send(&mut self.stream, device, 1050, &p)?; // update LEDs
            stick += usize::from(!keyboard);
        }
        Ok(())
    }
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

    if args.iter().any(|a| a == "--probe") {
        match Sensor::open().and_then(|mut s| s.probe()) {
            Ok(text) => say(&text),
            Err(e) => say(&format!("error: {e}")),
        }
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
    let started = Instant::now();
    let mut next_poll = started;
    let mut next_connect = started;
    let mut next_full = started;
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
            } else {
                if sensor.is_none() {
                    match Sensor::open() {
                        Ok(s) => sensor = Some(s),
                        Err(e) => fail(e),
                    }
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

        if let Some(t) = smoothed {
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
        let on = config.keyboard && lights.is_some();
        // Follow key presses, and in the joystick profile the stick keys' depth.
        let typing = on
            && config.keys_reactive
            && poll_keys(&mut pressed, TICK.as_secs_f32() / config.press_fade.max(0.001));
        let stick = on
            && config.stick_reactive
            && matches!((config.profile, PROFILE.load(Ordering::Relaxed)), (3, _) | (-1, 3));
        WANT_DEPTH.store(stick, Ordering::Relaxed);
        fast = typing || stick;
        sleep(if on && (config.keys_reactive || stick) { TICK } else { FRAME });
    }
}
