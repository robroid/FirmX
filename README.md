# FirmX

so basically i made a desktop app called FirmX because i wanted something way cleaner and faster than the stock software for my peripherals, and somehow one thing snowballed into another and now it is a whole native rust app on windows with a mouse driver, a headset panel, and an entire audio engine jammed inside it.

right now FirmX supports the **ajazz aj139 pro 4k** mouse, the **fantech studio pro whg03p** headset, and the built in **robx audio engine**. later on i still want to add keyboards like the **ajazz ak680 max** so all my desk gear lives in one place instead of juggling five ugly vendor apps, blabla...

## what even is this thing

it is written in pure rust with `eframe` and `egui` for the ui and `windows-sys` for all the low level windows plumbing, so there is zero electron bloat eating half your ram just to tweak a mouse light or boost some bass.

- for the **ajazz aj139 pro 4k**, it talks directly to the mouse and receiver over windows hid using the 17 byte compx protocol (`PROTOCOL.md` has the hex tables, flash maps, and all that nerdy stuff if you care). it supports the 4k receiver, 1k receiver, and wired usb c mode, and if you plug the cable in while the 4k dongle is sitting in your pc, it hot switches mouse control to wired while keeping a second handle open for the 4k receiver light.
- for audio, **robx audio engine** ships as a native 64 bit vst2 dll (`robx_dsp.dll`) that plugs into equalizer apo with zero custom kernel drivers (so anti cheats stay chill), and FirmX talks to it through a lock free live parameter file so dragging sliders stays smooth with zero reloads.
- for the **fantech studio pro whg03p**, it uses pure windows core audio com for hardware volume, mute, live peak meters, wired/2.4g/bluetooth detection, and low latency wasapi sidetone monitoring.

## device support

- **supported right now**: ajazz aj139 pro 4k mouse (4k receiver, 1k receiver, and wired usb c)
- **supported right now**: fantech studio pro whg03p headset (plus robx audio engine on windows playback and mic devices)
- **planned for later**: ajazz ak680 max keyboard

basically i am adding gear as it actually sits on my desk instead of pretending everything works on day one.

## features (or whatever i accidentally built)

### ajazz aj139 pro 4k mouse
- **lighting**: mouse dpi led mode (off, fixed, flicker), brightness, and speed, plus 4k receiver rgb power toggle, solid color, battery tier colors, and rainbow/battery effects with idle aware pausing (because writing to the dongle takes ~85 ms and hammers its internal flash if you spam it nonstop). also tracks session dongle writes.
- **performance**: polling rate across 125 hz to 4000 hz with separate memory for 4k, 1k, and wired mode, plus a live win32 `wm_input` polling rate meter with a sparkline and peak hz readout so you can whip your mouse around and admire big numbers.
- **dpi & sensor**: up to 6 dpi stages (50 to 26000 in steps of 50) with split x/y dpi and per stage colors, lod (1 mm or 2 mm), debounce, sleep timeout, motion sync, angle snapping, ripple control, peak performance mode, sensor power mode (low/high/max), and wireless long range mode.
- **buttons**: interactive top down mouse map to remap all 6 slots (left/right/middle click, back, forward, dpi loop/plus/minus, polling rate switch, or disabled, and so on).
- **system**: windows pointer precision and mouse speed controls right inside FirmX, usb disconnect diagnostics, `fix_usb_disconnects.ps1`, official mouse app detection (leaving the ak680 max keyboard driver alone), and settings backup.

### robx audio engine & fantech studio pro whg03p
- **two dsp engines**: switch between **robx engine** and **boom3d engine** right in the app or from the tray menu.
- **rob3d virtual 7.1 spatializer**: virtual 7.1 surround modes (studio 2.0, tactical 7.1, nearfield 7.1, cinema 7.1), speaker test sweeps and individual channel pings, muteable speakers, smooth detent rail sliders with clickable ghost underline number chips so you can just type exact numbers instead of pixel hunting, spatial width, diffused ambience, sub bass punch, dual band fidelity exciter, pitch shifter with quick step buttons, night mode drc, balance, and a safety limiter, you know the drill.
- **10 band parametric equalizer**: live click free 32 hz to 16 khz sliders with preamp, smooth animated curve nodes, presets (studio flat, robroidx, robroid, fps footsteps, warm music, cinema, vocal, custom), saveable custom eq profiles, and direct profile importing from FirmX json or boom 3d (`BoomDB.sqlite` / `Boom.json`).
- **mic studio**: 80 hz rumble filter, 4 band adaptive spectral enc noise cancellation, voice clarity leveling, low latency wasapi sidetone, and 11 live mic effects / voice changers (normal, announcer, radio, deep, monster, kid, minion, female, male, electro, magic) powered by spectral pitch shifting.
- **app mixer**: per app volume mixer right inside FirmX with real app icons pulled from the executables, plus quick output device switching.
- **engine setup & safety**: deploys a trimmed down dll only equalizer apo (gplv2) hook engine into `C:\Program Files\FirmX\engine` (no extra gui bloat, no update checker popup, no start menu junk), attaches your devices automatically, warns if a conflicting boom 3d virtual driver is still hanging around, and plays clean volume feedback sounds.

