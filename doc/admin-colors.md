# Admin Colors

The screens an operator or developer uses (the web console, and the DMD's operator menu, metrics report, switch test
and program menu) share one palette, so the machine and the console look like the same product. Pick a color by its
role below, never a raw value, and add a role here before using a color that has none.

The palette is blue: the DMD's navy and ice blue are where it comes from. Game screens (attract, points, modes) and the
scene editor's own color coding aren't covered.

## Roles

Role | What it's for | Console (light / dark) | DMD scenes (RGB)
--- | --- | --- | ---
Ground | Behind everything | `--bg` `#f6f7f9` / `#0e1116` | black `0, 0, 0`
Surface | Cards, panels, inputs | `--surface` `#ffffff` / `#151a21` | —
Structure | Title bars, the highlighted row, the selected item | `--surface-selected` `#e1eefa` / `#16243f` | navy `26, 39, 82`
Value | Numbers and the text that matters most | `--text` `#14171c` / `#e8ecf1` | white `255, 255, 255`
Label | Names, headings, text that explains | `--muted` `#5e6673` / `#8b95a3` | ice blue `157, 205, 220`
Quiet label | A label beside a value it names, set back from it | `--muted` | slate `84, 122, 140`
Accent | What can be pressed, focus, and the selection's edge. Never data. | `--accent` `#0a6fa8` / `#3db4ee` | —
Attention | Asks the operator to act (a prompt, a confirm) | — | yellow `252, 200, 0`
Warning | Something may be wrong | `--warn` `#b35900` / `#e0a040` | —
Error | Something is wrong | `--danger` `#c62828` / `#ff6b6b` | red `223, 0, 75`
Good | Something is working | `--ok` `#1a7f37` / `#4ac26b` | —

A status color (attention, warning, error, good) always comes with words or an icon saying what it means, and is never
used for data.

## Data

Charted things take hues from `--series-1` to `--series-8`, in that order (blue, orange, aqua, yellow, pink, green,
violet, red), which is checked to tell neighbors apart with color blindness, in both light and dark. A thing keeps its
hue wherever it's shown and whatever else is filtered out:

- Switches are blue and drivers orange, as on the Events tab
- Metrics categories get their hue from the machine (`frontbox-metrics/src/hues.rs`), so the console and the DMD
  agree: frontbox's own categories have fixed hues, and a game's own take the rest in order of their names. Red is
  left for last, as it reads as something wrong.

The DMD draws the hues in their dark-mode values (`DATA_HUES` in `DmdMetricsReportScreenSystem`), as its ground is
black.
