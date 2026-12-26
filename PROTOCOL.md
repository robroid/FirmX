# Ajazz AJ139 Pro 4K — USB HID Protocol Reference (Compx / CH32V305)

Verified directly against your live **AJAZZ 2.4G 4K** receiver (`VID_3554&PID_F567`, `bcdDevice` `0x0126`) and **AJ139 Pro 4K** mouse (Nordic `nRF52840` + PixArt `PAW3395`, firmware `v1.24`).

---

## 1. USB / HID Transport

| Property | Value |
| --- | --- |
| USB VID / PID (4K Dongle) | `0x3554` / `0xF567` (`Compx` / `AJAZZ 2.4G 4K`) |
| Other Ajazz Compx Dongle PIDs | `0xF501`, `0xF564`, `0xF567`, `0xF545`, `0xF547`, `0xF5D5` |
| Wired Mouse PIDs | `0xF500`, `0xF566`, `0xF546` |
| Control HID Collection | `MI_01&COL05` |
| Usage Page / Usage | `0xFF02` / `0x0002` |
| Transfer Type | Interrupt OUT / Interrupt IN (`WriteFile` / `ReadFile`, or WebHID `sendReport` / `inputreport`) |
| Report ID | `0x08` |
| Total Report Length | **17 bytes** (1 byte Report ID `0x08` + 16 byte frame) |

---

## 2. 17-Byte Frame Format

Every request and response uses a fixed **17-byte** HID report:

```text
Byte:   0      1     2      3       4      5     6 .. 15        16
      [0x08] [OP]  [CTX] [ADDR_H] [ADDR_L] [LEN] [DATA (10 B)] [CHK]
```

- **Byte `0`**: Report ID, always `0x08`.
- **Byte `1`**: Opcode (`OP`).
- **Byte `2`**: Context / Status (`0x00` on request; `0x00` = OK on response).
- **Bytes `3..4`**: Big-endian 16-bit flash/register address (for `0x07` / `0x08`; `0x0000` for control ops).
- **Byte `5`**: Payload length (`0..10`), or expected read length on `0x08`.
- **Bytes `6..15`**: Up to 10 payload bytes, zero-padded.
- **Byte `16`**: Checksum (`CHK`):
  ```python
  chk = (0x55 - (sum(frame[0:16]) & 0xFF)) & 0xFF
  # Equivalently, sum(frame[0:17]) & 0xFF == 0x55
  ```
  *(Note: in WebHID where Report ID `0x08` is passed separately, the 16-byte payload checksum is `(0x4D - sum(payload[0:15])) & 0xFF` since `0x55 - 0x08 = 0x4D`.)*

### Flash Value Checksums (`Sum55`)
Values stored inside flash memory use embedded `0x55` checksums:
- **2-byte ValPair**: `[val, (0x55 - val) & 0xFF]`
- **4-byte Word** (DPI, RGB, Keymap): `[b0, b1, b2, (0x55 - (b0 + b1 + b2)) & 0xFF]`

---

## 3. Command Opcodes (`OP`)

| Opcode | Name | Target | Direction / Args | Notes |
| --- | --- | --- | --- | --- |
| `0x02` | `SetPCDriverStatus` | Dongle | `LEN=1`, `data=[0\|1]` | Tells dongle whether config app is active |
| `0x03` | `ReadOnline` | **Dongle** | Query (`LEN=0`) | Works even when mouse is asleep. `data[0]`: `1`=online, `0`=asleep; `resp[7..9]` = mouse RF address |
| `0x04` | `ReadBattery` | Mouse (RF) | Query (`LEN=0`) | `resp[6]` = battery % (`0..100`), `resp[7]` = charging (`0\|1`), `resp[8..9]` = mV (uint16 BE) |
| `0x07` | `WriteFlashData` | Mouse (RF) | `ADDR`, `LEN`, `DATA` | Writes up to 10 bytes to mouse config flash |
| `0x08` | `ReadFlashData` | Mouse (RF) | `ADDR`, `LEN` | Reads up to 10 bytes from mouse config flash |
| `0x09` | `ClearSetting` | Mouse (RF) | **DANGER** | Factory reset — avoid calling unintentionally |
| `0x0D` | `EnterUsbUpdateMode` | Dongle/Mouse | **DANGER** | Boots into DFU/update mode — do not call |
| `0x12` | `ReadVersion` | Mouse (RF) | Query (`LEN=0`) | `data[0..1]` = Mouse FW version (e.g., `01 24` = `v1.24`) |
| `0x14` | `Set4KDongleRGB` | **Dongle** | `LEN=10`, `data[0..9]` | Works even when mouse is asleep; stores & echoes all 10 bytes |
| `0x15` | `Get4KDongleRGB` | **Dongle** | Query (`LEN=0`) | Works even when mouse is asleep; returns stored 10-byte LED config |
| `0x16` | `SetLongRangeMode` | Mouse (RF) | `LEN=10`, `data[0]=0\|1` | Toggles RF Long-Range / anti-interference mode (mouse must be awake) |
| `0x17` | `GetLongRangeMode` | Mouse (RF) | Query (`LEN=0`) | Returns 10 bytes; `data[0]` = `0` (OFF) or `1` (ON) (mouse must be awake) |

