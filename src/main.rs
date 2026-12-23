#![cfg_attr(all(not(test), target_os = "windows"), windows_subsystem = "windows")]

mod config;
mod daemon;
mod dialogue;
mod hook;
mod i18n;
mod ipc;
mod pack_source;
mod platform;
mod puppet;
mod render;
mod rig_schema;
mod state;
mod telemetry;
mod tools;

use clap::{Parser, Subcommand};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Parser, Debug)]
#[command(name = "gemini-chan", version, about = "Antigravity Chibi Desktop Pet")]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Forward an Antigravity lifecycle hook JSON payload from stdin to the running daemon
    Hook,
    /// Run the transparent desktop pet daemon
    Daemon,
    /// Slice an AI-generated neon-green (#00FF00) sprite sheet into transparent pack PNGs
    CutSheet {
        /// Path to the raw sprite sheet image (PNG/JPEG)
        #[arg(long)]
        input: PathBuf,
        /// Target pack output directory
        #[arg(long)]
        out_dir: PathBuf,
        /// Sheet grid layout, e.g. 2x2, 3x2, 4x2, 1x1
        #[arg(long, default_value = "2x2")]
        grid: String,
        /// Comma-separated cell names (row-major); use '_' to skip or 'a+b' to split pairs
        #[arg(long, value_delimiter = ',')]
        names: Vec<String>,
        /// Optional maximum side length in pixels when cropping
        #[arg(long)]
        max_dim: Option<u32>,
        /// Transparent pixel padding around each cropped sprite
        #[arg(long, default_value_t = 4)]
        pad: u32,
        /// Lock dimensions and center chin baseline of all saved cells to cell 0
        #[arg(long)]
        align_chin_self: bool,
        /// Align all saved cells to match the canvas size and chin baseline of a reference sprite
        #[arg(long)]
        align_chin_to: Option<PathBuf>,
        /// Synthesize a matching 96x34 effort badge PNG from the 'hud_frame' cell
        #[arg(long)]
        out_plaque: Option<PathBuf>,
    },
    /// Composite only the closed-eye blink region from an edited sprite onto a pixel-identical base PNG
    BlendBlink {
        /// Base open-eye sprite PNG (exact dimensions and alpha preserved)
        #[arg(long)]
        base: PathBuf,
        /// Edited closed-eye sprite image (PNG/JPEG, optional #00FF00 background)
        #[arg(long)]
        edited: PathBuf,
        /// Output blended blink sprite PNG
        #[arg(long)]
        out: PathBuf,
        /// Normalized left edge of eye blend box (0.0..1.0)
        #[arg(long, default_value_t = 0.15)]
        x_min: f32,
        /// Normalized right edge of eye blend box (0.0..1.0)
        #[arg(long, default_value_t = 0.85)]
        x_max: f32,
        /// Normalized top edge of eye blend box (0.0..1.0)
        #[arg(long, default_value_t = 0.28)]
        y_min: f32,
        /// Normalized bottom edge of eye blend box (0.0..1.0)
        #[arg(long, default_value_t = 0.50)]
        y_max: f32,
    },
    /// Render an assembled multi-posture preview sheet (preview_assembled.png) for a pack directory
    RenderPreview {
        /// Path to the unpacked character pack directory
        dir: PathBuf,
        /// Optional output image path (defaults to <dir>/preview_assembled.png)
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Validate a character pack directory or .zip archive (manifest, rig, chin alignment, UI, dialogue)
    ValidatePack {
        /// Path to a character pack directory or .zip file
        path: PathBuf,
    },
    /// Install the Antigravity plugin bundle into ~/.gemini/config/plugins/gemini-chan
    InstallPlugin,
    /// Package a character pack directory into a single distributable .zip archive
    PackZip {
        /// Path to the unpacked character pack directory
        dir: PathBuf,
        /// Output .zip path (defaults to <dir>.zip)
        #[arg(long)]
        out: Option<PathBuf>,
    },
}

