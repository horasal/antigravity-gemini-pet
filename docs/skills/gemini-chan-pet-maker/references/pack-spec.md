# Character Pack Specification & SDK Commands

## 1. Directory & `.zip` Archive Layout

Every character pack has this structure at the root of the directory or `.zip`:

```text
<pack_id>/
├── pack.toml               # Required manifest
├── rig.toml                # Required skeleton, parts, expressions, poses, props, [ui]
├── icon.png                # Required tray/preview square icon
├── dialogue/
│   └── <pack_id>.toml      # Recommended character dialogue corpus (referenced by pack.toml)
├── parts/                  # Cutout sprites (torso, head hair layers, limbs, props...)
├── expressions/            # 12 uniformly sized, chin-aligned face plates
├── poses/                  # drag, sleep, lie_window, work (and optional sit fallback)
└── ui/                     # Optional custom frames, icons, effort badge, status badges
```

## 2. `pack.toml` Schema

```toml
id = "my-custom-pet"                 # Unique lowercase slug matching filename if zipped
name = "我的桌宠（展示名）"           # Default display name in system tray selector
version = "0.1.0"
author = "YourName"
rig = "rig.toml"
icon = "icon.png"
dialogue = "dialogue/my_pet.toml"    # Default corpus inside pack; omit to fall back

[name_i18n]                          # Optional localized display names ("zh" / "en")
zh = "我的桌宠"
en = "My Custom Pet"

[dialogue_i18n]                      # Optional localized dialogue corpora ("zh" / "en")
zh = "dialogue/zh_cn_my_pet.toml"
en = "dialogue/en_my_pet.toml"
```

## 3. SDK CLI Commands (`gemini-chan.exe`)

> Note: `gemini-chan.exe` uses the Windows GUI subsystem so launching the pet never flashes a console. When running CLI subcommands in PowerShell, pipe to `| Out-Host` so PowerShell waits synchronously and prints output.

### `cut-sheet` — Slice & De-Green Sprite Sheets
```powershell
# Body parts (split pairs with '+'; skip unused slots with '_')
.\gemini-chan.exe cut-sheet --input raw\body.jpg --out-dir pack --grid 3x2 --pad 4 --max-dim 512 --names "parts/torso,parts/leg_left+parts/leg_right,parts/arm_left+parts/arm_right,parts/hair_back,parts/hair_lock_left+parts/hair_lock_right,parts/cape" | Out-Host

# Accessories & seated body
.\gemini-chan.exe cut-sheet --input raw\sit_acc.jpg --out-dir pack --grid 3x2 --pad 4 --max-dim 512 --names "parts/hat,parts/sit_body,parts/sit_leg_left+parts/sit_leg_right,parts/ahoge,_,_" | Out-Host

# Primary 4x2 expressions (cell 0 MUST be expressions/smile) — locks uniform size + chin baseline
.\gemini-chan.exe cut-sheet --input raw\expr1.jpg --out-dir pack --grid 4x2 --pad 12 --max-dim 320 --align-chin-self --names "expressions/smile,expressions/calm,expressions/surprised,expressions/shy,expressions/pout,expressions/wink_laugh,expressions/serious,expressions/aggrieved" | Out-Host

# Extra 2x2 expressions — aligns directly to smile.png's exact canvas & chin_y
.\gemini-chan.exe cut-sheet --input raw\expr2.jpg --out-dir pack --grid 2x2 --align-chin-to pack\expressions\smile.png --names "expressions/jitome,expressions/smug,expressions/starry,expressions/drowsy" | Out-Host

# Full poses + Props
.\gemini-chan.exe cut-sheet --input raw\poses.jpg --out-dir pack --grid 2x2 --pad 6 --max-dim 560 --names "poses/drag,poses/sleep,poses/lie_window,poses/work" | Out-Host
.\gemini-chan.exe cut-sheet --input raw\props.jpg --out-dir pack --grid 2x2 --pad 4 --max-dim 180 --names "parts/prop_wrench,parts/prop_quill_pad,parts/prop_magnifier,parts/prop_teacup" | Out-Host

# Optional UI frames + auto-synthesized 96x34 effort plaque
.\gemini-chan.exe cut-sheet --input raw\ui_frames.jpg --out-dir pack --grid 2x2 --pad 2 --out-plaque pack\ui\badge_effort_frame.png --names "ui/bubble_frame,ui/hud_frame,ui/menu_frame,ui/icon_stay" | Out-Host
.\gemini-chan.exe cut-sheet --input raw\ui_icons.jpg --out-dir pack --grid 2x2 --pad 2 --max-dim 128 --names "ui/icon_stay,ui/icon_agy,ui/icon_hud,ui/icon_sleep" | Out-Host
.\gemini-chan.exe cut-sheet --input raw\ui_status.jpg --out-dir pack --grid 2x2 --pad 2 --max-dim 96 --names "ui/status_working,ui/status_done,ui/status_wait,_" | Out-Host
```

