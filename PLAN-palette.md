# Plan: a shared palette

Everything in the machine (DMD graphics, RGB inserts, GI, strips) draws from one palette the game chooses. It's
optional: a game without one is unconstrained as today, and its picker shows the named colors.

This is an experiment. Each phase answers whether the next one is worth building.

## What a color means

A color in a scene is sRGB: what it looks like in the console's preview in a browser. That's the reference. Each
output has a correction that turns sRGB into what it has to be sent so it looks the same there:

| Output          | Today                                               | Correction                              |
| --------------- | --------------------------------------------------- | --------------------------------------- |
| Browser preview | Shows sRGB                                          | None. It's the reference.               |
| LCD display     | Shows sRGB                                          | None, or the monitor's own settings     |
| `Pin2Dmd`       | A gamma table of about 2.5, into 6 bits per channel | Its own gamma, and a gain per channel   |
| RGB LEDs (FAST) | The EXP board applies its own gamma; dark under ~34 | A gain per channel, and a minimum       |

Scenes store the color itself, as `(r, g, b, a)`. A scene never refers to a palette entry. A color that matches an
entry is on the palette, and nothing else ties them together.

## Phase 1: each output shows sRGB

Without this, a palette can't be judged on the hardware: its midtones are washed out and green-heavy on the lights,
and its dark entries are lost on the DMD. This phase is useful with or without a palette.

### The correction

A `ColorCorrection` (`frontbox-core/src/hardware/color_correction.rs`) is a gamma, a linear segment, a minimum, three
gains, and a level, declared once and given to LED definitions (`.correction(&GI_COLOR)`) or a `DisplayDefinition`.
Its values are operator configs keyed by its name, and the code gives their defaults. LEDs without one use
`LIGHTS_CORRECTION`, and a `Pin2Dmd` uses `DMD_CORRECTION`. Lights default to a gamma of 1.0, since the EXP board
applies its own (the gray steps are even uncorrected), and the DMD to 2.2. `brightness_only()` is for colored
inserts.

- A gamma per channel, if step 2 of the tuning shows a tint in mid gray with a neutral white.
- `ctx.lights.set_white` (RZ) isn't corrected.

### `Pin2Dmd` gamma

The table is built from the correction, at 6 bits per channel. On the 128 × 32 panel, gamma 2.2 with a linear segment
of about 30% keeps the bottom gray steps apart; 6 bits can't separate shades closer than that.

- **`DMD Dithering`** is Off or a 4 × 4 pattern, as an opt-in for smoother dark gradients. Dithering over frames
  flickered and was removed.
- **`DMD Format` set to Raw** (8 bits a channel, as libdmdutil sends with a `0x52` header) shows garbage on this
  panel's firmware. It's kept for trying other firmware (the XL), and left out of the Color tab.
- Dim the DMD with the PIN2DMD's own brightness (set with its tool, saved on its SD card), not its Level, which leaves
  fewer of its 64 levels in use.

### The named colors

The named colors are sRGB again. CSS values where CSS has the name, and picks by eye for the rest. Check the scenes
and code that use them on the machine.

### Tuning

The console's Color tab shows test patterns on the machine through the editor preview, with the corrections' settings
next to them and a button that turns every correction off while held. In this order, since each depends on the one
before:

1. **Gray steps, for gamma.** Black to white in even steps. Adjust gamma until the steps look evenly spaced and the
   darkest is still visible, as they do in the browser.
2. **White and grays, for the gains.** Lower the strongest channels until white is neutral, and the same white on
   the DMD and the lights. Check a mid gray too: a tint there with a neutral white means the channels need different
   gammas.
3. **Brightness.** Set each output's overall level where it's used, then repeat step 2. Colors match at one
   brightness, not all of them.
4. **Primaries and their mixes**, to see what's left. If saturated colors still differ, that's phase 3.

Each make of LED takes a correction of its own, declared in the game's code. Tune the default Lights correction
against the screen, then each other one against Lights: the tab lights only those two, so they can be matched
directly. Copy as code turns a tuned correction into the code that makes those values its defaults, which is how a
make's profile is kept.

By eye, under the machine's real lighting, is enough for this. A phone camera with exposure and white balance locked
helps spot drift between sessions, not absolute values.

## Phase 2: the editor has a palette, and the machine previews it

No changes to how anything renders. Goal: see Lospec palettes on the real hardware and find out whether one shared
palette works.

### The palette file

- A palette is a `.hex` file in the content folder: one color per line, `rrggbb`, no `#`. It's kept exactly in that
  format so it can be pasted, diffed, edited by hand, and opened in other tools.
- It's a file-backed `Resource` (`EXTENSIONS = ["hex"]`), found like any other file in the content folder, such as
  `palettes/jehkoba64.hex`.
- The game's palette is the one it names. With no palette named, it's the named colors.
- The lights can name a different one. LEDs can't show dark colors (a dark brown is a dim orange, black is off), so
  theirs is likely a copy with those lines removed.

