mod video;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use clap::{CommandFactory, Parser, ValueEnum};
use serde::Serialize;
use tiny_skia::Pixmap;
use topo_core::camera::FitCameraOptions;
use topo_core::cognitive::CognitiveLoadReport;
use topo_core::engine::{DiagramEngine, ExportPngOptions, ExportSceneOptions, LoadOptions};
use topo_core::fonts::FontRegistry;
use topo_core::pdf::build_pdf_bytes;
use topo_core::render::{RenderCache, encode_jpeg, render_scene};
use topo_core::themes::ThemeId;

use crate::video::{EncoderKind, ResolvedStage, VideoConfig, count_ortho_bends, load_stages_file, render_mp4};

#[derive(Debug, Clone, Copy, ValueEnum)]
enum EncoderArg {
    Auto,
    X264,
    Videotoolbox,
}

impl From<EncoderArg> for EncoderKind {
    fn from(arg: EncoderArg) -> Self {
        match arg {
            EncoderArg::Auto => EncoderKind::Auto,
            EncoderArg::X264 => EncoderKind::X264,
            EncoderArg::Videotoolbox => EncoderKind::Videotoolbox,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum, PartialEq, Eq)]
enum DetailArg {
    Full,
    Macro,
}

const AFTER_HELP: &str = "\
EXAMPLES:
  # Vector SVG, auto-bounds PNG (2x), and PDF (3x)
  bebou-diagrams arch.d2 --out arch.svg
  bebou-diagrams arch.d2 --out arch.png
  bebou-diagrams arch.d2 --out arch.pdf --size 1600x900

  # 60 fps MP4, all-intra seeking, and multi-stage progressive reveal
  bebou-diagrams arch.d2 --out arch.mp4 --size 1920x1080 --duration 8 --fps 60
  bebou-diagrams arch.d2 --out arch.mp4 --all-intra --encoder x264
  bebou-diagrams --stages timeline.json --out reveal.mp4 --size 1920x1080

  # Executive macro summary and focus spotlight
  bebou-diagrams arch.d2 --out macro.svg --detail macro --focus api

  # Declutter dense diagrams
  bebou-diagrams arch.d2 --out clean.svg --minimal-cards --collapse-labels

  # Inspect layout metrics & Cognitive Load Index as JSON
  bebou-diagrams arch.d2 --out arch.svg --metrics-json

  # Print a shareable web studio deep link (no output file required)
  bebou-diagrams arch.d2 --print-url --theme darkops

INLINE TAGS & DOCS:
  Configure diagrams inline via `# @bebou <key>: <value>` (D2) or
  `%% @bebou <key>: <value>` (Mermaid): theme, card, preset, flow, routing,
  legend, labels, grid, sketch, pos.

  Live studio & docs: https://diagrams.bebou.app
  CLI reference:      https://github.com/bebou-app/diagrams#cli";

#[derive(Debug, Parser)]
#[command(
    name = "bebou-diagrams",
    version,
    about = "Standalone pure-Rust renderer for Bebou Diagrams (SVG, PNG, PDF, 60 fps MP4, & deep links).",
    long_about = "Standalone pure-Rust CLI renderer for D2 (.d2) and Mermaid (.mmd) diagrams.\nExports vector SVG, auto-bounds PNG and PDF, deterministic 60 fps H.264 MP4 (via ffmpeg), layout and cognitive-load JSON metrics, and shareable https://diagrams.bebou.app deep links.",
    after_help = AFTER_HELP
)]
struct Cli {
    /// Input diagram file (.d2 or .mmd); optional when --stages is provided
    input: Option<PathBuf>,

    /// Output path (.svg, .png, .pdf, or .mp4)
    #[arg(long, value_name = "PATH", help_heading = "Input & Output")]
    out: Option<PathBuf>,

    /// Viewport/video dimensions WxH (auto-bounds for PNG/PDF when omitted; default 1600x900 for MP4)
    #[arg(long, value_name = "WxH", help_heading = "Input & Output")]
    size: Option<String>,

    /// Resolution scale factor (default: 2.0 for PNG, 3.0 for PDF, 1.0 for MP4)
    #[arg(long, value_name = "FACTOR", help_heading = "Input & Output")]
    scale: Option<f32>,

