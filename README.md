# FirmX

so basically i made a desktop app called FirmX because i wanted something way cleaner and faster than the stock software for my peripherals, and honestly one thing led to another and now it is a whole native rust app on windows with way too much stuff crammed into it.

right now FirmX only supports the **ajazz aj139 pro 4k** mouse, because that is what is sitting on my desk right now. later on i plan to also add support for headphones like the **fantech studio pro** and keyboards like the **ajazz ak680 max**, so everything can live in one spot instead of installing three clunky vendor apps, bla bla bla.

## what even is this thing

for the aj139 pro 4k, it talks directly to the mouse and the 4k receiver over windows hid using the 17 byte compx protocol (there is a whole breakdown in `PROTOCOL.md` if you enjoy reading hex tables, flash maps, and all that good stuff). it uses `eframe` and `egui` for the ui and pure `windows-sys` for all the low level plumbing, so there is no electron bloat eating half your ram just to turn off a tiny little light on a dongle.

it supports the 4k receiver, 1k receiver, and wired usb c mode, and if you plug the cable in while the 4k dongle is still chilling in your pc, it hot switches mouse control to wired while keeping a second handle open for the 4k receiver light. pretty neat if you ask me, etc.

## planned device support

- **supported right now**: ajazz aj139 pro 4k mouse (4k receiver, 1k receiver, and wired usb c)
- **planned for later**: fantech studio pro headphones
- **planned for later**: ajazz ak680 max keyboard

basically i am building it out one piece of gear at a time instead of pretending everything works on day one.

## features (or whatever i ended up building)

### lighting
- control the mouse dpi led mode (off, fixed, flicker), brightness, and speed.
- control the 4k receiver rgb light directly, toggle it on or off, pick a solid color, or let it follow your battery level with custom high, mid, and low tier colors and brightness.
- run simple effects like rainbow or battery mode with adjustable pace (gentle, medium, smooth) and an option to pause writes while you are actively moving the mouse, because writing to the dongle takes around 85 ms and hammers its internal flash if you spam it nonstop.
- tracks how many times the dongle got written to during your session just so you know what is going on.

### performance
- change polling rate across 125 hz, 250 hz, 500 hz, 1000 hz, 2000 hz, and 4000 hz depending on how you are connected, and it remembers separate polling rates for 4k, 1k, and wired mode.
- built in live polling rate meter that reads real win32 `wm_input` timestamps instead of relying on monitor refresh rate, complete with a sparkline and peak hz readout so you can whip your mouse around and admire the numbers.
- configure up to 6 dpi stages (50 to 26000 dpi in steps of 50), pick separate x and y dpi, customize each stage color, and switch the active stage.
- tweak lift off distance (1 mm or 2 mm), debounce time, sleep timeout, motion sync, angle snapping, ripple control, peak performance mode and timeout, sensor power mode (low power, high power, or max power), and wireless long range mode.

### buttons
- interactive top down mouse map showing the main buttons, side buttons, scroll wheel click, and dpi button.
- remap all 6 slots to left click, right click, middle click, back, forward, dpi loop, dpi plus, dpi minus, polling rate switch, or disabled, and so on.

### system and stability
- quick toggles and controls for windows pointer precision (enhance pointer precision) and windows mouse speed right inside FirmX so you do not have to dig through three different control panels.
- checks common windows usb disconnect culprits like usb selective suspend and hub power saving, and bundles `fix_usb_disconnects.ps1` if you want to run it as administrator to stop windows from randomly putting your dongle to sleep.
- backs up your settings and checks whether the official mouse app is running at the same time (while leaving the ajazz driver for your ak680 max alone).

### system tray, updates, and quality of life
- renders a dynamic battery percentage right in the windows taskbar tray icon, with a tooltip showing the exact voltage and status.
- shows charging and low battery animations, sends a warning notification when the battery drops below your chosen threshold, and even lets you test the low battery alert.
- right click tray menu to open FirmX, refresh the device, check for updates, toggle the 4k receiver light, toggle start with windows (minimized to tray), or quit.
- built in about modal with firmware versions, a direct github link, and a github releases update checker (with a little indicator dot when a newer version pops up).
- single instance guard so launching FirmX again just wakes up the existing window instead of spawning five copies of itself.
- dark obsidian titlebar and window icon so it does not flash blinding white when you open or resize it.

## building it yourself

you just need rust on windows (it uses win32 apis so mac and linux are not really a thing here, sorry).

```powershell
cargo build --release
```

the compiled binary shows up at `target\release\FirmX.exe`, and `build.rs` automatically embeds the icon and version info if the windows sdk `rc.exe` is around.

if you want an actual windows setup installer with optional desktop shortcut and start with windows tasks, just run:

```powershell
.\build_installer.ps1
```

or double click `Build FirmX Installer.bat`. it compiles the release exe, grabs inno setup 6 (or installs it via winget if it is missing), bumps the patch version on rebuilds, and spits out `dist\FirmX-Setup-vX.Y.Z.exe`. you get the idea.

## running the tests

```powershell
cargo test
```

covers the 0x55 packet checksum math, paw3395 dpi encoding round trips, hex parsing, connection classification, icon rasterization, and update checks, bla bla bla.

## fixing random usb disconnects

if your receiver keeps cutting out or freezing on windows, open powershell as administrator and run:

```powershell
powershell -ExecutionPolicy Bypass -File .\fix_usb_disconnects.ps1
```

it turns off hub power saving for your usb hubs and ajazz interfaces and disables usb selective suspend on the active power plan.

## notes and warnings

- dangerous opcodes like factory reset (`0x09`) and dfu bootloader update mode (`0x0d`) are intentionally left out so nobody accidentally bricks their mouse.
- please do not stream nonstop rgb animations to the 4k dongle unless you like flash wear and tiny mouse stutters.
- local files like `settings.json`, `target/`, `dist/`, and `backups/` are gitignored so your personal config stays on your machine.
- this is a hobby project made for fun and my own desk setup, so use it at your own risk, bla bla bla, and enjoy FirmX.