### `blend-blink` — Composite Eye-Only Blink Frames onto Pixel-Identical Base Poses
```powershell
.\gemini-chan.exe blend-blink --base pack\poses\side_peek_left.png --edited raw\side_peek_left_blink.jpg --out pack\poses\side_peek_blink_left.png --x-min 0.30 --x-max 0.88 --y-min 0.32 --y-max 0.47 | Out-Host
.\gemini-chan.exe blend-blink --base pack\poses\side_peek_right.png --edited raw\side_peek_right_blink.jpg --out pack\poses\side_peek_blink_right.png --x-min 0.12 --x-max 0.70 --y-min 0.32 --y-max 0.47 | Out-Host
```
*If the edited image has a `#00FF00` background, `blend-blink` automatically strips green and crops before resizing to the base dimensions; it only composites RGB inside the feathered box while preserving the base sprite's exact alpha channel everywhere.*

### `render-preview` / `validate-pack` / `pack-zip`
```powershell
.\gemini-chan.exe render-preview pack | Out-Host
.\gemini-chan.exe validate-pack pack | Out-Host
.\gemini-chan.exe pack-zip pack --out my-custom-pet.zip | Out-Host
.\gemini-chan.exe validate-pack my-custom-pet.zip | Out-Host
```

---

## 4. `rig.toml` Reference

### Coordinate System & Bones
The virtual puppet canvas is `canvas_width = 512.0`, `canvas_height = 512.0`, `hit_scale_ref = 1.0`.
Standard chibi proportions place standing feet near `y = 390..405` inside `512x512`:
- Standing `[bones]`:
  - `root_pos = [256.0, 300.0]`
  - `torso_offset = [0.0, 0.0]`
  - `head_offset = [0.0, -57.0]` (head-neck pivot around `[256, 243]`)
- Sitting `[sit_bones]`:
  - `root_pos = [256.0, 300.0]`
  - `torso_offset = [0.0, 0.0]`
  - `head_offset = [0.0, -47.0]` (slightly lower seated center of gravity)

Every `[[parts]]` / `[[sit_parts]]` entry computes world pivot = `bone_origin(parent) + offset`, and aligns the sprite texture point `(anchor[0] * w * scale, anchor[1] * h * scale)` to that pivot:
- `head_plate` MUST set `parent = "head"`, `is_expression_plate = true`, `anim_role = "head"`, `anchor = [0.5, 0.96]`, `offset = [0.0, 0.0]`, and `scale` scaled so head height is ~`140–155 px` (`scale = 152.0 / expr_height`).
- All head accessories (`hair_back`, `hair_lock_left`, `hair_lock_right`, `hat`, `ear_left`, `ear_right`, `clip`, `ahoge`) MUST also use `parent = "head"` so they orbit and rotate seamlessly whenever `head_plate` tilts!
- Choose `z_order` cleanly back-to-front:
  - `5..15`: `tail`, `cape` (`parent = "torso"`, `anim_role = "cape"` or `"tail"`)
  - `20..26`: `hair_back`, `hair_lock_left`, `hair_lock_right` (`parent = "head"`)
  - `30..33`: `leg_left`, `leg_right` (or `sit_leg_left`, `sit_leg_right` in `sit_parts`) (`parent = "root"`)
  - `40..42`: `arm_left`, `arm_right` (`parent = "torso"`)
  - `50`: `torso` / `sit_body` (`parent = "torso"`, `anim_role = "breath"`)
  - `60..61`: `ear_left`, `ear_right` (`parent = "head"`)
  - `70`: `head_plate` (`parent = "head"`, `is_expression_plate = true`, `anim_role = "head"`)
  - `80..95`: `ahoge`, `clip`, `hat` (`parent = "head"`, above `head_plate`!)
  - `100`: optional floating `orbit_star` (`parent = "root"`, `anim_role = "orbit_star"`)

Supported `anim_role` values driven by the runtime controller:
`"head"`, `"breath"`, `"tail"`, `"cape"`, `"ahoge"`, `"ear_left"`, `"ear_right"`, `"clip"`, `"hat"`, `"hair_lock_left"`, `"hair_lock_right"`, `"hair_back"`, `"arm_left"`, `"arm_right"`, `"leg_left"`, `"leg_right"`, `"sit_leg_left"`, `"sit_leg_right"`, `"orbit_star"`, plus automatic pinned-edge soft-body mesh deformation for `"side_peek_left"` (`8x12`, pinned at `u = 1.0`) and `"side_peek_right"` (`8x12`, pinned at `u = 0.0`).

Recommended spring block for secondary motion parts (hair/ears/cape/tail/head):
```toml
[parts.spring]
freq = 2.0
damping = 0.45
response = 0.85
max_angle_deg = 14.0
velocity_gain = 0.004
```

### Required & Optional Expression, Pose & Prop Maps
- `[expressions]`: define all 12 required keys: `smile`, `calm`, `surprised`, `shy`, `pout`, `wink_laugh`, `serious`, `aggrieved`, `jitome`, `smug`, `starry`, `drowsy`.
  - Optional extended keys (gracefully fallback when omitted): `blink`, `dizzy`, `redhot`, `coaxed`.
