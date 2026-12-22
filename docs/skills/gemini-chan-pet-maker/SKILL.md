---
name: gemini-chan-pet-maker
description: >-
  Use this skill when the user wants to create, illustrate, customize, or package a new
  character pack (.zip) for the gemini-chan Antigravity desktop pet from a character concept,
  game screenshot, or reference artwork using Nano Banana (image-generator).
---

# gemini-chan Pet Maker

Create a complete, engine-verified `.zip` character pack (cutout Live2D-style rigged puppet, 12 chin-aligned expressions, poses, props, custom HUD/bubble theme, and local CFG dialogue corpus) with zero Rust coding required.

## Prerequisites & CLI Location

Locate a compiled `gemini-chan.exe` first (in priority order):
1. `.\gemini-chan.exe` or `.\target\release\gemini-chan.exe` (inside workspace / release folder)
2. `%USERPROFILE%\.gemini\config\plugins\gemini-chan\bin\gemini-chan.exe`
3. Ask the user for the folder where they unzipped gemini-chan Desktop Pet if neither exists.

Do NOT build from source unless working inside the source repository. All asset slicing, chin alignment, preview rendering, validation, and `.zip` packaging are built into `gemini-chan.exe`:
- `gemini-chan.exe cut-sheet`
- `gemini-chan.exe blend-blink`
- `gemini-chan.exe render-preview`
- `gemini-chan.exe validate-pack`
- `gemini-chan.exe pack-zip`

---

## Workflow Phases

### Phase 0: Gather Character Brief
Confirm with the user (or infer cleanly from their prompt + reference images):
- `pack_id`: lowercase ASCII slug (e.g., `silver-detective`, `firefly-chibi`).
- `display_name`: tray/UI display name.
- Visual references (user images, outfit colors, signature accessories such as hat/ears/halo/ahoge/hair-locks/cape).
- Voice & personality (e.g., calm detective, cheerful gremlin, sleepy scholar) and language (default `zh_cn`).
- Whether to craft a custom matching UI skin (bubble frame, HUD card, menu frame, icons, color palette) or inherit the default UI.

Choose a clean working folder (for example `<work_dir>/<pack_id>/raw/` for generated raw sheets and `<work_dir>/<pack_id>/pack/` for the output pack).

---

### Phase 1: Concept Sheet Draft (MANDATORY User Checkpoint)
Read [references/prompts-guide.md](./references/prompts-guide.md) before calling `image-generator` (Nano Banana).

1. Stage any user reference images cleanly if needed, then invoke `image-generator` to draw **1 full SD Chibi Concept Sheet** showing standing, sitting, and core expression vibe in matching anime shading.
2. Enforce **true 2.0–2.2 head SD / Nendoroid chibi proportions** (~48% head height, stubby cute limbs, rounded torso — NEVER miniature adult anatomy, which causes uncanny valley).
3. Inspect the generated concept image via `read_file`. Check proportion appeal, costume accuracy, and face charm.
4. Present the draft to the user and **wait for explicit approval** (plus any micro-edits such as removing an unwanted mole, refining hair/accessories, or adjusting proportions) before batch-generating sprite sheets.

---

### Phase 2: Batch-Generate `#00FF00` Sprite Sheets via Nano Banana
Read [references/prompts-guide.md](./references/prompts-guide.md) for the exact prompts, grid layouts, and forbidden colors. Pass the approved concept sheet (and key reference images) as `image-generator` inputs so style stays 100% consistent across every sheet.

