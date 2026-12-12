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
  visual interest. Set `RIPPLE_DEPTH` and `RIPPLE_HUE` to `0.0` for a flat colour.

## Requirements

- Windows 10/11 x64, run **as administrator** (PawnIO requires it).
- OpenRGB installed and running with its SDK server enabled (default port 6742).
  OpenRGB installs PawnIO and ships `LpcIO.bin`.
- Built and tested on an ASUS ROG STRIX X870-I GAMING WIFI with Corsair Vengeance RGB DDR5.

## Other boards

The settings are constants at the top of `src/main.rs`:

| Constant | Meaning |
|---|---|
| `T_SENSOR_REG` | Hardware-monitor register of the water sensor (`0x495` on the X870-I) |
| `NUVOTON_CHIP_ID` | Super I/O chip ID (`0xD8`) |
| `DEVICE_NAME_FILTER` | OpenRGB devices to colour (`"Vengeance"`) |
| `STOPS`, `BRIGHTNESS`, `ALPHA`, `POLL` | Colour scale, brightness, smoothing, poll interval |
| `RIPPLE_DEPTH`, `RIPPLE_HUE`, `RIPPLE_PERIOD`, `RIPPLE_LENGTH`, `FRAME` | Ripple strength, speed, wavelength, frame interval |

The register differs between boards. Compare candidate registers against a monitoring tool
before trusting a value.

## Usage

```
water-temp-rgb            run in the background (no window)
water-temp-rgb --once     print the temperature and colour once
water-temp-rgb --demo     sweep 32-52 C without reading the sensor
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
