# `src/ui/theme.rs` — colour schemes, fonts and icon buttons

> **Source:** [src/ui/theme.rs](../../../src/ui/theme.rs) · **Module:** `crate::ui::theme` · **Size:** 725 lines · Line links as of commit `105fb23`

## What this file is for

The look of the app's own chrome (not the artwork): colour **palettes**, egui styling, the Phosphor icon font,
and a few styled helpers (icon buttons, section headers).

- A `Palette` lists every UI colour: layered backgrounds (base → panel → surface → hover), text, one accent
  colour, timeline colours, warning colour.
- Built-in schemes: **Studio** (neutral charcoal, sage accent; where fresh installs start), **Graphite** (dark
  indigo), **Midnight** (blue-black, cyan accent), **Paper** (light). Studio is kept in prefs by name
  (`Scheme::key`, field `ui_scheme`), and the older `color_scheme` field says Graphite for it, because builds
  from before Studio fail a whole prefs file on a name they don't know.
  A **Custom** scheme is derived from five colours the user picks (`Palette::derive`).
- The current palette is kept in a thread-local cell, and the `tokens!` macro generates one function per colour
  (`theme::text()`, `theme::accent()`, `theme::bg_panel()`…) so UI code can ask for a colour by role.
- `premul` and `white_alpha` make translucent colours correctly (premultiplied in gamma space) — egui's own helpers
  make them too bright, so `clippy.toml` forbids those.

## How it connects

- **Used by:** almost every UI file ([ui/shell.rs](shell.md), [ui/tracks.rs](tracks.md),
  [ui/color_wheel.rs](color_wheel.md)…), [app.rs](../app.md) (`AppState::new` calls `install`, `apply_scheme` calls
  `apply`; `color_scheme`/`custom_colors` are saved in prefs).

## Rust concepts in this file

**A `macro_rules!` that writes functions.**
```rust
macro_rules! tokens {
    ($($name:ident),* $(,)?) => {
        $( pub fn $name() -> Color32 { palette().$name } )*
    };
}
tokens!(bg_base, bg_panel, text, accent, /* … */);
```
For each name in the list, the macro emits a function returning that palette field. `$( … ),*` means "repeat for
each comma-separated item". More: [Macros](../../rust-primer.md#macros)