---

## 4. 4K Dongle LED (`0x14` / `0x15`)

`Set4KDongleRGB (0x14)` sends a 10-byte payload (`LEN = 0x0A`) and `Get4KDongleRGB (0x15)` reads back all 10 bytes verbatim.

**Verified live on AJ139 Pro 4K receiver (`VID_3554&PID_F567`, `bcdDevice` `v1.26`):**

```text
Byte:   0      1     2     3     4 .. 9
      [MODE]  [R]   [G]   [B]   [unused]
```

- `data[0]` (**MODE**):
  - `0x01` or `0x02`: **Solid Custom RGB ON** — displays `(R, G, B)` directly using hardware PWM! (Factory default was `02 FF FF FF FF FF 00 FF 00 00`, which is why stock firmware glows solid white when connected.)
  - `0x03`: **OFF** (ignores `R, G, B`; blinks red only on low battery).
  - `0x04`+: **OFF** (no built-in breathing/rainbow modes found).
- `data[1]` (**Red**): `0x00..0xFF` (true PWM dimming, e.g., `0x28` = dim).
- `data[2]` (**Green**): `0x00..0xFF` (true PWM dimming).
- `data[3]` (**Blue**): `0x00..0xFF` (true PWM dimming).
- `data[4..9]`: Not required (`0x00` works cleanly).

> **Flash wear & stutter warning (measured!):** While `ReadOnline (0x03)` responds in **0.56 ms** and `Get4KDongleRGB (0x15)` in **0.88 ms**, every `Set4KDongleRGB (0x14)` write takes **~85 ms** — confirming synchronous internal CH32V305 flash erase/write persistence on every call. Only write `0x14` when the user explicitly applies a new color or toggles On/Off; **do not** stream animations continuously (doing so risks mouse hitching and wearing out the dongle's flash endurance).

---

## 5. Verified Mouse Flash Map (AJ139 Pro 4K / PAW3395)

All multi-byte values use the `Sum55` rule above.

| Address | Size | Field | Encoding |
| --- | --- | --- | --- |
| `0x0000` | 2 B | Polling Rate | ValPair: `0x08`=125Hz, `0x04`=250Hz, `0x02`=500Hz, `0x01`=1000Hz, `0x10`=2000Hz, `0x20`=4000Hz |
| `0x0002` | 2 B | DPI Stage Count | ValPair (`1..6`) |
| `0x0004` | 2 B | Active DPI Index | ValPair (`0..count-1`) |
| `0x000A` | 2 B | Lift-Off Distance (LOD) | ValPair: `1`=1mm, `2`=2mm |
| `0x000C` | 32 B | DPI Stages 0..7 (4 B each) | `[x_lo, y_lo, mode, chk]` — PAW3395 50-DPI step: `code = (dpi // 50) - 1`, `lo = code & 0xFF`, `hi = (code >> 8) & 3`, `nibble = hi << 2`, `mode = (y_nib << 4) \| x_nib` |
| `0x002C` | 32 B | DPI Stage Colors 0..7 (4 B each) | `[R, G, B, chk]` (`Sum55`) |
| `0x004C` | 8 B | Mouse DPI LED Effect | `[mode, chk, bright, chk, speed, chk, enable, chk]` (`mode`: 0=Off, 1=Fixed, 2=Flicker) |
| `0x0060` | 64 B | Button Mappings (16 × 4 B) | `[type, code, 0x00, chk]` |
| `0x00A9` | 2 B | Key Debounce Time | ValPair (`0..20` ms) |
| `0x00AB` | 2 B | Motion Sync | ValPair (`0`=Off, `1`=On) |
| `0x00AD` | 2 B | Sleep Timeout | ValPair (units of **10 seconds**, e.g. `3` = 30s, `30` = 5min) |
| `0x00AF` | 2 B | Angle Snapping (`FixLine`) | ValPair (`0`=Off, `1`=On) |
| `0x00B1` | 2 B | Ripple Control | ValPair (`0`=Off, `1`=On) |
| `0x00B5` | 2 B | Peak Performance Enable | ValPair (`0`=Off, `1`=On) |
| `0x00B7` | 2 B | Peak Performance Timeout | ValPair (units of **10 seconds**) |
| `0x00B9` | 2 B | Sensor Mode | ValPair (`0`=LP, `1`=HP, `2`=Corded) |