- `[poses.sit]`, `[poses.sleep_corner]`, `[poses.lie_window]`, `[poses.drag]`, `[poses.work]`:
  each has `texture`, `scale` (target rendered height ~`220–255 px`), `anchor = [0.5, 0.94..0.96]` (bottom baseline except `sleep_corner` around `0.88`), `seat_y_ratio` (matching `anchor[1]`).
  - Optional window-side cling & peek poses (flat clinging edge sits on `x = 0.97` for `left` and `x = 0.03` for `right`, `anchor = [0.97/0.03, 0.55]`, `seat_y_ratio = 0.55`, `scale ~ 0.54`):
    `[poses.side_peek_left]`, `[poses.side_peek_right]`, `[poses.side_peek_found_left]`, `[poses.side_peek_found_right]`, `[poses.side_peek_blink_left]`, `[poses.side_peek_blink_right]`.
  - Optional exit farewell pose: `[poses.bye]` (`anchor = [0.5, 0.96]`, `seat_y_ratio = 0.96`, `scale ~ 0.58`; runtime fades alpha when `farewell_progress > 0.70`).
- `[props]`: required `wrench`, `quill_pad`, `magnifier`, `teacup`.
  - Optional extended tool props: `paintbrush` (`drawing`), `terminal` (`running`), `beacon` (`delegating`).
- Optional v3 `[mesh_rig]` mode: `version = 3` packs may declare `[mesh_rig]` (`rig_json`, `art_prefix`, optional `winter_rig_json` / `winter_art_prefix`, `stage_w`, `stage_h`, `target_height`) for full dense-mesh WebP rigs with per-pack seasonal outfits.

### Named Outfits (`[[outfits]]`) & Per-Outfit Part Overrides
Cutout packs may declare model-matched or manually selectable skins using `[[outfits]]` entries:
```toml
[[outfits]]
id = "helium"
name = "Helium Cat"
match_models = ["helium"]             # Case-insensitive keywords matched in Auto mode

[outfits.name_i18n]
zh = "氦猫 (Helium)"
en = "Helium Cat"

[outfits.parts]
torso_outfit = "outfits/helium/parts/torso_outfit.png"

[outfits.part_overrides.prop_gemini_star]
scale = 0.172                         # Optional: scale, scale_y, anchor, offset, offset_delta, base_angle_deg
# offset_delta = [2.0, -3.0]          # Additive nudge applied to both standing & sitting rigs
```
- `[outfits.part_overrides.<part_id>]` supports optional `scale`, `scale_y`, `anchor`, `offset` (replaces base offset), `offset_delta` (adds to both standing & sitting base offsets without clobbering either), and `base_angle_deg`.

### Assembled Proportion QA Gates
Always inspect the **assembled** standing and sitting previews (not just concept art) and confirm:
- Head height `H` (crown excluding ears/ahoge to chin) is **≥ 48%** of total skull-to-feet height (~1.9–2.1 heads tall).
- Chin-to-collar/shoulder gap is **≤ 0.10 H** (minimal visible neck; head sits cleanly on collar).
- Arm length (shoulder to fingertips) is **≤ 0.55 H** (compact rounded chibi arms).
- For every `[[outfits]]` anatomical body part (`tail`, `torso_outfit`, `sit_body`, `arm_*`, `leg_*`, `sit_leg_*`), `validate-pack` verifies rendered width, height, aspect ratio, opaque area, and normalized silhouette IoU against the base part (warning at >15% drift or IoU < 0.50; hard error at >35% dim/aspect drift or >50% area drift), plus symmetric margins on non-`side_peek` poses.

### `[ui]` & `[ui.theme]` (Optional Skinning)
```toml
[ui]
bubble_frame = "ui/bubble_frame.png"
hud_frame = "ui/hud_frame.png"
menu_frame = "ui/menu_frame.png"
icon_pat = "ui/icon_stay.png"      # Legacy slot fallback; icon_stay overrides top-left tile
icon_agy = "ui/icon_agy.png"
icon_hud = "ui/icon_hud.png"
icon_sleep = "ui/icon_sleep.png"
icon_stay = "ui/icon_stay.png"
badge_effort_frame = "ui/badge_effort_frame.png"
status_working = "ui/status_working.png"
status_done = "ui/status_done.png"
status_wait = "ui/status_wait.png"

[ui.theme] # All fields optional; accept #RRGGBB or #RRGGBBAA
bubble_text = "#2B1F18"         # Dark ink for parchment bubbles; light ink if dark bubble
bubble_tail_fill = "#F4EDE0F4"
bubble_tail_border = "#8E7246E6"
hud_title = "#E6C67E"
hud_primary = "#F4EFE6"
hud_secondary = "#C8BED0"
hud_status_active = "#A4DCD2"
hud_ctx_accent = "#B8CCE4"
hud_quota_accent = "#DF8C9A"
accent_border = "#C8A464EB"
menu_tile_bg = "#222430C8"
menu_tile_hover = "#443A56E1"
menu_tile_active = "#4A3C38D8"
menu_text = "#F2ECE4"
ring_ctx = "#D2DCEBFA"
ring_cache = "#96B8D4F2"
ring_quota = "#D2465EFA"
ring_warn = "#E4A84EFA"
ring_crit = "#EB4256FA"
```
