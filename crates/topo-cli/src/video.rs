//! Parallel deterministic MP4 renderer piping raw opaque RGBA frames to `ffmpeg`.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

use rayon::prelude::*;
use serde::Deserialize;
use tiny_skia::Pixmap;
use topo_core::camera::FitCameraOptions;
use topo_core::engine::{DiagramEngine, ExportSceneOptions, LoadOptions};
use topo_core::fonts::FontRegistry;
use topo_core::render::{RenderCache, render_scene};
use topo_core::scene::Scene;
use topo_core::themes::ThemeId;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EncoderKind {
    Auto,
    X264,
    Videotoolbox,
}

impl EncoderKind {
    pub fn resolve_ffmpeg_name(self, all_intra: bool) -> &'static str {
        match self {
            EncoderKind::Auto => {
                if cfg!(target_os = "macos") && !all_intra {
                    "h264_videotoolbox"
                } else {
                    "libx264"
                }
            }
            EncoderKind::X264 => "libx264",
            EncoderKind::Videotoolbox => "h264_videotoolbox",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ResolvedStage {
    pub source: String,
    pub duration: f64,
    pub preserve_positions: bool,
    pub settle_ticks: u32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StagesFile {
    #[serde(default)]
    lock_camera_to_final: bool,
    #[serde(default)]
    stages: Vec<StageEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StageEntry {
    file: Option<String>,
    source: Option<String>,
    duration: f64,
    preserve_positions: Option<bool>,
    settle_ticks: Option<u32>,
}

/// Load a `--stages <timeline.json>` file, resolving relative `file` paths against its parent dir.
pub fn load_stages_file(path: &Path) -> Result<(Vec<ResolvedStage>, bool), String> {
    let abs_path = fs::canonicalize(path)
        .map_err(|e| format!("Failed to resolve --stages file \"{}\": {e}", path.display()))?;
    let base_dir = abs_path
        .parent()
        .ok_or_else(|| format!("--stages file \"{}\" has no parent directory.", path.display()))?;
    let raw = fs::read_to_string(&abs_path)
        .map_err(|e| format!("Failed to read --stages file \"{}\": {e}", path.display()))?;
    let parsed: StagesFile = serde_json::from_str(&raw)
        .map_err(|e| format!("Invalid JSON in --stages file \"{}\": {e}", path.display()))?;
    if parsed.stages.is_empty() {
        return Err(format!(
            "--stages file \"{}\" must contain a non-empty \"stages\" array.",
            path.display()
        ));
    }

    let mut stages = Vec::with_capacity(parsed.stages.len());
    for (idx, st) in parsed.stages.into_iter().enumerate() {
        let source = if let Some(rel) = st.file {
            let file_path = base_dir.join(&rel);
            fs::read_to_string(&file_path).map_err(|e| {
                format!(
                    "Stage #{} failed to read file \"{}\": {e}",
                    idx + 1,
                    file_path.display()
                )
            })?
        } else if let Some(src) = st.source {
            src
        } else {
            return Err(format!(
                "Stage #{} in \"{}\" must specify a readable \"file\" or non-empty \"source\".",
                idx + 1,
                path.display()
            ));
        };

        if source.trim().is_empty() {
            return Err(format!(
                "Stage #{} in \"{}\" must specify a non-empty diagram source.",
                idx + 1,
                path.display()
            ));
        }
        if !st.duration.is_finite() || st.duration <= 0.0 {
            return Err(format!(
                "Stage #{} in \"{}\" must have a positive numeric \"duration\".",
                idx + 1,
                path.display()
            ));
        }

        stages.push(ResolvedStage {
            source,
            duration: st.duration,
            preserve_positions: st.preserve_positions.unwrap_or(idx > 0),
            settle_ticks: st.settle_ticks.unwrap_or(240),
        });
    }

    Ok((stages, parsed.lock_camera_to_final))
}

#[derive(Debug, Clone)]
pub struct VideoConfig {
    pub out_path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    pub fps: f64,
    pub all_intra: bool,
    pub encoder: EncoderKind,
    pub theme_override: Option<ThemeId>,
    pub lock_camera_to_final: bool,
    pub stages: Vec<ResolvedStage>,
}

#[derive(Debug, Clone)]
pub struct VideoStats {
    pub pixel_width: u32,
    pub pixel_height: u32,
    pub total_frames: usize,
    pub elapsed_ms: f64,
    pub render_fps: f64,
    pub encoder_name: &'static str,
    pub nodes: usize,
    pub edges: usize,
    pub groups: usize,
    pub crossings: usize,
    pub bends: usize,
    pub bounds: [f32; 4],
    pub stage_count: usize,
}

struct WorkerState {
    fonts: FontRegistry,
    cache: RenderCache,
    pixmap: Pixmap,
    frame_buf: Vec<u8>,
}

impl WorkerState {
    fn new(pw: u32, ph: u32) -> Result<Self, String> {
        let pixmap =
            Pixmap::new(pw, ph).ok_or_else(|| format!("Failed to allocate {pw}x{ph} pixmap"))?;
        Ok(Self {
            fonts: FontRegistry::with_bundled_fonts(),
            cache: RenderCache::new(),
            pixmap,
            frame_buf: Vec::new(),
        })
    }
}

#[inline]
fn apply_frame_time(scene: &mut Scene, elapsed_sec: f32) {
    scene.elapsed_sec = elapsed_sec;
    for e in &mut scene.edges {
        e.dash_offset = if !e.dash.is_empty() && scene.animate_edges {
            -(elapsed_sec * 22.0)
        } else {
            0.0
        };
        e.overlay_dash_offset = -(elapsed_sec * 24.0);
    }
}

fn format_fps(fps: f64) -> String {
    if (fps - fps.round()).abs() < 1e-6 {
        format!("{}", fps.round() as u32)
    } else {
        format!("{fps:.4}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string()
    }
}

pub fn count_ortho_bends(engine: &DiagramEngine) -> usize {
    let (_, _, routed, _) = engine.inspect();
    routed
        .iter()
        .filter(|r| r.is_ortho)
        .map(|r| r.control_pts.len().saturating_sub(2))
        .sum()
}

pub fn render_mp4(cfg: &VideoConfig) -> Result<VideoStats, String> {
    if cfg.stages.is_empty() {
        return Err("No stages provided for MP4 rendering.".to_string());
    }
    if let Some(parent) = cfg.out_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| {
                format!(
                    "Failed to create output directory \"{}\": {e}",
                    parent.display()
                )
            })?;
        }
    }

    let css_w = cfg.width as f32;
    let css_h = cfg.height as f32;
    let pw = (css_w * cfg.scale).ceil().max(1.0) as u32;
    let ph = (css_h * cfg.scale).ceil().max(1.0) as u32;
    let frame_bytes = (pw as usize) * (ph as usize) * 4;
    let encoder_name = cfg.encoder.resolve_ffmpeg_name(cfg.all_intra);

    let t0 = Instant::now();

    // Compute locked camera from a clean final-stage settle when requested.
    let locked_camera = if cfg.lock_camera_to_final {
        let final_stage = cfg.stages.last().unwrap();
        let mut cam_engine = DiagramEngine::with_fonts(FontRegistry::with_bundled_fonts());
        cam_engine.set_viewport(css_w, css_h, cfg.scale);
        cam_engine.load_source(
            &final_stage.source,
            LoadOptions {
                preserve_positions: false,
                theme_override: cfg.theme_override,
                reset_to_defaults: true,
                settle_ticks: Some(final_stage.settle_ticks),
            },
        );
        Some(cam_engine.fit_view(&FitCameraOptions::default()))
    } else {
        None
    };

    // Pre-settle each stage cleanly and build its base animated Scene.
    let mut engine = DiagramEngine::with_fonts(FontRegistry::with_bundled_fonts());
    engine.set_viewport(css_w, css_h, cfg.scale);

    let mut stage_scenes: Vec<(Scene, usize)> = Vec::with_capacity(cfg.stages.len());
    let mut total_frames = 0usize;
    let mut final_nodes = 0usize;
    let mut final_edges = 0usize;
    let mut final_groups = 0usize;
    let mut final_crossings = 0usize;
    let mut final_bends = 0usize;
    let mut final_bounds = [0.0f32; 4];

    for (idx, st) in cfg.stages.iter().enumerate() {
        let stage_frames = ((st.duration * cfg.fps).round() as usize).max(1);
        let res = engine.load_source(
            &st.source,
            LoadOptions {
                preserve_positions: st.preserve_positions,
                theme_override: cfg.theme_override,
                reset_to_defaults: idx == 0,
                settle_ticks: Some(st.settle_ticks),
            },
        );
        let cam = match locked_camera {
            Some(c) => {
                engine.set_camera(c);
                c
            }
            None => engine.fit_view(&FitCameraOptions::default()),
        };
        let scene = engine.build_export_scene(ExportSceneOptions {
            width: Some(css_w),
            height: Some(css_h),
            camera: Some(cam),
            animate_edges: true,
            elapsed_sec: 0.0,
        });
        stage_scenes.push((scene, stage_frames));
        total_frames += stage_frames;

        if idx + 1 == cfg.stages.len() {
            let (graph, layout, _, _) = engine.inspect();
            final_nodes = res.node_count;
            final_edges = res.edge_count;
            final_groups = res.group_count;
            final_crossings = layout.straight_crossing_count(graph);
            final_bends = count_ortho_bends(&engine);
            final_bounds = res.bounds;
        }
    }

    // Build ffmpeg command piping raw opaque RGBA directly to stdin.
    let size_arg = format!("{pw}x{ph}");
    let fps_arg = format_fps(cfg.fps);
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-y",
        "-loglevel",
        "error",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgba",
        "-s",
        &size_arg,
        "-r",
        &fps_arg,
        "-i",
        "-",
        "-vf",
        "scale=trunc(iw/2)*2:trunc(ih/2)*2",
        "-c:v",
        encoder_name,
    ]);
    if encoder_name == "h264_videotoolbox" {
        cmd.args(["-q:v", "70", "-allow_sw", "1", "-profile:v", "high"]);
        if cfg.all_intra {
            cmd.args(["-bf", "0", "-g", "1"]);
        }
    } else {
        cmd.args(["-preset", "medium", "-crf", "16"]);
        if cfg.all_intra {
            cmd.args(["-g", "1"]);
        }
    }
    cmd.args([
        "-pix_fmt",
        "yuv420p",
        "-movflags",
        "+faststart",
        "-an",
    ]);
    cmd.arg(&cfg.out_path);
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to spawn ffmpeg (is ffmpeg installed?): {e}"))?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| "Failed to open ffmpeg stdin pipe.".to_string())?;

