# gemini-chan (Hakimi) — Antigravity Desktop Pet

[简体中文](README.md) | **English**

An ultra-lightweight Windows desktop companion crafted for **Antigravity**. She perches right on the top edge of your active editor or browser window, watches your live context, prompt cache, and quota gauges, and reacts with lively expressions, idle animations, and character-voiced quips as you work.

Ships out of the box with two complete `.zip` character packs (including matching HUD skins and dedicated dialogue voices):
- **gemini-chan (Hakimi)**: Playful cosmic heterochromatic catgirl with a deep starry-violet UI theme.
- **Wuning (*Silver Palace*)**: Composed Victorian private detective with an aged-parchment and brass-instrument theme.

---

## Preview

<p align="center">
  <img src="docs/demo.gif" alt="gemini-chan live desktop pet demo" width="75%" /><br/>
  <sub><b>Live Motion Preview</b>: Cutout breathing/spring physics, interactive dragging, and live dual-ring HUD</sub>
</p>

<p align="center">
  <img src="docs/title.png" alt="gemini-chan poses and dual-ring HUD showcase" width="90%" /><br/>
  <sub><b>Expressions & Poses</b>: Greetings, magnifier code inspection, idle companionship, and cozy corner naps</sub>
</p>

<p align="center">
  <img src="docs/screenshot1.png" alt="Real-time Antigravity task step reactions and dual rings" width="90%" /><br/>
  <sub><b>Real-Time Antigravity Sync</b>: Tracks active step progress, context load, and 5h/weekly quota with in-character bubbles</sub>
</p>

---

## Features

- **Playful Desktop Interactions**:
  - Drag onto any non-fullscreen window **top edge** to perch (leg swings or cozy lounging), or onto a **left/right side edge** to cling and peek (pinned-edge soft-body sway, natural blinking, cursor-near surprise reaction, plus autonomous perched sprint edge-bonk recoil).
  - Left-click by zone (head pat/coax, tail poke, body poke escalation), double-click for a cheerful greeting, rub her head for floating hearts, shake her perched window to startle her, or wave goodbye on exit with a fade-out animation.
- **Live Antigravity Status HUD**:
  - Displays active model name, thinking effort tier (`XHigh`, `High`, etc.), prompt context & cache hit ratio, plus 5h reset countdown and weekly quota remaining.
  - Supports **Always Show / Reveal on Hover / Hidden** modes with smooth GPU alpha fade (card and SDF rings together), and automatically shifts HUD, quick menu, and speech bubbles outside perched windows during side-peek.
  - Borders, color palettes, quick-menu icons, and status badges swap automatically with every character pack.
- **Zero-Token Pure-Speech Dialogue & Micro-Gestures**:
  - 100% local, zero-latency quip generation tailored to your active project, tool activity, error streaks, and remaining quota — pure spoken character voice without parenthetical stage directions.
  - Mood and event metadata automatically trigger matching micro-gestures (ear flick when sassy/deadpan, tail swish when playful, light hop for alerts, soft nod when cozy), paired with pre-measured typewriter bubbles and hover-pause reading.
- **Single-File `.zip` Character Packs, Quiet Mode & Bilingual UI (`Auto / 中文 / English`)**:
  - Drop any `.zip` character pack into `assets/packs/` and swap instantly from the tray menu (`gemini-chibi` includes 16 expressions, 12 poses including side-peek/blink/farewell, and 7 tool props).
  - Toggle **Quiet Mode (Mute Bubbles)** directly from the tray for distraction-free meetings or reading while keeping the pet and hover HUD active. UI labels, tray controls, HUD statuses, and character voices switch seamlessly between Chinese and English.

---

## Download & Quick Start

### 1. Download & Run (Windows 10 / 11)