    /// Theme fallback when no @bebou theme tag is set [swiss, bento, blueprint, paper, darkops]
    #[arg(long, value_name = "NAME", help_heading = "Input & Output")]
    theme: Option<String>,

    /// Hide redundant generic card subtitles (keeps titles, stereotypes, and UML class members)
    #[arg(long, help_heading = "Layout & Visual Declutter")]
    minimal_cards: bool,

    /// Collapse repeated identical sibling fan-in edge labels (>= 3 edges to same target)
    #[arg(long, help_heading = "Layout & Visual Declutter")]
    collapse_labels: bool,

    /// Spotlight matching class name or group ID/label substring; dim others to 0.15 opacity
    #[arg(
        long,
        value_name = "CLASS_OR_GROUP",
        help_heading = "Layout & Visual Declutter"
    )]
    focus: Option<String>,

    /// Diagram detail level (full or C4/executive macro summary)
    #[arg(
        long,
        value_enum,
        default_value_t = DetailArg::Full,
        help_heading = "Layout & Visual Declutter"
    )]
    detail: DetailArg,

    /// Video frame rate for MP4 output
    #[arg(long, default_value_t = 60.0, help_heading = "Video & Motion (MP4)")]
    fps: f64,

    /// Video duration in seconds for single-diagram MP4 output
    #[arg(long, default_value_t = 8.0, help_heading = "Video & Motion (MP4)")]
    duration: f64,

    /// Encode all-intra H.264 (-g 1) for instant frame-accurate video seeking
    #[arg(long, help_heading = "Video & Motion (MP4)")]
    all_intra: bool,

    /// H.264 encoder for MP4 output
    #[arg(
        long,
        value_enum,
        default_value_t = EncoderArg::Auto,
        help_heading = "Video & Motion (MP4)"
    )]
    encoder: EncoderArg,

    /// Multi-stage progressive reveal timeline JSON file
    #[arg(long, value_name = "FILE", help_heading = "Video & Motion (MP4)")]
    stages: Option<PathBuf>,

    /// Print https://diagrams.bebou.app/#d2=... share link
    #[arg(long, help_heading = "Inspection & Sharing")]
    print_url: bool,

    /// Print JSON render, layout, and Cognitive Load Index metrics
    #[arg(long, help_heading = "Inspection & Sharing")]
    metrics_json: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct MetricsReport {
    format: &'static str,
    output: String,
    nodes: usize,
    edges: usize,
    groups: usize,
    crossings: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    straight_crossings: Option<usize>,
    bends: usize,
    bounds: [f32; 4],
    width: f32,
    height: f32,
    scale: f32,
    elapsed_ms: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    frames: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fps: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    render_fps: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    encoder: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    all_intra: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stages: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cognitive: Option<CognitiveLoadReport>,
}

fn parse_size(size_str: &str) -> Result<(u32, u32), String> {
    let trimmed = size_str.trim();
    let (ws, hs) = trimmed
        .split_once('x')
        .or_else(|| trimmed.split_once('X'))
        .ok_or_else(|| format!("Invalid --size \"{size_str}\". Expected WxH (e.g. 1600x900)."))?;
    let w: u32 = ws
        .parse()
        .map_err(|_| format!("Invalid --size \"{size_str}\". Expected WxH (e.g. 1600x900)."))?;
    let h: u32 = hs
        .parse()
        .map_err(|_| format!("Invalid --size \"{size_str}\". Expected WxH (e.g. 1600x900)."))?;
    if w < 64 || h < 64 {
        return Err(format!("--size must be at least 64x64 (got {size_str})."));
    }
    Ok((w, h))
}

fn parse_theme(raw: &str) -> Result<ThemeId, String> {
    ThemeId::from_str_id(raw).ok_or_else(|| {
        format!(
            "Invalid --theme \"{raw}\". Valid themes: swiss, bento, blueprint, paper, darkops"
        )
    })
}

fn ensure_parent_dir(path: &Path) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| {
                format!(
                    "Failed to create output directory \"{}\": {e}",
                    parent.display()
                )
            })?;
        }
    }
    Ok(())
}

