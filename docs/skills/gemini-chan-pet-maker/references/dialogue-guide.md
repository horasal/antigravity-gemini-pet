# Character Dialogue Corpus Guide (`dialogue/*.toml`)

The engine compiles every dialogue corpus into a validated Context-Free Grammar (CFG) AST at load time (`gemini-chan.exe validate-pack` catches any syntax error or dangling `#symbol#` reference).

## 1. File Structure

```toml
[[rules]]
id = "unique_rule_id"
topic = "working"              # Controls recent-topic cooldown decay
priority = 10                  # Base score; specificity (+10 per predicate) wins ties
urgency = 5
cooldown_secs = 12.0           # Set 0.0 for instant settings/user responses
weight = 1.0
entry = "entry_working"        # Root grammar symbol under [grammar]
expression = "serious"         # One of the 12 rig expressions
bypass_budget = false          # Set true for user/settings/error responses
predicates = [
  { key = "event_kind", op = "eq", value = "PreToolUse" },
]

[grammar]
entry_working = [
  "[mood=focus]#time_adverb##opener_focus##vp_work_${lang}##closer_focus#",
]
```

Supported `op` values in `predicates`: `"eq"`, `"neq"`, `"gte"`, `"lte"`, `"contains"`, `"exists"`, `"in"` (list of strings).

## 2. CFG Syntax Rules & Static Validation Guarantees
- `#symbol#`: expand grammar rule or transient symbol.
- `#prefix_${var}#`: parameterized lookup using scoped/bag variable (`lang`, `mood`, etc.). Note: the static validator requires **at least one** defined symbol starting with `prefix_` in `[grammar]`.
- `[var=#sym#]` or `[var=lit]`: push scoped variable for the rest of the current choice expansion (great for `[mood=#pick_mood#]` so opener/body/closer share one coherent mood!).
- Escape literals when needed: `##`, `$$`, `\[`.
- Anti-echo weighted choice form:
  ```toml
  { text = "盯着进度仪中……", weight = 1.2, tags = ["t:watch"], requires_tags = [], forbids_tags = ["t:watch"] }
  ```
- **No raw Markdown backticks** (`` ` ``) — wrap commands or filenames in `「」`.
- **Keep lines punchy** (roughly 12–48 Chinese characters so speech bubbles read comfortably at a glance).

## 3. Runtime `FactBag` Keys & Built-in Transient Symbols

### Available `predicates` keys:
- **Scalars**: `event_kind`, `lang_stack` (`rust`, `typescript`, `python`, `go`, `unknown`), `last_tool`, `last_command`, `recent_error`, `last_file`, `posture` (`grounded`, `perched_window`, `corner_rest`, `dragged`), `activity` (`idle`, `working`, `happy`, `error_shock`, `sleeping`, `strolling`, `playing`), `is_perched` (`"true"`/`"false"`), `is_late_night` (`"true"`/`"false"`), `has_error` (`"true"`/`"false"`), `hud_hidden` (`"true"`/`"false"`), `has_telemetry` (`"true"`/`"false"`), `model_short`, `project_name`, `thinking_effort`, `session_title`, `active_step`, `step_progress`, `focus_summary`, `tool_summary`.
- **Numbers**: `error_streak`, `step_done`, `step_total`, `delta_k`, `ctx_pct` (`0..100`), `cache_hit_pct` (`0..100`), `total_k`, `quota_pct` (`0..100`), `quota_weekly_pct` (`0..100`), `hour` (`0..23`), `idle_secs`, `headpat_combo`.

### Built-in Transient `#symbols#` (always valid to reference in `[grammar]`):
`#file_name#`, `#file_mention#`, `#cmd_short#`, `#err_count#`, `#lang_label#`, `#time_adverb#`, `#ctx_num#`, `#cache_num#`, `#quota_num#`, `#pat_combo#`, `#model_label#`, `#project_name#`, `#project_clause#`, `#ctx_k#`, `#quota_reset_str#`, `#reset_clause#`, `#weekly_clause#`, `#quota_clause#`, `#session_title#`, `#active_step#`, `#step_progress#`, `#focus_text#`, `#tool_summary#`.

## 4. Complete Event Checklist (35 `event_kind` Values)

### Lifecycle, Telemetry & Idle (`cooldown_secs = 6..35`, layered multi-rule diversity)
- `SessionStart` (`bypass_budget = true`)
- `PreToolUse` / `PreInvocation` (`op = "in", value = ["PreToolUse", "PreInvocation"]`)
- `PostToolUse` (handle `has_error = "true"` + `error_streak >= 3` + `lang_stack = "rust"`, etc.)
- `Stop`, `AgyTurnDone`
- `SessionSwitched`, `WaitingUserInput`, `StepError`, `PlanToExec`, `PlanToReview`
- `StepProgress`, `FocusUpdated`, `ToolActivity`, `QuotaRefreshed`
- `IdleTick`, `Sleep`, `Wake`

### User & Window Interactions (`bypass_budget = true`, short cooldown `0..6s`)
- `UserClick` (optionally add a rule with `hud_hidden = "true"` & `has_telemetry = "true"` so clicking reports telemetry cleanly when HUD is tucked away!)
- `UserHeadpat` (optionally add combo rule `headpat_combo >= 4`)
- `UserDrag`, `PerchLand`, `WindowDrop`, `WindowShake`, `TailPoke`

### Settings Feedback Events (ALL 11, set `bypass_budget = true, cooldown_secs = 0.0`)
- `StayPutOn`, `StayPutOff`
- `FocusAgyOk`, `FocusAgyMissing`
- `AlwaysOnTopOn`, `AlwaysOnTopOff`
- `PerchOn`, `PerchOff`
- `FollowActiveOn`, `FollowActiveOff`
- `DialogueReloaded`