### Import

- **Paste or load a `.hex`.** Lospec offers each palette as a `.hex` download, so this covers it. The console
  writes it with `Resources::save`, as it does scenes.
- **By Lospec name** (`jehkoba64`) waits until pasting is found tedious. The fetch would be on the console's server
  to avoid CORS, which means an HTTP client and TLS in the game's binary, and a machine that's online. The name goes
  into a URL and a filename, so it's limited to `a-z`, `0-9`, and `-`.
- Other Lospec formats (PNG, PAL, ASE, Paint.net TXT, GPL) wait until they're needed.
- Import warns of entries the DMD can't tell apart: ones that come out the same after its correction.

### Picker

- The console gets the palette from the app while it runs: an endpoint for the game's palettes, and a message when
  a file changes. `NAMED_COLORS` is generated at build time, and stays as what's shown with no palette.
- `ColorField` (`frontbox-console/web/src/tabs/scenes/SceneFields.tsx`) shows the palette instead of `NAMED_COLORS`:
  the lights' palette for a layer on lights, if there is one.
- Picking an entry writes its red, green, and blue, and keeps the alpha the color had.
- The picker marks a color that isn't an entry.
- A way out to a free color stays.
- Swatches can be sorted for display (by hue or lightness) without changing the file.

### Preview

The editor builds a scene and sends it with `ConsoleHub::show_on_machine`. `EditorPreviewSystem` already takes the
machine over to show it, so the machine side needs nothing new.

- **DMD swatches:** the whole palette side by side.
- **DMD, one entry against the rest:** the entry picked in the editor as the background, with every other entry as a
  swatch on it. On a DMD what matters is how colors look next to each other, and a palette has no order to take
  neighbors from. Stepping through the entries covers every pair.
- **Lights, one entry at a time:** every light on the same entry, stepping through the palette, with the DMD filled
  with it too. This is how a color looks through the insert plastics, and whether it matches the display. A rainbow
  across the playfield mixes position with color and says less.
- **Lights, strip:** the palette along a `Surface::Sequence`, for LED strips.

### Questions for phase 2

- Does one palette work for both the DMD and the lights, or do the lights need their own?
- Which palette sizes work in practice? Lospec palettes run from 5 colors to 64 and more.
- Where do the Lospec name and author go? A `.hex` holds only colors, and the file's name covers the palette's.

## Phase 3: closer matching, if phase 1 wasn't enough

Gamma and gains make grays and whites match. Saturated colors can still differ, because each output's red, green,
and blue are different colors of light.

- A color matrix (3×3) for each output, applied in linear light between the gamma steps, fitted from a few measured
  colors. It fixes every color on that output, including gradients, fades, and blends.
- A correction per light, where one insert differs from the rest.
- **A colorimeter** (the kind used for calibrating monitors) reads a DMD area and a lit insert and gives a ΔE
  (difference) per entry, so the matrix can be fitted rather than adjusted by hand.

## Phase 4: keeping scenes on the palette

Scenes store colors, so tuning or swapping a palette doesn't change them. The editor does that, across the content
folder:

- **Colors off the palette:** lists the colors a scene uses that aren't entries, each with the nearest entry
  (OKLab) to change it to.
- **Replace a color everywhere:** after tuning an entry, every scene with the old value gets the new one.
- **Swap palettes:** each color in use goes to the nearest entry of the new palette in OKLab, shown as pairs to
  approve or change before anything is written. This handles different lengths (64 colors to 6).
- Framework scenes (`frontbox/128x32/match.scene`) use the named colors. A game that wants them on its palette
  overrides the scene.

Not planned: a scene that refers to an entry by key, so it follows the palette without being rewritten. It needs
another kind of `Color` in the scene format, keys kept next to a `.hex` that can't hold them, scenes loaded again
when a palette changes, and a second way in for scenes built in code.

## Phase 5: limited-palette output

This is the TODO item "DMD: limited-palette `DisplayDevice` for classic mono DMDs (4 or 16 shades)", used for a retro
look as well as for a game's palette.

- An optional stage on an output snaps each final pixel or LED value to the nearest palette color (OKLab). It keeps
  everything on palette, including gradients, `ColorAdjust` results, blends, and images.
- It snaps before the output's correction, and to entries the output can tell apart.
- A mono DMD is a 4 or 16 entry palette of one hue, snapped by brightness alone.
- Rendering cost is small: 128×32 is 4096 pixels, and a lookup table makes the nearest-color search almost free.
- The cost is in how it looks:
  - Fades become steps. Dithering makes that usable on the DMD, but dithering to a palette isn't phase 1's: each
    pixel alternates between the two nearest entries rather than rounding one channel.
  - Smoothed edges pick up other colors. The pixels between white text and a black background snap to whatever entry
    is nearest, which can be a tinted one. Text and shapes may need to be drawn with hard edges under snapping.
  - On lights, snapping hue but keeping brightness may be needed, or no snapping at all.
- Opt-in for each output.