fn emit_metrics(report: &MetricsReport, print_url_used: bool) -> Result<(), String> {
    let json = serde_json::to_string(report)
        .map_err(|e| format!("Failed to serialize metrics JSON: {e}"))?;
    if print_url_used {
        eprintln!("{json}");
    } else {
        println!("{json}");
    }
    Ok(())
}

fn run() -> Result<ExitCode, String> {
    let cli = Cli::parse();

    let stages_cfg = match &cli.stages {
        Some(path) => Some(load_stages_file(path)?),
        None => None,
    };

    if cli.input.is_none() && stages_cfg.is_none() {
        let mut cmd = Cli::command();
        let _ = cmd.print_help();
        eprintln!();
        return Ok(ExitCode::from(2));
    }

    let theme_override = match &cli.theme {
        Some(raw) => Some(parse_theme(raw)?),
        None => None,
    };

    let primary_source = match &cli.input {
        Some(path) => fs::read_to_string(path)
            .map_err(|e| format!("Failed to read input \"{}\": {e}", path.display()))?,
        None => stages_cfg
            .as_ref()
            .and_then(|(s, _)| s.last())
            .map(|s| s.source.clone())
            .ok_or_else(|| "No input diagram source available.".to_string())?,
    };

    if cli.print_url {
        let encoded = URL_SAFE_NO_PAD.encode(primary_source.as_bytes());
        let query = match theme_override {
            Some(t) => format!("?theme={}", t.as_str()),
            None => String::new(),
        };
        println!("https://diagrams.bebou.app/{query}#d2={encoded}");
        if cli.out.is_none() {
            return Ok(ExitCode::SUCCESS);
        }
    }

    let out_path = cli.out.ok_or_else(|| {
        "Missing required --out <file.svg|file.png|file.pdf|file.mp4> (or pass --print-url)."
            .to_string()
    })?;
    let ext = out_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    if !matches!(ext.as_str(), "svg" | "png" | "pdf" | "mp4") {
        return Err(format!(
            "Unsupported output extension \".{ext}\". Use .svg, .png, .pdf, or .mp4."
        ));
    }

    let explicit_size = cli.size.is_some();
    let (width, height) = match &cli.size {
        Some(s) => parse_size(s)?,
        None => (1600, 900),
    };
    let scale = match cli.scale {
        Some(s) => s,
        None => match ext.as_str() {
            "png" => 2.0,
            "pdf" => 3.0,
            _ => 1.0,
        },
    };
    if !scale.is_finite() || scale <= 0.0 {
        return Err(format!(
            "Invalid --scale \"{scale}\". Must be a positive finite number."
        ));
    }
    if !cli.fps.is_finite() || cli.fps < 1.0 || cli.fps > 240.0 {
        return Err(format!(
            "Invalid --fps \"{}\". Expected 1..=240.",
            cli.fps
        ));
    }
    if !cli.duration.is_finite() || cli.duration <= 0.0 {
        return Err(format!(
            "Invalid --duration \"{}\". Must be a positive finite number.",
            cli.duration
        ));
    }

    if ext == "mp4" {
        let (stages, lock_camera_to_final) = match stages_cfg {
            Some(pair) => pair,
            None => (
                vec![ResolvedStage {
                    source: primary_source,
                    duration: cli.duration,
                    preserve_positions: false,
                    settle_ticks: 240,
                }],
                false,
            ),
        };
        let stats = render_mp4(&VideoConfig {
            out_path: out_path.clone(),
            width,
            height,
            scale,
            fps: cli.fps,
            all_intra: cli.all_intra,
            encoder: cli.encoder.into(),
            theme_override,
            lock_camera_to_final,
            stages,
        })?;
        eprintln!(
            "Rendered MP4 ({}x{}, {} frames @ {} fps{}{}, {:.1} render fps) -> {}",
            stats.pixel_width,
            stats.pixel_height,
            stats.total_frames,
            cli.fps,
            if cli.all_intra { ", all-intra" } else { "" },
            format!(", {}", stats.encoder_name),
            stats.render_fps,
            out_path.display()
        );
        if cli.metrics_json {
            emit_metrics(
                &MetricsReport {
                    format: "mp4",
                    output: out_path.display().to_string(),
                    nodes: stats.nodes,
                    edges: stats.edges,
                    groups: stats.groups,
                    crossings: stats.crossings,
                    straight_crossings: None,
                    bends: stats.bends,
                    bounds: stats.bounds,
                    width: stats.pixel_width as f32,
                    height: stats.pixel_height as f32,
                    scale,
                    elapsed_ms: stats.elapsed_ms,
                    frames: Some(stats.total_frames),
                    fps: Some(cli.fps),
                    render_fps: Some(stats.render_fps),
                    encoder: Some(stats.encoder_name),
                    all_intra: Some(cli.all_intra),
                    stages: Some(stats.stage_count),
                    cognitive: None,
                },
                cli.print_url,
            )?;
        }
        return Ok(ExitCode::SUCCESS);
    }

    // Single-shot SVG / PNG / PDF render.
    let t0 = Instant::now();
    let mut engine = DiagramEngine::with_fonts(FontRegistry::with_bundled_fonts());
    let mut ro = engine.render_options().clone();
    ro.minimal_cards = cli.minimal_cards;
    ro.collapse_labels = cli.collapse_labels;
    ro.focus = cli.focus.clone();
    engine.set_render_options(ro);
    let load_opts = LoadOptions {
        preserve_positions: false,
        theme_override,
        reset_to_defaults: true,
        settle_ticks: None,
    };
    let load_res = match cli.detail {
        DetailArg::Full => engine.load_source(&primary_source, load_opts),
        DetailArg::Macro => engine.load_macro_source(&primary_source, load_opts),
    };

    let (graph, layout, _, _) = engine.inspect();
    let straight_crossings = layout.straight_crossing_count(graph);
    let bends = count_ortho_bends(&engine);
    let cognitive = if cli.metrics_json {
        Some(engine.cognitive_load())
    } else {
        None
    };
    let crossings = cognitive
        .as_ref()
        .map(|c| c.raw_crossings)
        .unwrap_or(straight_crossings);

    match ext.as_str() {
        "svg" => {
            let svg = engine.export_svg();
            ensure_parent_dir(&out_path)?;
            fs::write(&out_path, svg.as_bytes())
                .map_err(|e| format!("Failed to write SVG \"{}\": {e}", out_path.display()))?;
            let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
            eprintln!("Rendered SVG (Rust native) -> {}", out_path.display());
            if cli.metrics_json {
                let bw = load_res.bounds[2] - load_res.bounds[0];
                let bh = load_res.bounds[3] - load_res.bounds[1];
                emit_metrics(
                    &MetricsReport {
                        format: "svg",
                        output: out_path.display().to_string(),
                        nodes: load_res.node_count,
                        edges: load_res.edge_count,
                        groups: load_res.group_count,
                        crossings,
                        straight_crossings: Some(straight_crossings),
                        bends,
                        bounds: load_res.bounds,
                        width: bw,
                        height: bh,
                        scale: 1.0,
                        elapsed_ms,
                        frames: None,
                        fps: None,
                        render_fps: None,
                        encoder: None,
                        all_intra: None,
                        stages: None,
                        cognitive,
                    },
                    cli.print_url,
                )?;
            }
        }
        "png" => {
            let opts = if explicit_size {
                engine.set_viewport(width as f32, height as f32, scale);
                let cam = engine.fit_view(&FitCameraOptions::default());
                ExportPngOptions {
                    scale,
                    width: Some(width as f32),
                    height: Some(height as f32),
                    camera: Some(cam),
                    animate_edges: false,
                    elapsed_sec: 0.0,
                }
            } else {
                ExportPngOptions {
                    scale,
                    width: None,
                    height: None,
                    camera: None,
                    animate_edges: false,
                    elapsed_sec: 0.0,
                }
            };
            let png = engine.export_png(opts)?;
            ensure_parent_dir(&out_path)?;
            fs::write(&out_path, &png)
                .map_err(|e| format!("Failed to write PNG \"{}\": {e}", out_path.display()))?;
            let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
            if explicit_size {
                eprintln!(
                    "Rendered PNG ({width}x{height} @ {scale}x) -> {}",
                    out_path.display()
                );
            } else {
                eprintln!("Rendered PNG (bounds @ {scale}x) -> {}", out_path.display());
            }
            if cli.metrics_json {
                let (rw, rh) = if explicit_size {
                    ((width as f32 * scale).ceil(), (height as f32 * scale).ceil())
                } else {
                    (
                        ((load_res.bounds[2] - load_res.bounds[0]).max(340.0) * scale).ceil(),
                        ((load_res.bounds[3] - load_res.bounds[1]).max(100.0) * scale).ceil(),
                    )
                };
                emit_metrics(
                    &MetricsReport {
                        format: "png",
                        output: out_path.display().to_string(),
                        nodes: load_res.node_count,
                        edges: load_res.edge_count,
                        groups: load_res.group_count,
                        crossings,
                        straight_crossings: Some(straight_crossings),
                        bends,
                        bounds: load_res.bounds,
                        width: rw,
                        height: rh,
                        scale,
                        elapsed_ms,
                        frames: None,
                        fps: None,
                        render_fps: None,
                        encoder: None,
                        all_intra: None,
                        stages: None,
                        cognitive,
                    },
                    cli.print_url,
                )?;
            }
        }
        "pdf" => {
            let pdf_scale = scale.clamp(1.0, 4.0);
            let (pdf, rw, rh) = if explicit_size {
                engine.set_viewport(width as f32, height as f32, pdf_scale);
                let cam = engine.fit_view(&FitCameraOptions::default());
                let scene = engine.build_export_scene(ExportSceneOptions {
                    width: Some(width as f32),
                    height: Some(height as f32),
                    camera: Some(cam),
                    animate_edges: false,
                    elapsed_sec: 0.0,
                });
                let pw = (scene.width * pdf_scale).ceil().max(1.0) as u32;
                let ph = (scene.height * pdf_scale).ceil().max(1.0) as u32;
                let mut pm = Pixmap::new(pw, ph)
                    .ok_or_else(|| format!("Failed to allocate {pw}x{ph} PDF pixmap"))?;
                let mut cache = RenderCache::new();
                render_scene(
                    &scene,
                    &mut pm,
                    pdf_scale,
                    engine.fonts_mut(),
                    &mut cache,
                );
                let jpeg = encode_jpeg(&pm, 95)?;
                (
                    build_pdf_bytes(&jpeg, pw, ph, scene.width, scene.height),
                    pw as f32,
                    ph as f32,
                )
            } else {
                let bytes = engine.export_pdf(pdf_scale)?;
                (
                    bytes,
                    ((load_res.bounds[2] - load_res.bounds[0]).max(340.0) * pdf_scale).ceil(),
                    ((load_res.bounds[3] - load_res.bounds[1]).max(100.0) * pdf_scale).ceil(),
                )
            };
            ensure_parent_dir(&out_path)?;
            fs::write(&out_path, &pdf)
                .map_err(|e| format!("Failed to write PDF \"{}\": {e}", out_path.display()))?;
            let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
            if explicit_size {
                eprintln!(
                    "Rendered PDF ({width}x{height} @ {pdf_scale}x) -> {}",
                    out_path.display()
                );
            } else {
                eprintln!(
                    "Rendered PDF (bounds @ {pdf_scale}x) -> {}",
                    out_path.display()
                );
            }
            if cli.metrics_json {
                emit_metrics(
                    &MetricsReport {
                        format: "pdf",
                        output: out_path.display().to_string(),
                        nodes: load_res.node_count,
                        edges: load_res.edge_count,
                        groups: load_res.group_count,
                        crossings,
                        straight_crossings: Some(straight_crossings),
                        bends,
                        bounds: load_res.bounds,
                        width: rw,
                        height: rh,
                        scale: pdf_scale,
                        elapsed_ms,
                        frames: None,
                        fps: None,
                        render_fps: None,
                        encoder: None,
                        all_intra: None,
                        stages: None,
                        cognitive,
                    },
                    cli.print_url,
                )?;
            }
        }
        _ => unreachable!(),
    }

    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(err) => {
            eprintln!("{err}");
            ExitCode::FAILURE
        }
    }
}