    // Cap per-worker chunk memory while keeping up to 16 frames/chunk for warm static-layer cache.
    let max_chunk_frames = (96 * 1024 * 1024 / frame_bytes.max(1)).clamp(1, 16);
    let num_workers = rayon::current_num_threads().clamp(1, 6);
    let mut workers: Vec<WorkerState> = (0..num_workers)
        .into_par_iter()
        .map(|_| WorkerState::new(pw, ph))
        .collect::<Result<Vec<_>, _>>()?;

    let mut global_frame = 0usize;
    let mut write_err: Option<String> = None;

    'stages: for (base_scene, stage_frames) in &stage_scenes {
        let wave_size = max_chunk_frames * num_workers;
        let mut stage_offset = 0usize;
        while stage_offset < *stage_frames {
            let wave_len = (*stage_frames - stage_offset).min(wave_size);
            let active_workers = num_workers.min(wave_len);
            let per_worker = wave_len.div_ceil(active_workers);
            let base_global = global_frame;
            let dpr = cfg.scale;
            let fps = cfg.fps;

            let ranges: Vec<(usize, usize)> = (0..active_workers)
                .filter_map(|wi| {
                    let s = wi * per_worker;
                    if s >= wave_len {
                        None
                    } else {
                        let e = (s + per_worker).min(wave_len);
                        Some((s, e))
                    }
                })
                .collect();

            // Render each contiguous chunk in parallel; every worker reuses its own FontRegistry,
            // RenderCache (static underlay/overlay), and Pixmap with zero mutex contention.
            workers
                .par_iter_mut()
                .zip(ranges.par_iter())
                .for_each(|(worker, &(start, end))| {
                    let count = end - start;
                    worker.frame_buf.resize(count * frame_bytes, 0);
                    let mut local_scene = base_scene.clone();
                    for (local_i, rel_f) in (start..end).enumerate() {
                        let elapsed_sec = ((base_global + rel_f) as f64 / fps) as f32;
                        apply_frame_time(&mut local_scene, elapsed_sec);
                        render_scene(
                            &local_scene,
                            &mut worker.pixmap,
                            dpr,
                            &mut worker.fonts,
                            &mut worker.cache,
                        );
                        let src = worker.pixmap.data();
                        debug_assert!(
                            src.chunks_exact(4).all(|px| px[3] == 255),
                            "render_scene must produce opaque RGBA (alpha == 255)"
                        );
                        let dst_start = local_i * frame_bytes;
                        worker.frame_buf[dst_start..dst_start + frame_bytes].copy_from_slice(src);
                    }
                });

            // Stream rendered chunks sequentially to ffmpeg stdin in exact frame order.
            for wi in 0..ranges.len() {
                if let Err(e) = stdin.write_all(&workers[wi].frame_buf) {
                    write_err = Some(format!("Failed writing RGBA frame to ffmpeg: {e}"));
                    break 'stages;
                }
            }

            stage_offset += wave_len;
            global_frame += wave_len;
        }
    }

    drop(stdin);
    let output = child
        .wait_with_output()
        .map_err(|e| format!("Failed waiting for ffmpeg: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        if let Some(we) = write_err {
            return Err(format!("{we}\nffmpeg stderr: {}", stderr.trim()));
        }
        return Err(format!(
            "ffmpeg exited with status {}: {}",
            output.status,
            stderr.trim()
        ));
    }
    if let Some(we) = write_err {
        return Err(we);
    }

    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let render_fps = if elapsed_ms > 0.0 {
        total_frames as f64 / (elapsed_ms / 1000.0)
    } else {
        0.0
    };

    Ok(VideoStats {
        pixel_width: pw,
        pixel_height: ph,
        total_frames,
        elapsed_ms,
        render_fps,
        encoder_name,
        nodes: final_nodes,
        edges: final_edges,
        groups: final_groups,
        crossings: final_crossings,
        bends: final_bends,
        bounds: final_bounds,
        stage_count: cfg.stages.len(),
    })
}
