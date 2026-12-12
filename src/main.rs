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

    fn colour(&self, t: f32) -> [u8; 3] {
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
        c.map(|v| (v * self.brightness) as u8)
    }

    /// Colour of one LED at `seconds` into the ripple. `led` counts along the stick, `stick` across.
    fn ripple(&self, t: f32, seconds: f32, led: usize, stick: usize) -> [u8; 3] {
        let tau = std::f32::consts::TAU;
        let pos = led as f32 / self.ripple_length + stick as f32 * 0.25;
        let bright = (tau * (seconds / self.ripple_period - pos)).sin();
        let hue = (tau * (seconds / (self.ripple_period * 1.6) + pos * 0.7)).sin();
        let gain = 1.0 + self.ripple_depth * bright;
        self.colour(t + self.ripple_hue * hue).map(|v| (v as f32 * gain).min(255.0) as u8)
    }
}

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

// ---------------------------------------------------------------- OpenRGB client
struct Lights {
    stream: TcpStream,
    /// (device index, LED count)
    devices: Vec<(u32, u16)>,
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

/// Returns (name, LED count) from a controller description.
fn parse_controller(blob: &[u8]) -> Option<(String, u16)> {
    let mut c = Cur(blob);
    c.take(8)?; // data size, device type
    let name = c.string()?;
    for _ in 0..4 {
        c.string()?; // description, version, serial, location
    }
    let modes = c.u16()?;
    c.take(4)?; // active mode
    for _ in 0..modes {
        c.string()?;
        c.take(36)?; // nine 32-bit fields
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
    Some((name, c.u16()?))
}

impl Lights {
    fn connect() -> std::io::Result<Lights> {
        let mut s = TcpStream::connect(OPENRGB_ADDR)?;
        s.set_read_timeout(Some(Duration::from_secs(3)))?;
        s.set_write_timeout(Some(Duration::from_secs(3)))?;
        send(&mut s, 0, 50, b"water-temp-rgb\0")?; // client name
        send(&mut s, 0, 0, &[])?; // controller count
        let count = reply(&mut s, 0)?;
        let count = u32::from_le_bytes(count.get(..4).and_then(|b| b.try_into().ok()).unwrap_or([0; 4]));
        let mut devices = Vec::new();
        for i in 0..count.min(64) {
            send(&mut s, i, 1, &[])?; // controller data
            if let Some((name, leds)) = parse_controller(&reply(&mut s, 1)?) {
                if name.contains(DEVICE_NAME_FILTER) && leds > 0 {
                    send(&mut s, i, 1100, &[])?; // switch to direct ("custom") mode
                    devices.push((i, leds));
                }
            }
        }
        if devices.is_empty() {
            return Err(std::io::Error::other("no matching RGB device in OpenRGB"));
        }
        Ok(Lights { stream: s, devices })
    }

    /// Sends one animation frame for water temperature `t`.
    fn frame(&mut self, config: &Config, t: f32, seconds: f32) -> std::io::Result<()> {
        for (stick, &(device, leds)) in self.devices.iter().enumerate() {
            let mut p = Vec::with_capacity(6 + leds as usize * 4);
            p.extend_from_slice(&(6 + leds as u32 * 4).to_le_bytes());
            p.extend_from_slice(&leds.to_le_bytes());
            for led in 0..leds as usize {
                let [r, g, b] = config.ripple(t, seconds, led, stick);
                p.extend_from_slice(&[r, g, b, 0]);
            }
            send(&mut self.stream, device, 1050, &p)?; // update LEDs
        }
        Ok(())
    }
}

// ---------------------------------------------------------------- main
/// Prints to the console we were started from (this is a windowless program).
fn say(msg: &str) {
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
    let started = Instant::now();
    let mut next_poll = started;
    let mut next_connect = started;

    loop {
        let now = Instant::now();
        if now >= next_poll {
            next_poll = now + if demo { Duration::from_millis(300) } else { POLL };
            if modified(&path) != config_time {
                let (new, warnings) = Config::load(&path);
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
                match Lights::connect() {
                    Ok(l) => lights = Some(l),
                    Err(e) => {
                        fail(format!("OpenRGB: {e}"));
                        next_connect = now + POLL;
                    }
                }
            }
            if let Some(l) = lights.as_mut() {
                if let Err(e) = l.frame(&config, t, started.elapsed().as_secs_f32()) {
                    fail(format!("OpenRGB: {e}"));
                    lights = None; // reconnect after a pause
                    next_connect = now + POLL;
                }
            }
        }
        sleep(FRAME);
    }
}