Generate in parallel batches (all character/prop sheets on flat `#00FF00` neon green, zero shadows, zero text labels, wide gutters, **zero green hues inside eyes/gems/lenses/clothes/seals**):
1. **Body Parts (`3x2`)**: `[torso_with_neck, leg_left+leg_right, arm_left+arm_right, hair_back, hair_lock_left+hair_lock_right, cape/tail]`.
2. **Accessories & Seated Body (`3x2`)**: `[headgear/hat/ears, sit_body, sit_leg_left+sit_leg_right, ahoge/clip, optional_prop_orbit, extra_hair_or_skip]`.
3. **Primary Expressions (`4x2`, headless/neckless front-hair+face plates)**: slot 0 MUST be `smile`, followed by `calm, surprised, shy, pout, wink_laugh, serious, aggrieved`.
4. **Extra Expressions (`2x2`, headless/neckless, identical head angle & scale to slot 0)**: `[jitome, smug, starry, drowsy]`. *(Optional extended `2x2` sheet: `[blink, dizzy, redhot, coaxed]` for dedicated blinking and poke/shake reactions.)*
5. **Full Poses (`2x2`)**: `[drag, sleep, lie_window, work]`. *(Optional extra poses: `side_peek_left/right`, `side_peek_found_left/right`, `side_peek_blink_left/right` via `blend-blink`, and `bye` waving farewell pose for exit animation.)*
6. **Work & Idle Props (`2x2`)**: `[wrench, quill_pad, magnifier, teacup]`. *(Optional extended `2x2` tool props: `[paintbrush, terminal, beacon, _]` for drawing, shell commands, and subagent delegation.)*
7. **Pack Square Icon (`1x1`)**: chest-up portrait card icon (`icon.png`).
8. **Optional Matching UI Skin**:
   - **Frames (`2x2` on `#00FF00` outside the panels only)**: `bubble_frame`, `hud_frame`, and `menu_frame` MUST have solid opaque interior fills (never green/transparent inside), and `bubble_frame` MUST have **NO speech tail/pointer**. Slot `[bubble_frame, hud_frame, menu_frame, icon_stay_or_skip]`.
   - **Menu Icons (`2x2`)**: `[icon_stay, icon_agy, icon_hud, icon_sleep]`.
   - **HUD Status Badges (`2x2` or synthesized)**: `[status_working, status_done, status_wait, _]`.

Visually inspect EVERY sheet with `read_file` right after generation. Regenerate any sheet that has clipping, green-tinted gems/eyes, merged sprites across gutters, extra hands/tails, or speech tails on `bubble_frame`.

---

### Phase 3: Slice, De-Green & Chin-Align with `gemini-chan.exe cut-sheet`
Run `gemini-chan.exe cut-sheet` for each sheet (example flags in [references/pack-spec.md](./references/pack-spec.md)):

- Always use `--align-chin-self --pad 12 --max-dim 320` on the **`4x2` primary expression sheet** (where cell 0 is `expressions/smile`). This locks canonical canvas dimensions and center chin `Y`.
- Always pass `--align-chin-to <pack_dir>/expressions/smile.png` on the **`2x2` extra expression sheet** (and any optional extended expression sheet). Every expression shares exact pixel dimensions and `<= 4 px` chin drift, preventing floating or jumping heads when expressions switch.
- For optional `poses/side_peek_blink_left.png` / `poses/side_peek_blink_right.png`, generate closed-eye edits from `side_peek_left.png` / `side_peek_right.png` and composite ONLY the eye region with `gemini-chan.exe blend-blink` so the clinging edge, hair, and alpha stay bit-for-bit identical.
- Use `left+right` pair syntax (e.g. `parts/arm_left+parts/arm_right`) when left/right limbs share one cell.
- Pass `--out-plaque <pack_dir>/ui/badge_effort_frame.png` when cutting `ui/hud_frame` to synthesize a matching rounded `96x34` effort nameplate automatically.

Inspect key cut PNGs via `read_file` (or check dimension logs) if any limb pair looks off-center.

---

### Phase 4: Author `pack.toml`, `rig.toml` & Visually QA `preview_assembled.png`
Read [references/pack-spec.md](./references/pack-spec.md) for all schema fields, bone hierarchy, `anim_role` names, and `[ui.theme]` keys.

Critical rigging rules:
- Attach **ALL** head accessories (`hair_back`, `hair_lock_left`, `hair_lock_right`, `head_plate`, `hat`, `ear_left`, `ear_right`, `clip`, `ahoge`) to `parent = "head"` so hat/ears/hair orbit and tilt rigidly with the head during head shakes and window-drop startle.
- Ensure standing `torso.png` and sitting `sit_body.png` both extend a neck stub slightly behind `head_plate` chin (`head_plate` has higher `z_order`) so head tilt never reveals a gap or "no neck" look.
- `sit_parts` completely replaces `parts` when seated/perched — do NOT include a standing full-length cape inside `sit_parts` if `sit_body` already draws a seated cloak/coat.
- Keep standing `rig.bones`, sitting `rig.sit_bones`, and all `[poses.*]` at consistent character height (around 240–270 px tall in `512x512` virtual canvas; feet resting on baseline `y ~ 368` in preview).