fn run_hook_client() {
    let _ = std::panic::catch_unwind(|| {
        let mut input = String::new();
        let _ = std::io::stdin().read_to_string(&mut input);
        let trimmed = input.trim();
        if !trimmed.is_empty() {
            if let Ok(payload) = hook::HookPayload::parse_json(trimmed) {
                let outcome = ipc::client::send_hook_event(&payload)
                    .unwrap_or(ipc::client::SendOutcome::Busy);
                if outcome == ipc::client::SendOutcome::NotListening {
                    let cfg = config::AppConfig::load_or_default();
                    if cfg.autostart_daemon_on_hook {
                        spawn_detached_daemon();
                        // Retry briefly (<=1.2s, well within the 2s hook timeout) so the first event isn't dropped.
                        for _ in 0..20 {
                            std::thread::sleep(std::time::Duration::from_millis(60));
                            if matches!(
                                ipc::client::send_hook_event(&payload),
                                Ok(ipc::client::SendOutcome::Delivered)
                            ) {
                                break;
                            }
                        }
                    }
                }
            }
        }
    });
    let mut out = std::io::stdout();
    let _ = std::io::Write::write_all(&mut out, b"{}\n");
    let _ = std::io::Write::flush(&mut out);
}

#[cfg(all(not(test), target_os = "windows"))]
fn maybe_attach_parent_console() {
    use windows::Win32::Storage::FileSystem::{FILE_TYPE_UNKNOWN, GetFileType};
    use windows::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, GetStdHandle, STD_OUTPUT_HANDLE,
    };
    let Some(arg1) = std::env::args_os().nth(1) else {
        return;
    };
    if arg1 == "daemon" || arg1 == "hook" {
        return;
    }
    unsafe {
        if let Ok(h) = GetStdHandle(STD_OUTPUT_HANDLE) {
            if GetFileType(h) == FILE_TYPE_UNKNOWN {
                let _ = AttachConsole(ATTACH_PARENT_PROCESS);
            }
        }
    }
}

#[cfg(not(all(not(test), target_os = "windows")))]
fn maybe_attach_parent_console() {}

fn spawn_detached_daemon() {
    if let Ok(exe) = std::env::current_exe() {
        let mut cmd = std::process::Command::new(exe);
        cmd.arg("daemon")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            const DETACHED_PROCESS: u32 = 0x0000_0008;
            cmd.creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS);
        }
        let _ = cmd.spawn();
    }
}

fn paths_refer_same(a: &Path, b: &Path) -> bool {
    let na = fs::canonicalize(a).unwrap_or_else(|_| a.to_path_buf());
    let nb = fs::canonicalize(b).unwrap_or_else(|_| b.to_path_buf());
    if na == nb {
        return true;
    }
    #[cfg(windows)]
    {
        return na.to_string_lossy().eq_ignore_ascii_case(&nb.to_string_lossy());
    }
    #[cfg(not(windows))]
    false
}

fn copy_file_atomic(src: &Path, dst: &Path) -> Result<(), String> {
    if paths_refer_same(src, dst) {
        return Ok(());
    }
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
    }
    let mut tmp_os = dst.as_os_str().to_os_string();
    tmp_os.push(".tmp");
    let tmp_path = PathBuf::from(tmp_os);
    if let Err(e) = fs::copy(src, &tmp_path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("copy {} -> {}: {e}", src.display(), dst.display()));
    }
    if let Err(e) = fs::rename(&tmp_path, dst) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("finalize {}: {e}", dst.display()));
    }
    Ok(())
}

fn merge_hooks_json(src: &Path, dst: &Path) -> Result<(), String> {
    if paths_refer_same(src, dst) {
        return Ok(());
    }
    if !dst.exists() {
        return copy_file_atomic(src, dst);
    }
    let Ok(existing_raw) = fs::read_to_string(dst) else {
        tracing::warn!("Could not read existing {} as UTF-8; preserving it untouched", dst.display());
        return Ok(());
    };
    let Ok(mut merged_val) = serde_json::from_str::<serde_json::Value>(&existing_raw) else {
        return Ok(()); // preserve user-edited non-JSON/custom file rather than clobbering
    };
    let src_raw = fs::read_to_string(src).map_err(|e| format!("read {}: {e}", src.display()))?;
    let new_val: serde_json::Value =
        serde_json::from_str(&src_raw).map_err(|e| format!("parse {}: {e}", src.display()))?;

    // Merge bundled defaults INTO existing_val so all user-added hook groups and custom fields survive.
    if let (Some(dst_obj), Some(src_obj)) = (merged_val.as_object_mut(), new_val.as_object()) {
        for (k, src_v) in src_obj {
            match dst_obj.get_mut(k) {
                None => {
                    dst_obj.insert(k.clone(), src_v.clone());
                }
                Some(dst_v) => {
                    if let (Some(dst_entry), Some(src_entry)) =
                        (dst_v.as_object_mut(), src_v.as_object())
                    {
                        for (ek, ev) in src_entry {
                            if ek == "enabled" {
                                // Preserve user's enabled toggle if already configured.
                                dst_entry.entry(ek.clone()).or_insert_with(|| ev.clone());
                            } else {
                                // Keep user-customized fields (timeouts, extra matchers, custom hooks) intact.
                                dst_entry.entry(ek.clone()).or_insert_with(|| ev.clone());
                            }
                        }
                    }
                }
            }
        }
    }
    let rendered = serde_json::to_string_pretty(&merged_val)
        .map_err(|e| format!("serialize hooks.json: {e}"))?;
    let mut tmp_os = dst.as_os_str().to_os_string();
    tmp_os.push(".tmp");
    let tmp_path = PathBuf::from(tmp_os);
    if let Err(e) = fs::write(&tmp_path, rendered) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("write {}: {e}", tmp_path.display()));
    }
    if let Err(e) = fs::rename(&tmp_path, dst) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("finalize {}: {e}", dst.display()));
    }
    Ok(())
}

