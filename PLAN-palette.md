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

One palette covers everything: the DMD and the lights. A palette is a `.hex` file (one `rrggbb` a line, as Lospec
offers them) and a `Palettes` resource (`frontbox-scene/src/palette.rs`). Any number of colors works. Comment lines
start with `;`, and `; name:` and `; author:` at the top say who made it, which Lospec's files leave out; the console
writes them when it saves one from Lospec. The game's is `palette.hex` at the root of its content folder; without one,
the picker shows the named colors. frontbox comes with five from Lospec (`frontbox/palettes/`): jehkoba32 (32), the one
suggested, since its saturated colors suit LEDs and it held up on the machine; overworld-32; nanner-32, which is mostly
pastels that LEDs wash out; calm-48; and the-perfect-palette-20 (64).

Dark entries can show on some makes of LED and not others: FAST's stay dark below about 34. That's the Minimum of
their correction, tuned until a palette's darkest entries just light.

The Color tab's Palette section lists them, tries one by its Lospec name without saving it, makes one the game's,
adds one from a pasted or loaded `.hex`, marks entries the DMD shows the same after its correction, and shows a palette
on the machine: DMD swatches, the DMD with one entry against the rest, the lights one entry at a time with the DMD
filled with it, and each LED strip with the palette along it. The scene editor's color picker offers the game's
palette, keeps a color's alpha when an entry is picked, and marks a color that isn't an entry.

- The console reads the palettes when the Palette section or the scene editor opens. A file changed by hand shows after
  that, not as it changes.
- A palette tried by name is fetched by the browser from Lospec's `.json`, which allows a fetch from any page (its
  `.hex` doesn't), so the machine needn't be online. Lospec could change that at any time.
- Other Lospec formats (PNG, PAL, ASE, Paint.net TXT, GPL) wait until they're needed.
- What phase 2 is for: whether one palette works on both the DMD and the lights, and which size suits them.

## Phase 3: closer matching, if phase 1 wasn't enough

Skipped for now: phase 1's tuning already goes further than can be told apart by eye.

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

Built ahead of phase 4, to see how a game feels on a palette before any scene is changed. It's also the TODO item
"DMD: limited-palette `DisplayDevice` for classic mono DMDs (4 or 16 shades)", for a retro look.

`FORCE_PALETTE` (`frontbox-scene/src/forced_palette.rs`, the Force Palette config: Off, Displays, Lights, or Both)
snaps each final pixel and RGB LED color to the nearest entry of the game's palette in OKLab, before the output's
correction. So everything is on the palette: scenes, colors set in code, gradients, blends, and images. The
`DisplaySystem` snaps frames, mirrors included, and the `LayeredLightManager` snaps RGB lights; driver lights and
single-channel LEDs show a brightness and are left alone. Black is always among the entries snapped to, even on a
palette without it, so lights and pixels can still be off. Each keeps a table of every 24-bit color's nearest entry,
filled as colors come up, and reads `palette.hex` again at most once a second. The Palette section has the setting.

- Snapping to entries an output can tell apart, as the DMD twins show.
- A mono DMD is a 4 or 16 entry palette of one hue, snapped by brightness alone.
- Colors set with `ctx.lights.set` outside the light manager aren't snapped.
- The cost is in how it looks, which is what to judge on the machine:
  - Fades become steps. Dithering makes that usable on the DMD, but dithering to a palette isn't phase 1's: each
    pixel alternates between the two nearest entries rather than rounding one channel.
  - Smoothed edges pick up other colors. The pixels between white text and a black background snap to whatever entry
    is nearest, which can be a tinted one. Text and shapes may need to be drawn with hard edges under snapping.
  - On lights, snapping hue but keeping brightness may be needed, or no snapping at all.