Verify assembly visually before moving on:
1. Run `.\gemini-chan.exe render-preview <pack_dir> | Out-Host`.
2. Open `<pack_dir>/preview_assembled.png` via `read_file`.
3. Verify: standing posture, sitting posture, dragged pose, lie-on-window pose, and corner sleep pose share cohesive proportions; neck connects cleanly; hat sits properly on `head_plate`; UI frames/icons look crisp and unobstructed. Adjust `rig.toml` offsets/scales and re-render until spotless.

---

### Phase 5: Write Character Dialogue Corpus (`dialogue/<pack_id>.toml`)
Read [references/dialogue-guide.md](./references/dialogue-guide.md) for rule predicates, transient symbols, CFG syntax, and the full list of required `event_kind` triggers.

Requirements:
- Keep lines crisp, punchy, and 100% faithful to the character's voice (zero leaked catchphrases from default characters).
- **Pure Spoken Dialogue Rule**: Never include parenthetical stage directions (e.g., `(swishes tail)`, `（脚尖晃了半圈）`) or third-person action narration inside speech bubbles. Use `[mood=...]` tags and `expression` instead — the runtime automatically translates moods/events into subtle physical micro-gestures (`EarFlick`, `TailSwish`, `AttentionHop`, `SoftNod`).
- Include **all** core lifecycle/telemetry events (`SessionStart`, `PreToolUse`/`PreInvocation`, `PostToolUse` errors, `Stop`, `AgyTurnDone`, `IdleTick`, `Sleep`, `Wake`, `QuotaRefreshed`, `SessionSwitched`, `WaitingUserInput`, `StepProgress`, `StepError`, `PlanToExec`, `PlanToReview`, `FocusUpdated`, `ToolActivity`).
- Include **all** user interaction & window events (`UserClick`, `UserHeadpat`, `UserDrag`, `PerchLand`, `WindowDrop`, `WindowShake`, `TailPoke`), plus optional extended events (`SidePeekAttach`, `SidePeekFound`, `SidePeekIdle`, `RunWallBonk`, `AppQuit`, `Poke*`, `PetShaken`, `Quota*`, `Context*`, `TurnDoneBig`, `Multi*`, `LongRun`, `Rival*`, `Subagent*`, `LongSession`, `FridayEvening`).
- Include **all 11 settings feedback events** (`StayPutOn`, `StayPutOff`, `FocusAgyOk`, `FocusAgyMissing`, `AlwaysOnTopOn`, `AlwaysOnTopOff`, `PerchOn`, `PerchOff`, `FollowActiveOn`, `FollowActiveOff`, `DialogueReloaded`) with `cooldown_secs = 0.0` and `bypass_budget = true`.
- Never place raw Markdown backticks (`` ` ``) around commands or code inside dialogue text; use `「」` brackets cleanly.

---

### Phase 6: Validate & Package `.zip`
1. Run validation on the unpacked folder:
   ```powershell
   .\gemini-chan.exe validate-pack <pack_dir> | Out-Host
   ```
   Fix every reported error (missing icon/texture, expression chin drift > 4px, invalid hex color, CFG syntax/undefined symbol) until exit code is `0`.
2. Delete temporary `preview_*.png` if still in `<pack_dir>` (though `pack-zip` already excludes `preview_*.png`), then build the `.zip`:
   ```powershell
   .\gemini-chan.exe pack-zip <pack_dir> --out <out_dir>\<pack_id>.zip | Out-Host
   ```
3. Run final validation directly on the `.zip` archive:
   ```powershell
   .\gemini-chan.exe validate-pack <out_dir>\<pack_id>.zip | Out-Host
   ```
4. Hand `<pack_id>.zip` to the user and tell them to copy it into `assets\packs\` next to `gemini-chan.exe`, then right-click the tray icon -> switch character pack!