fn default_pack_zip_out(dir: &Path) -> PathBuf {
    let resolved = if dir.as_os_str() == "." || dir.file_name().is_none() {
        fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf())
    } else {
        dir.to_path_buf()
    };
    let name = resolved
        .file_name()
        .map(|n| format!("{}.zip", n.to_string_lossy()))
        .unwrap_or_else(|| "pack.zip".to_string());
    resolved
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.join(&name))
        .unwrap_or_else(|| PathBuf::from(name))
}

fn run_install_plugin() -> Result<PathBuf, String> {
    let home = dirs::home_dir().ok_or("Could not resolve home directory")?;
    let install_dir = home
        .join(".gemini")
        .join("config")
        .join("plugins")
        .join("gemini-chan");

    let src_plugin = config::resolve_resource_path(Path::new("plugin"));
    if !src_plugin.exists() {
        return Err(format!("Plugin source folder not found at {}", src_plugin.display()));
    }
    let exe_src = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    if !src_plugin.join("plugin.json").is_file() {
        return Err(format!("Missing required plugin manifest at {}", src_plugin.join("plugin.json").display()));
    }

    let bin_dir = install_dir.join("bin");
    let plugin_assets_dir = install_dir.join("assets");
    let bin_assets_dir = bin_dir.join("assets");
    for d in [&install_dir, &bin_dir, &plugin_assets_dir, &bin_assets_dir] {
        fs::create_dir_all(d).map_err(|e| format!("create dir {}: {e}", d.display()))?;
    }

    let exe_name = exe_src
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("gemini-chan.exe");
    // Copy executable first (atomically) before updating manifests/assets.
    copy_file_atomic(&exe_src, &bin_dir.join(exe_name))?;

    for file in ["plugin.json", "README.md"] {
        let from = src_plugin.join(file);
        if from.exists() {
            copy_file_atomic(&from, &install_dir.join(file))?;
        }
    }
    let hooks_src = src_plugin.join("hooks.json");
    if hooks_src.exists() {
        merge_hooks_json(&hooks_src, &install_dir.join("hooks.json"))?;
    }
    let logo_src = src_plugin.join("assets").join("logo.png");
    if logo_src.exists() {
        copy_file_atomic(&logo_src, &plugin_assets_dir.join("logo.png"))?;
    }

    // Additive staged update: never wipe user-added packs, fonts, or dialogue files.
    let packs_src = config::resolve_resource_path(Path::new("assets/packs"));
    let packs_dst = bin_assets_dir.join("packs");
    if packs_src.exists() && !paths_refer_same(&packs_src, &packs_dst) {
        fs::create_dir_all(&packs_dst)
            .map_err(|e| format!("mkdir {}: {e}", packs_dst.display()))?;
        let mut zipped_stems = std::collections::HashSet::new();
        for entry in fs::read_dir(&packs_src)
            .map_err(|e| format!("read_dir {}: {e}", packs_src.display()))?
        {
            let entry = entry.map_err(|e| format!("dir entry: {e}"))?;
            let path = entry.path();
            if path.is_file()
                && path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
            {
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                    zipped_stems.insert(stem.to_ascii_lowercase());
                }
                copy_file_atomic(&path, &packs_dst.join(entry.file_name()))?;
            }
        }
        for entry in fs::read_dir(&packs_src)
            .map_err(|e| format!("read_dir {}: {e}", packs_src.display()))?
        {
            let entry = entry.map_err(|e| format!("dir entry: {e}"))?;
            let path = entry.path();
            if path.is_dir() {
                let dir_name = entry.file_name();
                if !zipped_stems.contains(&dir_name.to_string_lossy().to_ascii_lowercase()) {
                    copy_dir_recursive(&path, &packs_dst.join(&dir_name))?;
                }
            }
        }
    }

    for sub in ["fonts", "dialogue"] {
        let src = config::resolve_resource_path(&Path::new("assets").join(sub));
        let dst = bin_assets_dir.join(sub);
        if src.exists() && !paths_refer_same(&src, &dst) {
            copy_dir_recursive(&src, &dst)?;
        }
    }

    Ok(install_dir)
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(), String> {
    if paths_refer_same(src, dst) {
        return Ok(());
    }
    fs::create_dir_all(dst).map_err(|e| format!("mkdir {}: {e}", dst.display()))?;
    for entry in fs::read_dir(src).map_err(|e| format!("read_dir {}: {e}", src.display()))? {
        let entry = entry.map_err(|e| format!("dir entry: {e}"))?;
        let ty = entry.file_type().map_err(|e| format!("file_type: {e}"))?;
        let target = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &target)?;
        } else if ty.is_file() {
            copy_file_atomic(&entry.path(), &target)?;
        }
    }
    Ok(())
}

