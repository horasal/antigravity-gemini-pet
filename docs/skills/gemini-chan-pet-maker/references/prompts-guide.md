# Nano Banana (`image-generator`) Prompt Templates & Visual QA

Every sprite sheet (except UI frames' solid interiors) MUST be drawn on a **pure flat neon-green `#00FF00` background** with clean black/colored cel lineart, **zero shadows, zero gradients on the background, zero text labels, zero grid divider lines, and wide empty green gutters between items**.

## Critical Chroma-Key Safety Rule (NO GREEN INSIDE ART)
The engine removes pixels with high green excess (`g - max(r, b)`). Therefore **NEVER** allow mint, emerald, lime, leaf-green, or cyan-green highlights inside:
- eyes or pupils (shift green/aqua eyes toward sapphire blue, violet, amber, crimson, or rose-gold)
- gems, buttons, potions, magnifying glass lenses (use clear icy sky-blue `#8EC8F8` instead of teal-green)
- wax seals, ribbons, foliage badges, or metal reflections

Always explicitly append `"ABSOLUTELY NO green tones, NO mint, NO emerald inside the character or objects"` to prompts if the character palette leans cool.

---

## 1. Phase 1: Concept Sheet Draft (User Checkpoint)

Ask `image-generator` with your character reference image(s):
> "Chibi character design turnaround & expression reference sheet of [CHARACTER_DESCRIPTION], matching crisp modern anime game illustration style. STRICT SD Nendoroid / 2.15-head chibi proportions: oversized expressive head taking nearly half the total height, soft chubby cheeks, tiny rounded shoulders and compact short limbs (NOT miniature adult anatomy). Show 3 clean figures side-by-side on a light neutral parchment backdrop: (1) standing front-facing idle pose with full outfit, (2) cute seated pose (e.g. crossed legs / relaxed sit matching character vibe), (3) zoomed bust-up portrait showing exact eye color, hair strands, hat/ears, and collar details. Clean cel-shaded linework, zero text."

Check visually: 2.0–2.2 head ratio? Accurate hair/hat/eyes? No uncanny adult torso? Present to user for confirmation before Phase 2.

---

## 2. Body Parts Sheet (`3x2`, pass Concept Sheet as reference)

> "2D game Live2D-style cutout puppet parts sheet on a pure solid flat `#00FF00` neon green background (zero shadows, zero text, zero grid lines), matching the exact art style, colors, and 2.15-head SD chibi proportions of the concept reference. Arrange cleanly in a 3 columns x 2 rows invisible grid with generous empty green gutters:
> Row 1 Col 1: headless upper torso + outfit from collar to hem, with a VERY SHORT minimal neck root tucked into the collar (NO tall exposed mannequin neck — the head sits directly over the collar!). High chibi waistline (~30% down from collar), compact torso (chin-to-hem ≤ 0.7× head height), shoulder width narrower than the face. Zero head, zero arms, zero hands, zero back hair.
> Row 1 Col 2: standing left leg and standing right leg drawn side-by-side with wide gap between them, compact short chibi legs and rounded shoes cleanly separated.
> Row 1 Col 3: left arm and right arm cleanly separated side-by-side — SHORT rounded chibi arms/sleeves (≤ 0.5× head height) slightly tucked with cute rounded hands, NOT long straight downward adult arms.
> Row 2 Col 1: back hair layer only (flowing lower hair silhouette visible behind the torso/head), NO face, NO front bangs.
> Row 2 Col 2: left front side-hair lock (ponytail/curl/twin-tail) and right front side-hair lock separated side-by-side with clear gap.
> Row 2 Col 3: back cape/cloak OR plush tail silhouette alone behind the body (no torso inside)."

*Skip or customize unused cells with `_` in `cut-sheet` (for example characters without a cape/tail).*

---

## 3. Accessories & Seated Body Sheet (`3x2`, pass Concept Sheet)

> "Cutout chibi sprite sheet on a pure solid flat `#00FF00` neon green background (zero text, zero grid lines, zero shadows), matching the exact concept reference scale and line thickness, arranged in 3 columns x 2 rows with generous green margins:
> Row 1 Col 1: character hat or headgear / left+right ears separated clearly side-by-side.
> Row 1 Col 2: seated torso outfit alone (chest to hips sitting posture, VERY SHORT minimal neck root tucked into collar — NO tall exposed neck!, high chibi waist, compact torso, NO head, NO arms, NO separate lower legs below knee). If the character wears a cloak/coat while sitting, integrate it cleanly onto this seated torso silhouette.
> Row 1 Col 3: seated left leg and seated right leg — **STRICT FRONT-FACING VIEW** (narrow vertical knee-down calves + socks + shoes, ~1:2.5 width:height each, NOT wide side-profile thighs; keep combined only if inseparable crossed-leg silhouette!).
> Row 2 Col 1: top ahoge / signature hair ornament / star hair clip alone cleanly isolated.
> Row 2 Col 2: signature floating emblem / side pocket watch / feather accent (or omit if unused).
> Row 2 Col 3: left/right extra side curl or leave clean empty solid `#00FF00`."

---

## 4. Primary Expressions (`4x2`, pass Concept Sheet — CRITICAL HEAD ALIGNMENT)

> "8 chibi HEAD-AND-BANGS ONLY expression plates for a 2D cutout puppet on pure flat `#00FF00` neon green, arranged in a strict 4 columns x 2 rows invisible grid. EVERY head must share the EXACT SAME front-facing angle, SAME jaw width, SAME chin bottom height, SAME hair bangs silhouette, and SAME scale. CRITICAL: Draw ONLY the face + front hair bangs + side ears attached to head silhouette — DO NOT draw any hat, DO NOT draw any top ahoge/hairclip if rigged separately, DO NOT draw any neck, collar, shoulders, or body! Wide green padding around every head, zero text:
> Row 1: (1) bright gentle smile, (2) calm composed neutral gaze, (3) surprised round eyes + small 'o' mouth, (4) shy flustered blush + averted glance.
> Row 2: (1) cute puffed-cheek pout, (2) cheerful wink with happy open smile, (3) serious focused detective/coder gaze, (4) aggrieved misty worried expression."

---

## 5. Extra Expressions (`2x2`, pass cropped `expressions/smile.png` OR Concept Sheet)

> "4 chibi HEAD-AND-BANGS ONLY expression plates on pure flat `#00FF00` neon green in a 2 columns x 2 rows grid, matching the EXACT SAME scale, head tilt (zero tilt), chin contour, front hair silhouette, and headless/neckless framing as the attached face plate reference (NO hat, NO neck, NO shoulders, NO text):
> Top-Left: deadpan half-lidded unimpressed stare (`jitome`).
> Top-Right: confident knowing smirk (`smug`).
> Bottom-Left: excited sparkling starry-eyed awe (`starry`).
> Bottom-Right: sleepy drowsy half-closed eyelids (`drowsy`)."

---

## 6. Full-Body Poses (`2x2`, pass Concept Sheet)

> "4 complete full-body chibi action poses matching the exact character outfit, hair, hat/ears, and 2.15-head SD proportions of the concept reference, on pure flat `#00FF00` neon green (wide empty green margins, zero ground shadows, zero text, zero divider lines), 2 columns x 2 rows:
> Top-Left (`drag`): pinched/picked up gently by the scruff or shoulders dangling slightly with helpless/flustered kicked feet.
> Top-Right (`sleep`): curled up cozy side-lying napping pose on its own tiny pillow/cloak edge with peaceful closed eyes.
> Bottom-Left (`lie_window`): lying tummy-down propped comfortably on elbows peering down over an invisible horizontal ledge (no drawn desk/floor underneath).
> Bottom-Right (`work`): seated upright focused posture looking slightly side-forward reading notes or working intently."

---

## 7. Idle & Work Props (`2x2`, match character era/style)

> "4 cute hand-drawn game UI/puppet prop icons matching [CHARACTER_STYLE] (e.g. celestial gold / Victorian brass) on pure solid `#00FF00` neon green, zero text, zero shadows, NO green tints or green glass, 2x2 grid:
> Top-Left: ornate wrench tool (`wrench`).
> Top-Right: glowing notebook/clipboard + quill/stylus pen (`quill_pad`).
> Bottom-Left: inspecting magnifying glass with clear pale sky-blue crystal lens (`magnifier`).
> Bottom-Right: steaming ceramic teacup on matching saucer (`teacup`)."

---

## 8. Square Character Icon (`1:1`)

> "Cute centered square app icon avatar bust-up portrait of [CHARACTER_NAME] in matching chibi anime art style, filling a softly framed square emblem badge on solid `#00FF00` neon green corners (clean edges, zero text)."

---

## 9. Optional Matching UI Skin (`2x2` Frames + `2x2` Icons + `2x2` Status Badges)

### 9A. UI Frames (`2x2`, IMPORTANT RULES)
> "2D game UI 9-slice panel kit in [THEME_STYLE] (e.g. warm ivory parchment + dark obsidian slate / antique brass Victorian trim) on pure flat `#00FF00` neon green outside the frames ONLY, arranged in 2x2 grid with wide gutters, ZERO sample text, ZERO placeholder icons inside the frames:
> Top-Left (`bubble_frame`): horizontal rounded speech panel with solid OPAQUE interior fill ([INTERIOR_COLOR], e.g. `#F4EDE0` ivory or `#F8F3FF` off-white), crisp thin ornate border, small top-right corner accent inside border bounds, **ABSOLUTELY NO speech bubble tail or pointer sticking out**.
> Top-Right (`hud_frame`): dark horizontal rounded-rectangle telemetry plaque with solid OPAQUE dark interior fill ([HUD_BG_COLOR], e.g. `#161B24` or `#181A2E`), crisp metallic double-hairline filigree border, completely EMPTY interior.
> Bottom-Left (`menu_frame`): vertical or compact rounded square card frame with solid OPAQUE dark interior fill, crisp metallic border, completely EMPTY interior.
> Bottom-Right: themed toggle icon (e.g. antique brass compass/anchor pin) on `#00FF00` green (`icon_stay`)."

### 9B. Quick Menu Icons (`2x2` on `#00FF00`)
> "4 crisp high-contrast 2D game UI button icons in [THEME_STYLE] on pure solid `#00FF00` neon green, zero text, zero background boxes, NO green tints, 2x2 grid:
> Top-Left: stay-in-place anchor / pin icon (`icon_stay`).
> Top-Right: spark / compass portal icon to raise Antigravity window (`icon_agy`).
> Bottom-Left: twin-gauge dial / status card icon (`icon_hud`).
> Bottom-Right: crescent moon / sleepy lantern icon (`icon_sleep`)."

### 9C. HUD Status Micro-Badges (`2x2` on `#00FF00`, optional)
> "3 tiny crisp circular 2D status enamel pins matching [THEME_STYLE] on pure solid `#00FF00` neon green, NO text, NO green paint (use sky-blue, gold-amber, or lavender instead), 2x2 grid:
> Top-Left: active working badge (glowing gear/spark).
> Top-Right: finished checkmark badge (gold/crimson check).
> Bottom-Left: waiting hourglass/pause badge.
> Bottom-Right: leave pure `#00FF00` empty."

---

## 10. Optional Extended Assets (v2/v3 Polish)

### 10A. Extended Expressions (`2x2`, pass `expressions/smile.png`)
> "4 chibi HEAD-AND-BANGS ONLY expression plates on pure flat `#00FF00` neon green in a 2x2 grid, matching the exact scale, zero head tilt, chin contour, and headless/neckless framing of the reference (NO hat, NO neck, NO text):
> Top-Left (`blink`): peaceful closed downward-curved anime eyelids with soft smile.
> Top-Right (`dizzy`): spiral dizzy eyes + wavy open 'o' mouth.
> Bottom-Left (`redhot`): flushed bright rosy face + clenched fiery angry eyes + puffing cheek.
> Bottom-Right (`coaxed`): softened shy teary-happy half-smile looking forgiven."

### 10B. Extended Tool Props (`2x2`)
> "4 cute hand-drawn prop icons matching [CHARACTER_STYLE] on pure flat `#00FF00` neon green, zero text, zero green paint:
> Top-Left (`paintbrush`): ornate glowing digital paintbrush/stylus.
> Top-Right (`terminal`): miniature rounded holographic dark terminal window icon with amber/blue prompt chevron.
> Bottom-Left (`beacon`): floating mini star-bell/signal lantern for subagent delegation.
> Bottom-Right: leave pure `#00FF00` empty."

### 10C. Window-Side Cling & Peek Sheet (`2x2`, pass Concept Sheet)
> "4 chibi window-edge peeking poses on pure flat `#00FF00` neon green in a 2x2 grid (wide gutters, zero text, zero shadows, NO green inside art). Each pose is cropped flush against a perfectly straight vertical invisible window border where the character's two hands grip the edge:
> Top-Left (`side_peek_left`): flat vertical clinging edge on RIGHT, body/head peeking LEFT, shy pout.
> Top-Right (`side_peek_right`): flat vertical clinging edge on LEFT, body/head peeking RIGHT, shy pout.
> Bottom-Left (`side_peek_found_left`): flat vertical clinging edge on RIGHT, startled happy waving peeking LEFT.
> Bottom-Right (`side_peek_found_right`): flat vertical clinging edge on LEFT, startled happy waving peeking RIGHT."

### 10D. Side-Peek Blink Edit (Single-image edits, pass `side_peek_left.png` / `side_peek_right.png`)
> "Edit the attached reference image by changing ONLY the two open eyes into gently closed downward-curved blinking anime eyelids matching her lash style and rosy cheeks. Keep EVERY other detail (hair, hands, outfit, straight flat clinging edge, framing, scale) IDENTICAL on pure flat `#00FF00` neon green."
*After generation, composite ONLY the eyes onto the base sprite using `gemini-chan.exe blend-blink`.*

## 10E. Farewell Pose (`1:1`, pass Concept Sheet)
> "Single full-body chibi farewell pose of [CHARACTER_NAME] smiling warmly and waving goodbye with one hand raised, matching exact concept proportions and outfit, on pure flat `#00FF00` neon green (zero text, zero shadows, NO green inside art)."

---

## 11. Outfit Variant Body Parts (Silhouette-Locked Reference Editing)

When adding `[[outfits]]` skins that share a pack's base skeleton (`rig.toml`), **DO NOT** generate body parts from scratch (models will drift in waist height, neck length, sleeve thickness, tail curvature, and seated-leg perspective). Instead:
1. Build a **base-parts template collage** on pure `#00FF00` green (`torso_outfit`, `sit_body`, `arm_left`, `sit_leg_left` in a 2×2 grid, plus a separate single `tail` template) directly from the base pack's PNGs.
2. Pass **both** the template collage AND the outfit's approved concept art to `image-generator`, instructing a **direct silhouette-locked outfit reskin**:
   - Keep the exact collar height (minimal neck stub), high chibi waistline (~30% from collar), skirt spread, slim sleeve angle/length, and **narrow front-facing** `sit_leg_left` (~1:2.5 width:height).
   - Keep `tail` as a slender horizontal S-curve matching the base tail's width:height (~2.15:1) and fur thickness (never a tall thick J/U-hook).
3. Normalize outfits by **internal keypoints & area** (not blind bounding-box height/width locking):
   - Verify torso collar-to-waist ratio matches base.
   - Normalize `tail` by opaque pixel area so rendered tail mass stays within ±15% of base.
   - Check assembled standing & sitting previews with `head ≥ 48%` of total height, `chin→shoulder ≤ 0.10 H`, `arm ≤ 0.55 H`, and run `validate-pack`.