1. Head to **[Releases](https://github.com/horasal/antigravity-gemini-pet/releases)** and download **`gemini-chan-windows-x86_64.zip`**.
2. Extract the archive cleanly into any local folder (keep `gemini-chan.exe` alongside the `assets/` folder).
3. Double-click **`gemini-chan.exe`** to launch the pet and her system tray icon.

### 2. Quick Controls

| Action | Effect |
| --- | --- |
| **Left-click pet** | Zone-based feedback: head pat/coax, tail poke, or body poke escalation |
| **Double-click pet** | Cheerful greeting on non-tail zones (undoes first-click body poke anger) |
| **Right-click pet** | Toggle the 2×3 quick menu: **Stay Put / Roam**, **Open AGY**, **HUD Mode (On/Hover/Off)**, **Sleep / Wake**, **Say Hi**, **Say Bye** |
| **Drag & release on window edge** | Snap to a **top edge** to perch or a **left/right side edge** to cling and peek |
| **Rub across her head** | Trigger affectionate headpat reactions, shy expressions, and heart particles |
| **Right-click tray icon** | Switch `.zip` packs, choose **Status HUD** (`Always Show / Reveal on Hover / Hidden`), toggle **Quiet Mode (Mute Bubbles)**, **中文 / English**, Always-on-Top, Perching, Follow Active Window, Reload Dialogue, or Quit |

### 3. Adding More Character Packs

1. Grab any standalone `<pack>.zip` archive from **[Releases](https://github.com/horasal/antigravity-gemini-pet/releases)** or the community.
2. Drop it straight into `assets/packs/` next to `gemini-chan.exe`.
3. Right-click the tray icon -> **Character Pack** to activate immediately.

### 4. Optional: Register in Antigravity Local Plugins Folder

If you want the pet bundled neatly inside `%USERPROFILE%\.gemini\config\plugins\gemini-chan`, run:

```powershell
.\gemini-chan.exe install-plugin
```

---

## Safety & Antigravity ToS Compliance

This project is built strictly within Antigravity's safe client boundaries:

- **Read-only local telemetry + official CLI**: Session context, model name, and task progress come strictly from read-only observation of local session logs; quota metrics invoke the official logged-in `agy usage --json` CLI at gentle throttled intervals (gracefully omitted if `agy` is unavailable).
- **Zero cloud tokens spent**: All dialogue synthesis, HUD rendering, and character physics run purely locally — no extra LLM calls, no hidden prompt injection.
- **Zero credential scraping or network traffic**: Never reads cookies, tokens, or auth databases; never patches or intercepts client traffic; makes zero outbound network connections on its own.
- **No flashing console windows on Windows**: Command hooks default to disabled so tool calls never flicker `cmd.exe`.

> Note: Bundled fan-art character packs are free, non-commercial personal desktop customizations and carry no official affiliation.

---

## Create Your Own Desktop Pet with Antigravity

No coding or manual sprite alignment required — an official **Antigravity Skill** is included in this repository. Simply give Antigravity a reference image (or describe any character) and let it drive **Nano Banana** end-to-end:

1. Copy [`docs/skills/gemini-chan-pet-maker`](docs/skills/gemini-chan-pet-maker/SKILL.md) into `%USERPROFILE%\.gemini\config\skills\gemini-chan-pet-maker` (global) or `.agents\skills\gemini-chan-pet-maker` (workspace). *(Also included in release zips under `skills/`.)*
2. Start a chat in Antigravity with your reference artwork and ask it to craft a new desktop pet character pack.
3. Approve the SD chibi concept sheet, then let Antigravity batch-generate parts, 12+4 chin-aligned expressions, full/side-peek/blink/farewell poses (`blend-blink`), props, themed UI frames, pure-speech character dialogue, validate, and export `<your-pack>.zip`.
4. Drop the finished `.zip` into `assets/packs/` and switch packs from the tray!

---

## License & Credits

- Code licensed under the **[MIT License](LICENSE)**.
- Bundled **Maple Mono CN** font licensed under **SIL Open Font License 1.1** ([assets/fonts/LICENSE.txt](assets/fonts/LICENSE.txt)).
- Originally inspired by [OrangeOrcaDraws/gemini-chan-antigravity-pet](https://github.com/OrangeOrcaDraws/gemini-chan-antigravity-pet).