**`thread_local!` + `Cell`.** `static PALETTE: Cell<Palette>` is a per-thread global you can replace
(`set`) and read (`get`) without `&mut` — the UI thread's current palette.
More: [Constants and statics](../../rust-primer.md#constants-and-statics)

**Associated constants as presets.** `Palette::GRAPHITE`, `Palette::MIDNIGHT`, `Palette::PAPER`.

## Types

### `struct Palette`
[src/ui/theme.rs:17](../../../src/ui/theme.rs#L17)

Every colour the app's chrome uses, by role.

| Field | Type | Meaning |
|---|---|---|
| `bg_base` | `Color32` | Deepest level — window background behind floating panels. |
| `bg_panel` | `Color32` | Floating panel fill (slightly translucent so the canvas glows through). |
| `bg_surface` | `Color32` | Elevated control surface (inputs, headers). |
| `bg_inactive` | `Color32` | Resting widget fill. |
| `bg_hover` | `Color32` | Hovered widget fill. |
| `faint_bg` | `Color32` | Alternate rows in striped lists. |
| `extreme_bg` | `Color32` | Text edits and other sunken fields. |
| `text` | `Color32` | Normal text colour. |
| `text_muted` | `Color32` | Secondary, dimmer text. |
| `text_hover` | `Color32` | Icons and text on a hovered widget. |
| `accent_text` | `Color32` | Text/icon drawn on top of an `accent` fill. |
| `stroke_thin` | `Color32` | Thin outlines and separators. |
| `accent` | `Color32` | The single accent colour for active/selected/playing things. |
| `accent_hover` | `Color32` | The accent when hovered. |
| `accent_dim` | `Color32` | Subtle accent tint for selection backgrounds. |
| `well` | `Color32` | The timeline's inset well, a step below the panel. |
| `row_line` | `Color32` | Hairline between timeline rows — quieter than the well's own edges. |
| `bar` | `Color32` | A drawing's bar on the timeline. |
| `bar_hover` | `Color32` | A timeline bar when hovered. |
| `warn` | `Color32` | Something out of range or clashing. |
| `key_layer` | `Color32` | Timeline markers for layer transform keys and camera keys. |
| `key_camera` | `Color32` | Timeline markers for camera keys (see `key_layer`). |
| `sheen` | `Color32` | What a faint highlight lightens or darkens toward: white over dark surfaces, black over light ones. See `tint`. |
| `light` | `bool` | Surfaces are light, so egui starts from its light visuals. |

### `const Palette::GRAPHITE`
[src/ui/theme.rs:64](../../../src/ui/theme.rs#L64)

```rust
pub const GRAPHITE: Palette = Palette {
    bg_base: Color32::from_rgb(14, 15, 18),
    bg_panel: Color32::from_rgba_premultiplied(22, 24, 28, 240),
    bg_surface: Color32::from_rgb(31, 34, 40),
    bg_inactive: Color32::from_rgb(27, 29, 34),
    bg_hover: Color32::from_rgb(42, 46, 55),
// …
```

The default cool-indigo dark palette.

### `const Palette::MIDNIGHT`
[src/ui/theme.rs:94](../../../src/ui/theme.rs#L94)

```rust
pub const MIDNIGHT: Palette = Palette {
    bg_base: Color32::from_rgb(8, 12, 20),
    bg_panel: Color32::from_rgba_premultiplied(13, 18, 28, 240),
    bg_surface: Color32::from_rgb(22, 30, 44),
    bg_inactive: Color32::from_rgb(18, 25, 37),
    bg_hover: Color32::from_rgb(32, 43, 62),
// …
```

Blue-black with a cyan accent.

### `const Palette::STUDIO`
[src/ui/theme.rs:126](../../../src/ui/theme.rs#L126)

```rust
pub const STUDIO: Palette = Palette {
    bg_base: Color32::from_rgb(36, 36, 36),
    bg_panel: Color32::from_rgba_premultiplied(27, 27, 27, 245),
    bg_surface: Color32::from_rgb(21, 21, 21),
    bg_inactive: Color32::from_rgb(44, 44, 44),
    bg_hover: Color32::from_rgb(50, 50, 50),
// …
```

Neutral charcoal with no tint, and a soft sage accent kept for what is active: the playhead, the picked tool, a toggle that is on. Selections are a quiet grey. Fields and buttons sit a step below the panel.

### `const Palette::PAPER`
[src/ui/theme.rs:155](../../../src/ui/theme.rs#L155)

```rust
pub const PAPER: Palette = Palette {
    bg_base: Color32::from_rgb(200, 202, 207),
    // premul(236, 237, 240, 245): still a touch see-through.
    bg_panel: Color32::from_rgba_premultiplied(227, 228, 231, 245),
    bg_surface: Color32::from_rgb(252, 252, 253),
    bg_inactive: Color32::from_rgb(226, 228, 233),
// …
```

Light grey surfaces and dark text.

### `enum Scheme`
[src/ui/theme.rs:251](../../../src/ui/theme.rs#L251)

Which colours the UI is drawn in. Stored with the app's preferences, never in a project.

| Variant | Meaning |
|---|---|
| `Studio` | The look new installs start in. Older builds don't know its name, so prefs keep it under `Scheme::key` and write Graphite where those builds read: see `Scheme::legacy`. |
| `Graphite` | Dark indigo: what the app looked like before Studio, and what prefs without a scheme name open in. |
| `Midnight` | Blue-black. |
| `Paper` | Light. |
| `Custom` | Worked out from the `BaseColors` kept beside the scheme. |

### `const Scheme::ALL`
[src/ui/theme.rs:265](../../../src/ui/theme.rs#L265)

```rust
pub const ALL: [Scheme; 5] = [Scheme::Studio, Scheme::Graphite, Scheme::Midnight, Scheme::Paper, Scheme::Custom];
```

Every scheme, in menu order.

### `const Scheme::PRESETS`
[src/ui/theme.rs:266](../../../src/ui/theme.rs#L266)

```rust
pub const PRESETS: [Scheme; 4] = [Scheme::Studio, Scheme::Graphite, Scheme::Midnight, Scheme::Paper];
```

The built-in schemes (all but Custom).

### `struct BaseColors`
[src/ui/theme.rs:317](../../../src/ui/theme.rs#L317)

The five colours a custom scheme is picked as.

| Field | Type | Meaning |
|---|---|---|
| `bg` | `[u8; 3]` | Behind the floating panels. |
| `panel` | `[u8; 3]` | Floating panel colour. |
| `widget` | `[u8; 3]` | Buttons, fields and sliders. |
| `text` | `[u8; 3]` | Text colour. |
| `accent` | `[u8; 3]` | Accent colour. |

### `macro_rules! tokens`
[src/ui/theme.rs:364](../../../src/ui/theme.rs#L364)

Generates `pub fn <name>() -> Color32` for each listed palette field, reading the current palette.

### `const WINDOW_ROUNDING`
[src/ui/theme.rs:420](../../../src/ui/theme.rs#L420)

```rust
pub const WINDOW_ROUNDING: f32 = 6.0;
```

Corner radius of floating panels and windows.

## `impl Palette`

### `Palette::derive`
[src/ui/theme.rs:186](../../../src/ui/theme.rs#L186)

```rust
pub fn derive(b: BaseColors) -> Palette
```

A whole palette worked out from five colours. Everything else is a mix of those, the way the presets' in-between shades relate to them, so a custom scheme hangs together however the five are picked.

### `Palette::base`
[src/ui/theme.rs:231](../../../src/ui/theme.rs#L231)

```rust
pub fn base(&self) -> BaseColors
```

The five colours a custom scheme is made from, as this palette has them — where "Start from" begins.

## `impl Scheme`

### `Scheme::label`
[src/ui/theme.rs:268](../../../src/ui/theme.rs#L268)

```rust
pub fn label(self) -> &'static str
```

The scheme's display name.

### `Scheme::palette`
[src/ui/theme.rs:279](../../../src/ui/theme.rs#L279)

```rust
pub fn palette(self, custom: BaseColors) -> Palette
```

The palette this scheme draws in; `custom` is only read by Custom.

### `Scheme::key`
[src/ui/theme.rs:290](../../../src/ui/theme.rs#L290)

```rust
pub fn key(self) -> &'static str
```

The name prefs keep it under.

### `Scheme::from_prefs`
[src/ui/theme.rs:302](../../../src/ui/theme.rs#L302)

```rust
pub fn from_prefs(key: &str, legacy: Scheme) -> Scheme
```

The scheme prefs keep as `key`, else `legacy`: the field older prefs (and older builds) have.

### `Scheme::legacy`
[src/ui/theme.rs:307](../../../src/ui/theme.rs#L307)

```rust
pub fn legacy(self) -> Scheme
```

What builds that don't know Studio read in its place.

## `impl Default for BaseColors`

### `BaseColors::default`
[src/ui/theme.rs:328](../../../src/ui/theme.rs#L328)

```rust
fn default() -> Self
```

Graphite's five base colours.

## Free functions

### `mix`
[src/ui/theme.rs:334](../../../src/ui/theme.rs#L334)

```rust
fn mix(a: Color32, b: Color32, t: f32) -> Color32
```

`a` moved fraction `t` of the way to `b`, in sRGB.

### `luminance`
[src/ui/theme.rs:340](../../../src/ui/theme.rs#L340)

```rust
pub fn luminance(c: Color32) -> f32
```

WCAG relative luminance, 0 (black) to 1 (white).

### `contrast`
[src/ui/theme.rs:349](../../../src/ui/theme.rs#L349)

```rust
pub fn contrast(a: Color32, b: Color32) -> f32
```

WCAG contrast ratio between two colours, 1 to 21.

### `palette`
[src/ui/theme.rs:360](../../../src/ui/theme.rs#L360)

```rust
pub fn palette() -> Palette
```

The palette the UI is drawn in now.

### `tint`
[src/ui/theme.rs:382](../../../src/ui/theme.rs#L382)

```rust
pub fn tint(a: u8) -> Color32
```

A faint highlight at alpha `a`, toward white on a dark palette and black on a light one — what a picked row or a hovered bar is lifted by.

### `window_shadow`
[src/ui/theme.rs:389](../../../src/ui/theme.rs#L389)

```rust
pub fn window_shadow() -> Shadow
```

The shadow under floating windows: soft on light surfaces, where a dark one reads as a smudge.

### `premul`
[src/ui/theme.rs:409](../../../src/ui/theme.rs#L409)

```rust
pub fn premul(r: u8, g: u8, b: u8, a: u8) -> Color32
```

Straight-alpha sRGB colour, premultiplied in gamma space.

### `white_alpha`
[src/ui/theme.rs:415](../../../src/ui/theme.rs#L415)

```rust
pub const fn white_alpha(a: u8) -> Color32
```

White at alpha `a` — also the tint that draws a texture at opacity `a`.

### `install`
[src/ui/theme.rs:422](../../../src/ui/theme.rs#L422)

```rust
pub fn install(ctx: &egui::Context)
```

Called once at startup: adds the Phosphor icon font to egui's fonts, sets text sizes (slightly smaller body text
for a denser look), animation timing, and the initial visuals for both light and dark OS themes.

### `apply`
[src/ui/theme.rs:462](../../../src/ui/theme.rs#L462)

```rust
pub fn apply(ctx: &egui::Context, p: Palette)
```

Draw the UI in `p` from the next frame on.

### `visuals`
[src/ui/theme.rs:471](../../../src/ui/theme.rs#L471)

```rust
fn visuals() -> Visuals
```

Builds egui's `Visuals` (widget fills, strokes, selection colour, window rounding, shadows…) from the current
palette. Sliders get a filled rail and a flat handle. One egui quirk shapes the pressed state: egui draws
*strong* text in the pressed widget's text colour, so that colour is the bright hover one (it has to read on the
panel), and where it wouldn't read on the accent, a press fills with `accent_dim` instead.

### `icon_button`
[src/ui/theme.rs:540](../../../src/ui/theme.rs#L540)

```rust
pub fn icon_button(ui: &mut egui::Ui, icon: &str, tooltip: &str) -> egui::Response
```

Tooltip-decorated icon-only button, 28×22, with no frame until the pointer is over it (then a `bg_hover`
fill, painted into a slot reserved before the button so it sits underneath).

### `quiet_icon_button`
[src/ui/theme.rs:562](../../../src/ui/theme.rs#L562)

```rust
pub fn quiet_icon_button(ui: &mut egui::Ui, icon: &str, tooltip: &str) -> egui::Response
```

A smaller icon button with no frame until the pointer is over it, for a row that carries several — a guide's eye, lock and magnet — so they don't crowd out the row's name.

### `icon_toggle`
[src/ui/theme.rs:580](../../../src/ui/theme.rs#L580)

```rust
pub fn icon_toggle(ui: &mut egui::Ui, icon: &str, tooltip: &str, selected: bool) -> egui::Response
```

Selectable icon button used in the tool palette. When selected it shows the accent fill via the active widget visuals; an accent underline reinforces it.

### `icon_text`
[src/ui/theme.rs:599](../../../src/ui/theme.rs#L599)

```rust
pub fn icon_text(icon: &str, label: &str) -> String
```

An icon glyph followed by a label, as one string.

### `section_header`
[src/ui/theme.rs:603](../../../src/ui/theme.rs#L603)

```rust
pub fn section_header(ui: &mut egui::Ui, icon: &str, title: &str)
```

Draws a panel section header: an icon and a title in the muted header style.

## Tests

### `mod tests`

Run with `cargo test ui::theme::tests` · 6 tests

| Test | What it checks |
|---|---|
| [`pressed_and_strong_text_read`](../../../src/ui/theme.rs#L648) | A pressed widget's text reads on its fill, and strong text, which egui draws in that colour, on the panel. |
| [`every_preset_reads`](../../../src/ui/theme.rs#L664) | Every preset reads. |
| [`a_custom_scheme_made_from_a_preset_reads_too`](../../../src/ui/theme.rs#L671) | A custom scheme made from a preset reads too. |
| [`a_custom_scheme_keeps_its_five_colours`](../../../src/ui/theme.rs#L680) | A custom scheme keeps its five colours. |
| [`applying_a_scheme_restyles_both_slots`](../../../src/ui/theme.rs#L697) | The scheme lands in both of egui's style slots, and the accessors follow it. |
| [`premultiplying_stays_in_gamma_space`](../../../src/ui/theme.rs#L713) | Premultiplying stays in gamma space. |

**Test helpers** (used only by the tests above):

- [`over`](../../../src/ui/theme.rs#L618) — Opaque colour a translucent panel fill shows as over `under`.
- [`readable`](../../../src/ui/theme.rs#L626) — Body text, muted text and the accent read on the surfaces they sit on: WCAG AA for text (4.5), and 3 for muted labels and the accent.