### system overlay, tray, updates, and quality of life
- native win32 click through **system overlay (osd)** that floats on top of games and desktop without stealing focus, with 4 styles (capsule pill, segment bar, telemetry card, compact strip), 8 screen edge/corner positions, live preview pinning, opacity/duration/size/offset controls, category toggles (volume, audio/mic, mouse), and live reactive speaker, mic, rob3d, eq, and aj139 dpi led icons.
- 11 customizable global hotkeys (including quick output device switching, mute toggles, volume steps, robx/eq/rob3d toggles, mouse light/refresh, and show FirmX) with conflict/app collision warnings and per hotkey notification bell toggles.
- dynamic battery percentage tray icon with exact voltage tooltip, charging and low battery animations, low battery warning notifications, custom rounded notification icons, and a music reactive robx tray icon that calms down when audio is idle.
- beefed up right click tray menu to jump straight to mouse or robx tabs, switch mouse dpi stage and polling rate, toggle mouse light (solid, blink, off), toggle 4k receiver solid mode, match dpi color (remembered across mode switches), battery mode, or off, toggle robx master/eq/mic mute/headset mute, pick dsp engine, cycle surround modes, switch output devices and eq profiles, check for updates, toggle start with windows, or quit straight from either tray icon.
- built in about modal with firmware versions, direct github link, and a github releases update checker with a tiny indicator dot when a newer version drops.
- single instance guard, panic crash logger, proper windows app identity (`FirmX.App`) and clean installer shutdown handling, dark obsidian titlebar so it never flashes blinding white, and proper overlapped hid cancellation so unplugging stuff does not blow up the stack.
- installs cleanly into `C:\Program Files\FirmX` on 64 bit windows while saving `settings.json`, `crash.log`, and `backups\` inside `%APPDATA%\FirmX` (auto migrating older per user settings), and cleanly unhooks/removes the dll only engine on uninstall.

## building it yourself

you need rust on windows (it leans heavily on win32 and core audio apis so mac and linux are not really invited to the party, sorry).

```powershell
cargo build --release --workspace
```

that compiles both `target\release\FirmX.exe` and `target\release\robx_dsp.dll` (and `build.rs` embeds the icon and version metadata if the windows sdk `rc.exe` is installed).

if you want the proper windows setup installer with optional desktop shortcut, start with windows task, and bundled `robx_dsp.dll`, run:

```powershell
.\build_installer.ps1
```

or double click `Build FirmX Installer.bat`. it builds the workspace in release mode, grabs inno setup 6 (or installs it with winget if missing), bumps the patch version on rebuilds, and drops `dist\FirmX-Setup-vX.Y.Z.exe` in your lap, etc.

## running the tests

```powershell
cargo test
```

checks the 0x55 packet checksums, paw3395 dpi math, hex parsing, connection detection, tray icon rendering, update checker parsing, layout math, and audio dsp helpers, and all that noisy stuff.

## fixing random usb disconnects

if your mouse receiver keeps cutting out or freezing on windows, open powershell as administrator and run:

```powershell
powershell -ExecutionPolicy Bypass -File .\fix_usb_disconnects.ps1
```

it disables hub power saving for usb hubs and ajazz interfaces and turns off usb selective suspend on your active power plan.

## thanks

- huge thanks to **boom3d** for inspiring the eq and giving me the itch to build my own audio tuning setup inside FirmX.
- shoutout to **equalizer apo** for making driverless system wide vst2 audio processing possible on windows without sketchy kernel drivers.
- shoutout to **signalsmith stretch** (mit license) for the spectral pitch shifting design used inside `robx_dsp`.

## notes and warnings

- dangerous opcodes like factory reset (`0x09`) and dfu bootloader update mode (`0x0d`) are intentionally left out so nobody accidentally bricks their mouse.
- please do not stream nonstop rgb animations to the 4k dongle unless you really enjoy flash wear and tiny mouse stutters.
- equalizer apo engine files are deployed as dll only under `C:\Program Files\FirmX\engine` when you enable robx audio engine, and uninstalling FirmX detaches the audio hooks and cleans it up.
- local files like `settings.json`, `target/`, `dist/`, `backups/`, and `docs/` are gitignored so your personal mess stays on your pc. (installed copies keep your settings, logs, and backups in `%APPDATA%\FirmX`.)
- this is a hobby project built for my own desk setup, so use it at your own risk, have fun, and enjoy FirmX.