fn main() {
    maybe_attach_parent_console();
    let cli = Cli::parse();
    match cli.command {
        Some(Command::Hook) => run_hook_client(),
        Some(Command::Daemon) | None => {
            tracing_subscriber::fmt()
                .with_env_filter(
                    tracing_subscriber::EnvFilter::try_from_default_env()
                        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info,fontdb=error")),
                )
                .init();
            if let Err(err) = daemon::run_daemon() {
                tracing::error!("daemon exited with error: {err}");
                std::process::exit(1);
            }
        }
        Some(Command::CutSheet {
            input,
            out_dir,
            grid,
            names,
            max_dim,
            pad,
            align_chin_self,
            align_chin_to,
            out_plaque,
        }) => {
            let opts = tools::pack_sdk::CutSheetOptions {
                input,
                out_dir,
                grid,
                names,
                max_dim,
                pad,
                align_chin_self,
                align_chin_to,
                out_plaque,
            };
            match tools::pack_sdk::run_cut_sheet(&opts) {
                Ok(saved) => {
                    for (rel, w, h) in &saved {
                        println!("  {rel}: {w}x{h}");
                    }
                    println!("Cut {} sprites cleanly.", saved.len());
                }
                Err(err) => {
                    eprintln!("cut-sheet failed: {err}");
                    std::process::exit(1);
                }
            }
        }
        Some(Command::BlendBlink {
            base,
            edited,
            out,
            x_min,
            x_max,
            y_min,
            y_max,
        }) => match tools::pack_sdk::run_blend_blink(&base, &edited, &out, x_min, x_max, y_min, y_max)
        {
            Ok(summary) => println!("{summary}"),
            Err(err) => {
                eprintln!("blend-blink failed: {err}");
                std::process::exit(1);
            }
        },
        Some(Command::RenderPreview { dir, out }) => {
            match tools::pack_sdk::run_render_preview(&dir, out.as_deref()) {
                Ok(out_path) => println!("Rendered preview to {}", out_path.display()),
                Err(err) => {
                    eprintln!("render-preview failed: {err}");
                    std::process::exit(1);
                }
            }
        }
        Some(Command::ValidatePack { path }) => {
            match tools::pack_sdk::run_validate_pack(&path) {
                Ok(summary) => println!("{summary}"),
                Err(err) => {
                    eprintln!("{err}");
                    std::process::exit(1);
                }
            }
        }
        Some(Command::InstallPlugin) => match run_install_plugin() {
            Ok(dir) => {
                println!("Installed gemini-chan Antigravity plugin to {}", dir.display());
            }
            Err(err) => {
                eprintln!("install-plugin failed: {err}");
                std::process::exit(1);
            }
        },
        Some(Command::PackZip { dir, out }) => {
            let out_zip = out.unwrap_or_else(|| default_pack_zip_out(&dir));
            match pack_source::write_dir_to_zip(&dir, &out_zip) {
                Ok(n) => {
                    println!("Packed {n} files into {}", out_zip.display());
                }
                Err(err) => {
                    eprintln!("pack-zip failed: {err}");
                    std::process::exit(1);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::Value;
    use std::collections::HashSet;
    use std::fs;
    use std::path::PathBuf;

    #[test]
    fn validates_plugin_and_hooks_json_against_antigravity_schema() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("plugin");
        let plugin_raw = fs::read_to_string(root.join("plugin.json")).unwrap();
        let plugin_val: Value = serde_json::from_str(&plugin_raw).unwrap();
        let obj = plugin_val.as_object().expect("plugin.json object");
        let allowed: HashSet<&str> = [
            "name",
            "description",
            "logo",
            "suggestedPrompts",
            "displayName",
            "version",
            "author",
            "homepage",
            "repository",
            "disabled",
        ]
        .into_iter()
        .collect();
        for key in obj.keys() {
            assert!(
                allowed.contains(key.as_str()),
                "Unexpected top-level key in plugin.json: {key}"
            );
        }
        assert_eq!(obj.get("name").and_then(|v| v.as_str()), Some("gemini-chan"));

        let hooks_raw = fs::read_to_string(root.join("hooks.json")).unwrap();
        let hooks_val: Value = serde_json::from_str(&hooks_raw).unwrap();
        let hooks_obj = hooks_val
            .get("gemini-chan-pet")
            .and_then(|v| v.as_object())
            .expect("gemini-chan-pet hook object");

        // Disabled by default on Windows because Antigravity runs command hooks via `cmd /c`,
        // which flashes a console window; live telemetry is streamed zero-subprocess via transcript.jsonl.
        assert_eq!(
            hooks_obj.get("enabled"),
            Some(&Value::Bool(false)),
            "gemini-chan-pet command hooks should default to enabled=false to avoid Windows cmd.exe flash"
        );

        for flat_ev in ["SessionStart", "PreInvocation", "PostInvocation", "Stop"] {
            let arr = hooks_obj
                .get(flat_ev)
                .and_then(|v| v.as_array())
                .unwrap_or_else(|| panic!("missing flat event {flat_ev}"));
            assert!(!arr.is_empty());
            assert!(arr[0].get("command").is_some());
        }

        assert!(
            hooks_obj.get("PreToolUse").is_none(),
            "PreToolUse gating hook must not be registered by default"
        );
        for grouped_ev in ["PostToolUse"] {
            let arr = hooks_obj
                .get(grouped_ev)
                .and_then(|v| v.as_array())
                .unwrap_or_else(|| panic!("missing grouped event {grouped_ev}"));
            assert!(!arr.is_empty());
            assert!(arr[0].get("matcher").is_some());
            assert!(arr[0].get("hooks").and_then(|h| h.as_array()).is_some());
        }
    }

    #[test]
    fn merge_hooks_json_preserves_user_groups_custom_fields_and_non_utf8() {
        let dir = std::env::temp_dir().join(format!(
            "gemini_chan_hooks_merge_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let src = dir.join("src_hooks.json");
        let dst = dir.join("dst_hooks.json");
        fs::write(
            &src,
            r#"{"gemini-chan-pet":{"enabled":false,"Stop":[{"command":"bundled-stop"}]}}"#,
        )
        .unwrap();
        fs::write(
            &dst,
            r#"{"user-custom-group":{"enabled":true},"gemini-chan-pet":{"enabled":true,"timeout":9,"PreToolUse":[{"command":"mine"}]}}"#,
        )
        .unwrap();
        crate::merge_hooks_json(&src, &dst).unwrap();
        let merged: Value = serde_json::from_str(&fs::read_to_string(&dst).unwrap()).unwrap();
        assert_eq!(merged["user-custom-group"]["enabled"], Value::Bool(true));
        assert_eq!(merged["gemini-chan-pet"]["enabled"], Value::Bool(true));
        assert_eq!(merged["gemini-chan-pet"]["timeout"], Value::from(9));
        assert!(merged["gemini-chan-pet"]["PreToolUse"].is_array());
        assert!(merged["gemini-chan-pet"]["Stop"].is_array());

        // Non-UTF-8 file must be preserved untouched
        let raw_bad = vec![0xFFu8, 0xFE, 0x41, 0x00];
        fs::write(&dst, &raw_bad).unwrap();
        crate::merge_hooks_json(&src, &dst).unwrap();
        assert_eq!(fs::read(&dst).unwrap(), raw_bad);

        let _ = fs::remove_dir_all(&dir);
    }
}
