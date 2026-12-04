# Intella Tandem — Design Document

> Working design record for the Intella Tandem, a fictional 2003 games console,
> and for the software that simulates it. Fictional-world facts ("in 2004 Intella
> shipped…") and real-project facts ("the runtime does…") are both kept here;
> where a section describes the simulator rather than the fictional hardware, it
> says so.

Status: **draft — decisions locked unless marked OPEN**

---

## 1. Identity

| | |
|---|---|
| Maker | **Intella** — a PC chip company entering consoles |
| Console | **Tandem** (named for its two side-by-side drive bays) |
| Launch | 2003, mid-generation: stronger than PS2/Xbox/GameCube, before the HD generation |
| Philosophy | Balanced and elegant. Under the hood it is a weaker PC, fully locked down to Intella's own gaming OS |
| Form factor | Wide, low deck styled like a hi-fi component; Bay A and Bay B side by side on the front |
| Market fate | Surprise hit. The cheap base model plus optional modules ("buy in cheap, grow later") worked |
| Homebrew | Officially sanctioned, sandboxed **Creator Mode** (distributed on disc) |

OPEN: confirm the name reads as company "Intella", console "Tandem".

---

## 2. Core hardware (launch, 2003)

| Part | Spec |
|---|---|
| CPU | Intella C7: x86-derived, 1.0 GHz, 128 KB L2, SSE-style SIMD |
| GPU | Intella "Lumen": 250 MHz, 4 pixel pipelines (~1 Gpixel/s), 2 vertex shader units. Vertex programs up to 128 instructions with 96 constants; pixel programs up to 8 texture + 16 arithmetic instructions; max 4 textures per pass |
| Memory | 64 MB unified DDR, 6.4 GB/s, shared by CPU, GPU and Conduit |
| Streaming engine | "Conduit": 4-channel DMA co-processor, hardware LZ decompressor (~40 MB/s), scatter-gather, completion interrupts |
| Audio | "Chorus" DSP: 64 hardware voices, ADPCM, 48 kHz mixing, 3D positional audio, Dolby Digital 5.1 encode; 24-bit/96 kHz DAC |
| Bay A | 6x DVD-ROM (~3 MB/s inner, ~8 MB/s outer, ~110 ms average seek). Reads CD-R/CD-RW at 24x. Plays audio CDs |
| Bay B | Empty at launch. Accepts one module (section 4) |
| Video out | Composite, S-Video and component jacks. 480i / 480p / 576i standard; 720p and 1080i only for games that opt in. Native render target 640×480 |
| Audio out | Analog stereo (RCA) plus coaxial and optical S/PDIF (see section 9) |
| Saves | 16 MB internal flash, plus "Intella Key" USB save sticks |
| Network | None built in at launch (Network module, 2004; built in on Tandem Slim, 2006) |

---

## 3. Hardware quirks (enforced by the simulator)

These are real constraints in the simulation, not flavour text. Each one will be
documented in the developer guide with symptoms and workarounds.

1. **Pixel shader precision.** Values are 12-bit fixed point, clamped to [-8, 8]. Exceeding it causes banding and clamping.
2. **Conduit alignment.** DMA targets must be 32-byte aligned; misaligned addresses silently round down.
3. **Swizzled textures.** The GPU only samples its tiled layout; linear textures are allowed only as small render targets.
4. **Command FIFO is a 512 KB ring.** Writing past the GPU's read pointer corrupts the frame.
5. **Paletted textures** (8-bit) are cheap and fast; the PC heritage shows.
6. **Disc layout matters.** Seek costs reward placing assets that are used together next to each other. The mastering tool includes a layout optimiser.
7. **Bay B is dynamic.** Games must query which module is present and handle hot unplug.
8. **Bandwidth contention.** Heavy Conduit streaming measurably slows rendering, because the 64 MB pool is shared.
9. **Frame budget.** About 16.7M CPU cycles per 60 Hz frame; overrunning drops the frame.

---

## 4. Bay B modules and timeline

| Year | Hardware |
|---|---|
| 2003 | **Tandem** launches with Bay B empty. **DVD module** (second spindle for two-disc games) |
| 2004 | **HDD module** (20 GB, ~25 MB/s, ~12 ms seek). **Network module** (Ethernet + 56k modem + **2 GB** cache drive) |
| 2005 | **Accelerator module "Overdrive"**: +64 MB RAM and a CPU clock unlock to 1.33 GHz. Controversial |
| 2006 | **Media/TV module** (tuner + DVR). **Tandem Slim** with Ethernet built in, freeing Bay B for the HDD. **"Horizon" dashboard update** (cross-bar style home screen) and the **Intella Store** opens |

Two-disc games: with a Bay B DVD module, discs cross over seamlessly; without
one, the game prompts for a disc swap.

---

## 5. Intella Store

Requires network access (Network module, or Tandem Slim) and storage
(the Network module's 2 GB cache drive or an HDD).

- With only the Network module's 2 GB drive, the store offers small downloadable titles that fit in it.
- Full-size store games need an HDD: a Slim with the HDD module, or an original Tandem with the HDD module (store access then needs the Slim's built-in Ethernet; OPEN: confirm an original Tandem can't have both modules at once, which is the point of the single bay).

Every title carries a **distribution flag**, which also determines load speed:

| Flag | Loads from | Simulated speed |
|---|---|---|
| Disc only | Bay A DVD | ~3–8 MB/s, ~110 ms seeks |
| Store only | HDD or 2 GB cache drive | ~25 MB/s, ~12 ms seeks |
| Both | Disc, with optional install to HDD | Disc speed until installed, then HDD speed |

The SDK tells a game which source it is running from, so it can tune its streaming.

### Store sources (real project)

The store's catalogue is pulled from GitHub repositories.

- **Official source:** a `store/` folder in this repository (`evieisnthere/IntellaTandem`). It holds a catalogue index plus one entry per game: metadata, distribution flag, box art, and the game package.
- **Extra sources:** users add further GitHub repositories in the dashboard's settings. Each one uses the same `store/` layout. Their games are shown under the source's name and marked as unofficial.
- **Large packages:** GitHub rejects files over 100 MB, so large game packages are attached to GitHub Releases and the catalogue entry points to them.
- **Era speeds still apply.** The real download from GitHub may finish in seconds, but the console reveals it at the simulated connection's speed, with its drops and resumes (section 6). An optional developer setting skips the throttle.
- **Safety:** every game runs in the WebAssembly sandbox whatever its source, so a game from an extra repository can only use the console's own APIs.

OPEN: exact catalogue file format, and whether official packages are signed.

---

## 6. Network simulation

The network behaves like a real 2003–2006 home connection: slow, laggy and
unreliable. It is a fault model, not a progress bar.

### Connection profiles

| Profile | Down | Up | Latency | Behaviour |
|---|---|---|---|---|
| 56k modem | ~40–50 kbit/s | ~28–33.6 kbit/s | 150–250 ms | ~20 s dial and handshake (with modem sounds); line noise retrains; random disconnects; optional "someone picked up the phone" drop |
| Early DSL (2004) | 256–768 kbit/s | 128 kbit/s | 40–80 ms | Occasional resyncs; distance from exchange sets the line rate |
| Cable (2005) | 1–3 Mbit/s | 256–384 kbit/s | 20–60 ms | Evening congestion slows it noticeably; jitter |
| Good broadband (2006) | 3–8 Mbit/s | 512 kbit/s | 20–40 ms | Rare outages |

### Modelled effects

- Bandwidth cap, latency, jitter and packet loss per profile.
- Intermittent outages of a few seconds to a few minutes, at a rate per profile.
- Time-of-day congestion on shared connections.
- Mid-download drops: store downloads must resume; a 600 MB game on a 1 Mbit/s line takes about 80 minutes.
- Online play sees real lag and loss; games must cope with them.

### Developer controls (Creator Mode)

- Pick a profile, or force conditions (for example "drop the line now", "2% packet loss").
- A fixed random seed makes network conditions reproducible for testing.

---

## 7. Audio and CD playback

- Audio CDs play from Bay A through the dashboard's CD player.
- CD audio is extracted digitally, so with an HDD albums can be copied to the drive.
- Copied music can be used as **custom soundtracks** in games that support them.
- Output path: Chorus DSP → 24-bit/96 kHz DAC → analog stereo, plus bit-perfect optical S/PDIF.
- In the simulator, real audio CDs in the PC's drive play through this path.
- **Disc swaps during play.** A game keeps running when its disc leaves Bay A: reads simply fail until it is back (`disc::bay()` says what is in the drive). Games that keep what they need in RAM, or copy it to flash, let the player put a **music CD** in mid-game: its tracks play through the Chorus's **CD input** (`disc::cd`), resampled from 44.1 kHz and mixed after the voices. Games ask for their disc again only at their own loading points. PIP does all of this.
- **The virtual tray.** For a PC without a drive (or for discs kept as images), the quick menu's Bay A page opens the tray and inserts any disc from the shelf: `TANDEM_SHELF` (default `<data dir>/discs`) plus the discs bundled with the AppImage (PIP, Lumen Prix and the *Intella Sounds Vol. 1* sampler CD). A real drive, USB ones included, stays the default, and "Use the disc drive" hands Bay A back to it.

---

## 8. Controller

Styled to match the console: a graphite shell with crisp chamfered edges and a
brushed-aluminium faceplate. Its one twist is a **96 × 64 pixel monochrome LCD**,
set flush in the faceplate like the console's display, that shows game-driven
data (for example a racer's lap, speed and rev bar).

| Control | Detail |
|---|---|
| D-pad | Upper left, single cross cap in an octagonal well |
| Face keys | Upper right, four square keycaps marked I, II, III, IV (teal, amber, coral, violet glyphs) |
| Sticks | Low and symmetric, rubber caps on knurled aluminium skirts like hi-fi knobs, clickable |
| Menu / Start | Slim transport-style buttons between the sticks |
| Shoulders | Two digital bumpers on the front edge, two analog triggers below them |
| Connection | Wired; USB 1.1 electrically, with Intella's own keyed plug |

The LCD has **four shades at 30 Hz** (2 bits per pixel, a 1.5 KB frame). A
game draws into a buffer in its own RAM and calls `lcd_present`, which costs
40,000 CPU cycles; the pad shows the newest frame at its next refresh. The
SDK's `tandem::lcd` adds a 5 × 7 font, rectangles and bar gauges.

---

## 9. Ports

| Location | Port | Detail |
|---|---|---|
| Front | 4 × controller ports | USB 1.1 electrically, Intella-keyed connector |
| Front | Intella Key slot | USB, for save sticks |
| Front | IR receiver | Behind the display window, for a DVD/CD remote |
| Rear | Composite (RCA) + S-Video | Standard-definition TVs |
| Rear | Component YPbPr (3 × RCA) | 480p, 720p, 1080i |
| Rear | Stereo analog audio (RCA L/R) | From the 24-bit/96 kHz DAC |
| Rear | Coaxial + optical S/PDIF | 5.1 surround and bit-perfect CD audio |
| Rear | Bay B port window | Removable cover; the fitted module's own jacks appear here (Network module: Ethernet + phone line; Media/TV module: aerial in) |
| Rear | AC inlet | Internal power supply, no brick |
| Rear | Ethernet | Tandem Slim (2006) only |
| Internal | Bay B connector | IDE/ATA + PCI-style expansion bus + power; one connector serves every module type |

### 3D models

`hardware/models/build_models.py` builds the console and controller in Blender
(via the `bpy` Python module) and writes `.blend` and `.glb` models plus renders.

---

## 10. Simulator architecture (real project)

- **Delivered as** a Linux AppImage. The app is the console: boot animation, dashboard, OS services.
- **Language:** Rust.
- **Games are WebAssembly**, run in a sandbox. The game's linear memory is exactly the console's 64 MB of RAM (128 MB with Overdrive), and every instruction has a cycle cost.
- **Real hardware simulation.** The GPU, Conduit, Chorus, disc drives, Bay B and network are simulated units with their own timing, not convenience APIs. GPU work is submitted through a command FIFO in the console's own shader assembly; shaders are translated to run on the host GPU with the console's limits and quirks enforced.
- **Discs:** games boot from a real CD-RW or DVD in the PC's drive, or from an ISO. Reads are throttled to Tandem speeds, with simulated seeks.
- **Dashboard:** launch-era menu, plus the 2006 Horizon home screen and store.
- **SDK:** headers, shader assembler, disc mastering tool with layout optimiser, and a developer guide covering every quirk in section 3.

### Immersion

The app should feel like owning the console, not running an emulator.

- **Fullscreen "TV".** The app takes over the screen; no window chrome or menus. A hidden key combination opens a host settings overlay, styled so it is clearly not part of the console.
- **Hardware sounds.** Disc spin-up and seek noise, fan hum, tray motor, Bay B module clunk, modem handshake. Each has its own volume.
- **Signal look.** The "cable" chosen in settings sets the picture: composite (colour bleed, dot crawl), S-Video, or component (clean, progressive), shown on a simulated CRT with scanlines and overscan. A plain digital output is also available.
- **Power on and boot.** Launching the app is pressing the power button. The boot sequence always plays in full (it cannot be skipped) and takes about 4–6 seconds:
  1. Black screen, then the "whoosh" sound.
  2. The **intella** wordmark fades in with **TANDEM** beneath it: soft white glow, silver TANDEM, and the double "ll" (the two bays) in blue. Minimal, hi-fi styling. Assets in `branding/`; the sound is `branding/boot_chord.wav` (swell, then a D major 9 synth chord at 0.75 s, which is when the logo starts to fade in).
  3. The home screen.
- **First boot.** On the very first run only, setup screens (language, TV type and aspect ratio, date and time) come between the logo and the home screen.
- **Disc at boot.** The console always goes to the home screen, even with a disc in Bay A; the disc is shown there as the first item, ready to launch.
- **Imperfect media.** Scratched or dirty discs cause read retries and slowdowns, and occasionally a "disc unreadable" error.
- **Controller LCD.** Shown as a screen-corner overlay, in a separate window (for a second monitor), or off. Later, a real small USB screen could be supported.
- **Launch day.** The Tandem launched on 14 November 2003 (some games notice the date).
- **Clock and firmware.** The console uses the real date. The firmware version (2003 launch, 2004, 2006 Horizon) is chosen in settings, and each one unlocks its own features.

### Horizon home screen

- **Layout:** a horizontal bar of category names (System, Music, Games, Store), text only: the focused one large and bright, the others small and dim. Under the focused category, a vertical list of items; items scrolled past move above the bar.
- **Items:** soft-glow minimalism. System items are white line-art icons (disc, controller, Intella Key, shopping bag with the Tandem mark, hi-fi knob, the console's front); the focused one is larger with a soft white bloom, the rest plain and dimmer. Real content (a game disc's box art, a CD's cover from the online lookup) is a rounded square tile with a fine white outline when focused. Title and subtitle sit to the right.
- **Art sources:** games ship their own box art and background on the disc or in the store package; audio CDs are identified by their track layout and looked up online (only with network hardware, over the simulated connection); everything else has a designed hi-fi illustration (empty disc case, silver CD, the console's front panel, faders, modem lights).
- **Background:** the time-of-day gradient with a slow light ribbon, tinted towards the focused art's dominant colour (icons leave it untinted).
- **Sound:** synth notes in D major on navigation (higher, softer ticks within a list; a low thud at the ends or when something is unavailable).
- **Input:** keyboard, mouse (wheel scrolls, click selects then opens, right click goes back; the cursor hides when idle) and any gamepad, including a PS5 DualSense over Bluetooth (Cross = I, Circle = II).

### Real console later

The design is kept buildable: a real Tandem would be a small x86 board running
this runtime as its OS, with Bay A as a real DVD drive and Bay B modules mapped
to real SATA or USB hardware. Nothing in the spec should require hardware that
could not exist.

---

## 11. Roadmap

Done:
- Renders and models of the console, Bay B modules and controller; logo and boot chord.
- System shell and AppImage: boot sequence, Horizon home screen with line-art icons, CRT/cable looks, synth UI sounds, keyboard, mouse and gamepad input.

Next, in order (each step needs the one before it):
1. **Bay A**: use the host's real optical drive (/dev/sr*) or an ISO; read the disc's `TANDEM.TOML` manifest; audio CDs to the CD player.
2. **Runtime**: the WebAssembly sandbox with cycle metering, and the simulated hardware (GPU command FIFO and shader assembly, Conduit streaming, Chorus audio, drive timing, Bay B, network). Launch a game from Bay A or the HDD.
3. **SDK and developer documentation**: the hardware quirks, the API, a disc-building tool.
4. **First game: the anti-grav racer** (section 13), burnable to CD-RW.
5. Settings and first-boot setup, CD player with online lookup, store from GitHub repositories, controller LCD, 2003 launch menu.

## 12. Open questions

- Name confirmation (section 1).
- Store and module combinations on the original Tandem (section 5).
- Controller LCD details and SDK interface (section 8).
- Store catalogue format and package signing (section 5).
- Whether to add hardware oddities (hot-swap tricks, thermal quirks, secret hardware, regional variants) — not yet decided.

## 13. First game: anti-grav racer (working design)

A fast anti-gravity racer in the spirit of F-Zero, made to show off the Tandem.

- **World:** a glossy future racing league. Clean corporate-future look: chrome craft, sponsor decals, neon city circuits, broadcast-style presentation.
- **Campaign:** a career season. You start as a rookie pilot, race cups across tiers, earn credits, upgrade or buy craft, and meet rival pilots with light story between events.
- **Visuals:** full 3D polygons on the simulated shader GPU, streaming track sections through Conduit.
- **First build:** several rough tracks and the campaign skeleton, then polish.
- **Controller LCD:** lap, position and speed bar.

