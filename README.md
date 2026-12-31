# water-temp-rgb

Colours RGB memory by custom-loop water temperature, so the loop's state is visible at a glance:
blue when cold, green in the normal range, amber and red as the water heats up.

A single small Windows binary (about 300 KB, no dependencies beyond the Rust standard library).

## How it works

- **Temperature**: reads one register of the motherboard's Nuvoton NCT6701D hardware monitor
  (the `T_Sensor` header) through the [PawnIO](https://pawnio.eu) driver and its `LpcIO` module.
  No monitoring application needs to be running.
- **Lights**: sends a colour to [OpenRGB](https://openrgb.org)'s SDK server over TCP.
- The temperature is smoothed, so the colour drifts instead of flickering.
- A slow ripple (brightness and a slight colour shift) travels along each stick for some
  visual interest.

## Requirements

- Windows 10/11 x64, run **as administrator** (PawnIO requires it).
- OpenRGB installed and running with its SDK server enabled (default port 6742).
  OpenRGB installs PawnIO and ships `LpcIO.bin`.
- Built and tested on an ASUS ROG STRIX X870-I GAMING WIFI with Corsair Vengeance RGB DDR5.

## Settings

The look is set in `water-temp-rgb.conf`, next to the executable. The program creates it with
the defaults on first run (see `water-temp-rgb.conf.example`) and reloads it within a few
seconds of a save, so no restart or rebuild is needed.

| Key | Meaning |
|---|---|
| `brightness` | Overall LED brightness, 0.0 to 1.0 |
| `smoothing` | How quickly the colour follows the temperature, 0.01 to 1.0 |
| `ripple_depth`, `ripple_hue` | Ripple brightness swing (fraction) and colour swing (degrees C); 0 for a flat colour |
| `ripple_period`, `ripple_length` | Seconds per wave and wavelength in LEDs |
| `stop = C, R, G, B` | One point of the colour scale; at least two, coldest first |

Lines that cannot be read are ignored and reported in `water-temp-rgb.log`.

## Keyboard (Keychron Q6 HE)

With `keyboard = 1` the program also lights a Keychron Q6 HE through OpenRGB, in zones chosen
for a keycap set with white alphanumerics and numpad, black modifiers and red Esc, Enter and
arrows:

| Keys | Lighting |
|---|---|
| White keys | Water colour with the ripple |
| Black keys | Water colour, dim and flat |
| Esc, Enter, arrows | Steady `accent` colour; they pulse red above the `overheat` temperature |
| F13 / F14 / F15 | The one for the active analog profile is lit in the `marker` colour; the joystick profile's pulses in the `stick` colour |
| Any key | Switches to the `press` colour while Windows reports it held, then fades back |
| W, A, S, D | `stick` colour while profile 3 (joystick) is active: dim at rest, brighter and whiter the further each key is pressed, with a glow on the neighbouring keys |
| Flight keys | In profile 2 (flight): W, A, S, D, Q, E, Space and Left Ctrl in the `flight` colour, brightening with depth |
| F1-F4, F9-F12 | Radiator fan speed, mirrored: F1 and F12 light at `fan_bar_min` duty, filling inward to F4 and F9 at `fan_bar_max` |
| F5-F8 | Pulse in the `turbo` colour while turbo cooling is on |
| F16 (F15 with `turbo_key = 15`) | Toggles turbo cooling; pulses in the `turbo` colour while it is on |
| F1-F12 | Blink red while the pump or the radiator fans read 0 RPM |
| Num Lock | Left to the keyboard's own indicator |

The active profile is read from the keyboard over its raw HID interface with Keychron's
read-only "profiles info" request (`A9 10`), four times a second, so the marker follows the
profile keys with no firmware change. The firmware reloads its saved effect after a profile
switch; the program notices that (VIA "get RGB effect") and asks OpenRGB for direct mode again.
With `profile_toggle = 1` the program switches profiles itself, for keyboards with fewer
spare keys: F13 latches the flight profile and F14 the joystick profile, and pressing the lit
key again returns to typing (profile 1). It uses Keychron's "select profile" request
(`A9 11 index`), the same thing the keyboard's own profile keys do. Map those two keys to
plain F13 and F14 in Keychron Launcher first; F15 is then free.

Key depth for the stick keys comes from Keychron's read-only "realtime travel" request
(`A9 30 row col`); while profile 3 is active the keyboard is redrawn about 40 times a second.
Held keys are found with `GetAsyncKeyState`, 40 times a second; that state is used only for the
lights and is never stored or sent. Fn and numpad Enter cannot be told apart this way and do
not light.
The zone key lists are constants in `src/main.rs` (`KEYS_RED`, `KEYS_BLACK`, ...).

## Claude Code activity ring

With `claude = 1` the eight numpad keys around 5 show what Claude Code sessions are doing: a
light with a fading tail circles while any session is working, the ring swells and fades
while one is waiting for you (a permission prompt or a question), and it glows once when the
last one finishes. Every change cross-fades with the keys' usual colour.

Claude Code reports its state through hooks. Each hook runs this program in a mode that
needs no rights and touches no hardware:

    water-temp-rgb.exe --claude working|waiting|idle|end

It reads the hook's JSON from stdin, takes only the session id from it, and writes the state
word to `claude\<session id>` next to the program. The running program reads that folder four
times a second. A "working" state older than 15 minutes, or "waiting" older than an hour, is
ignored, so a closed or crashed session cannot leave the ring running.

Hooks to add under `hooks` in `~/.claude/settings.json` (exec form, so no shell is involved):
`UserPromptSubmit`, `PostToolUse`, `PostToolUseFailure` and `PermissionDenied` report
`working`; `PermissionRequest`, `Elicitation` and `PreToolUse` matching `AskUserQuestion`
report `waiting`; `Stop` reports `idle`; `SessionEnd` reports `end`.

### Session keys (numpad / * -)

With `claude_keys = 1`, each session that is waiting for you or has finished takes one of
numpad `/`, `*` and `-`, oldest first. The key glows steadily for a finished session and
swells for one that is waiting. A session keeps its key until you tap the key or type in
that session.

While Num Lock is off the program claims the keys that hold a session, and a tap opens that
session in the Claude desktop app through its own link,
`claude://code/continue?session=<id>`. With Num Lock on, or with no session on a key, the
keys type as usual. The link is opened under a copy of the desktop shell's own token, so
nothing starts with this program's rights, and only an id of the app's own form (`local_` plus letters, digits and dashes) is
ever put in it. The hook records that id from `CLAUDE_CODE_HOST_SESSION_ID`; sessions
started in a terminal have none, so they show on the ring but take no key.

## On another PC (no water loop, another keyboard)

The Claude Code lights work on their own. On a PC with no loop:

1. Install OpenRGB, turn on its SDK server (port 6742), and check that it lists the keyboard.
2. Build the program (`cargo build --release`) and copy `water-temp-rgb.conf.example` next to
   the exe as `water-temp-rgb.conf`.
3. In the config set `sensor = 0`. The program then needs no admin rights and no driver; it
   never touches the sensor chip, and turbo, the fan bar and the fan alarm are off. Colours
   follow `fixed_temp`. Start it at login from a plain shortcut in the Startup folder.
4. Run `water-temp-rgb.exe --keys`. It lists every LED of every device by number and name.
   Put the numbers of the keys you want in `claude_ring` (clockwise) and `claude_slot_leds`,
   and the Windows key codes of the three session keys in `claude_slot_keys` (numpad `/ * -`
   are 111, 106, 109).
5. Merge `claude-hooks.example.json` into `~/.claude/settings.json`, with the exe's real path.

A Keychron keyboard other than the Q6 HE is lit plainly: one colour with the ripple, plus the
Claude lights. The zones, profile markers, press highlight and analog features are specific
to the Q6 HE. On a laptop set `ups = 0`, or the lights turn to the battery display whenever
it is unplugged. Whether OpenRGB can drive a given keyboard is up to OpenRGB; this path has
only been tested on the Q6 HE with the ring moved to other keys.

## UPS battery display

With `ups = 1` the program asks Windows (`GetSystemPowerStatus`) whether the PC is running on
battery; a USB-connected UPS appears there as a battery. While it is, the usual display is
replaced:

- F1-F12 become a gauge of six mirrored pairs that empties from the outside toward F6/F7,
  green when full through yellow to red at `ups_red` percent.
- The other rows lose their colour one at a time from the bottom.
- Below `ups_red` the whole keyboard dims with the remaining charge and F6/F7 blink.
- The memory and mouse show the gauge's colour.

The Q6 HE's firmware keeps only each key's hue and saturation and lights every key at one
board-wide brightness, so single keys cannot be dimmed or switched off: a key sent black shows
white. "Empty" keys are therefore white, and the final dimming changes the board-wide
brightness over raw HID (VIA value 3/1), without saving it to the keyboard. `ups_test` previews
the display at a given charge.

## Mouse (Logitech PRO 2 LIGHTSPEED)

With `mouse = 1` the mouse's logo shows the water colour. The program finds the LIGHTSPEED
receiver's HID++ interface itself and uses the RGB effects feature (0x8071): it takes software
control of the lighting and sets the fixed-colour effect in its non-saving form, so nothing is
written to the mouse's memory and onboard profiles are left alone. The colour is sent
when it changes noticeably and repeated every ten seconds, because after idling or sleeping
the mouse plays its own effect again while still reporting software control. The receiver's USB ID is a constant (`MOUSE_PATH_FILTER`).

## Speaker unmute (Sound Blaster G3)

The Sound Blaster G3 reports its speaker output as muted every time it powers up, so Windows
starts muted after each boot or replug. With `unmute_speakers = 1` the program clears that
mute for the first 15 seconds after the device appears; after that a mute is left alone, and
the volume is never changed. `--speakers` prints the current state, and `--speakers --unmute`
clears the mute once.

## Turbo cooling

F16 puts the radiator fans and the pump in manual mode at full duty by writing the chip's fan
control registers (the same ones LibreHardwareMonitor uses). Pressing it again writes back the
mode and value the firmware had, so the BIOS fan curves resume. The saved values are also kept
in `water-temp-rgb.turbo`, so a restart of the program hands the fans back; a reboot always
restores the BIOS settings. The fan channels are constants (`TURBO`, `RADIATOR_CHANNEL`,
`PUMP_CHANNEL`); find yours with `--fans` before enabling this on another board.

## Other boards

Hardware settings are compiled in, because the program runs as administrator and the config
file is an ordinary user file. They are constants at the top of `src/main.rs`:

| Constant | Meaning |
|---|---|
| `T_SENSOR_REG` | Hardware-monitor register of the water sensor (`0x495` on the X870-I) |
| `NUVOTON_CHIP_ID` | Super I/O chip ID (`0xD8`) |
| `DEVICE_NAME_FILTER` | OpenRGB devices to colour (`"Vengeance"`) |

The register differs between boards. Compare candidate registers against a monitoring tool
before trusting a value.

## Usage

```
water-temp-rgb            run in the background (no window)
water-temp-rgb --once     print the temperature and colour once
water-temp-rgb --demo     sweep 32-52 C without reading the sensor
water-temp-rgb --profile  print the keyboard profile and lighting effect (diagnostics)
water-temp-rgb --fans     print every fan channel's mode, duty and speed (read-only)
water-temp-rgb --probe    print the chip's setup registers and raw readings (diagnostics)
```

If something fails in the background, the last error is written to `water-temp-rgb.log`
next to the executable.

## Build

```
rustup toolchain install stable-x86_64-pc-windows-gnu
cargo build --release
```

## Safety notes

The program reads a temperature register. To address it, it writes the chip's index and bank
selectors (restoring the bank afterwards) and the standard Super I/O configuration-mode
enter/exit bytes at start-up. After a cold boot the firmware leaves the monitor's I/O space
locked (bit 4 of Super I/O global register 0x28), and every monitor register reads 0xFF; the
program clears that bit at start-up, as HWiNFO and LibreHardwareMonitor do. It takes the `Access_ISABUS.HTP.Method` mutex that other
monitoring tools use, so it does not collide with them. It changes no fan or sensor settings.
Use at your own risk.

## Credits

Register layout and detection sequence follow
[LibreHardwareMonitor](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor) (MPL-2.0).
Hardware access is provided by [PawnIO](https://github.com/namazso/PawnIO) and its modules.
