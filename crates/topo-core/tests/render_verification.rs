//! Comprehensive post-render verification suite over all 18 fixtures in `tests/fixtures/`.
//!
//! Validates:
//! - Opaque alpha invariant (`alpha == 255`) on 100% of rendered pixels
//! - Full 5 themes × 3 card styles × 2 routing modes × sketch on/off matrix on `01_multi_cloud.d2`
//! - Pixel ink coverage & spatial fidelity for every `SceneNode`, `SceneLabel`, and `SceneLegend`
//! - Animation delta (animated dashes move while opaque static node interiors remain bit-identical)
//! - Byte-for-byte render determinism
//! - SVG validity (`resvg::usvg::Tree::from_str`), expected markers/icons/`topo-legend`, and `resvg` rasterization
//! - PNG decode validity + exact dimensions via `image::load_from_memory`
//! - PDF header `%PDF-1.4` and trailer `%%EOF`
//! - Release frame performance budget for `01_multi_cloud.d2` at `1600x900`

use std::path::Path;
use std::time::Instant;

use tiny_skia::Pixmap;
use topo_core::camera::FitCameraOptions;
use topo_core::engine::{DiagramEngine, ExportPngOptions, ExportSceneOptions, LoadOptions};
use topo_core::fonts::FontRegistry;
use topo_core::ir::{NodeCardStyle, Rect, RoutingMode};
use topo_core::render::{RenderCache, render_scene};
use topo_core::scene::Scene;
use topo_core::svg::scene_to_svg;
use topo_core::themes::{Rgba, ThemeId};

const ALL_FIXTURES: [&str; 19] = [
    "01_multi_cloud.d2",
    "02_security_zero_trust.d2",
    "03_k8s_mesh.d2",
    "04_transformer_ml.d2",
    "05_mermaid_cicd.mmd",
    "06_uml_class.mmd",
    "07_uml_component.mmd",
    "08_uml_deployment.mmd",
    "09_agent_workflow.d2",
    "10_high_classes_24.d2",
    "11_deep_nesting.d2",
    "12_parallel_opposing.d2",
    "13_large_mesh_60.d2",
    "14_minimal_narrow.d2",
    "15_unicode_multiline_pins.d2",
    "16_crossing_stress.d2",
    "17_sketch_paper.d2",
    "18_icon_card_blueprint.d2",
    "19_ecosystem_scale_stress.d2",
];

fn load_fonts() -> FontRegistry {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts");
    FontRegistry::from_font_dir(dir).expect("load fonts from assets/fonts")
}

fn make_engine() -> DiagramEngine {
    DiagramEngine::with_fonts(load_fonts())
}

fn read_fixture(file: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(file);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read fixture {file}: {e}"))
}

fn assert_all_opaque(pm: &Pixmap, label: &str) {
    for (idx, px) in pm.data().chunks_exact(4).enumerate() {
        assert_eq!(
            px[3], 255,
            "[{label}] non-opaque pixel at idx {idx}: rgba={px:?}"
        );
    }
}

fn is_non_bg(px: &[u8], bg: Rgba, tol: i16) -> bool {
    (px[0] as i16 - bg.r as i16).abs() > tol
        || (px[1] as i16 - bg.g as i16).abs() > tol
        || (px[2] as i16 - bg.b as i16).abs() > tol
}

fn world_to_px(scene: &Scene, wx: f32, wy: f32, dpr: f32) -> (i32, i32) {
    let sx = ((wx - scene.camera.x) * scene.camera.zoom + scene.width * 0.5) * dpr;
    let sy = ((wy - scene.camera.y) * scene.camera.zoom + scene.height * 0.5) * dpr;
    (sx.round() as i32, sy.round() as i32)
}

fn rect_has_ink(pm: &Pixmap, r: Rect, bg: Rgba, tol: i16, pad_px: i32) -> bool {
    let w = pm.width() as i32;
    let h = pm.height() as i32;
    let x0 = (r.min_x.floor() as i32 - pad_px).clamp(0, w - 1);
    let y0 = (r.min_y.floor() as i32 - pad_px).clamp(0, h - 1);
    let x1 = (r.max_x.ceil() as i32 + pad_px).clamp(0, w - 1);
    let y1 = (r.max_y.ceil() as i32 + pad_px).clamp(0, h - 1);
    let data = pm.data();
    let stride = w as usize * 4;
    for y in y0..=y1 {
        let row = &data[y as usize * stride..];
        for x in x0..=x1 {
            let off = x as usize * 4;
            if is_non_bg(&row[off..off + 4], bg, tol) {
                return true;
            }
        }
    }
    false
}

fn world_rect_to_px(scene: &Scene, r: Rect, dpr: f32) -> Rect {
    let (x0, y0) = world_to_px(scene, r.min_x, r.min_y, dpr);
    let (x1, y1) = world_to_px(scene, r.max_x, r.max_y, dpr);
    Rect::new(x0 as f32, y0 as f32, x1 as f32, y1 as f32)
}

fn ink_bbox(pm: &Pixmap, bg: Rgba, tol: i16) -> Option<Rect> {
    let w = pm.width() as usize;
    let h = pm.height() as usize;
    let data = pm.data();
    let mut min_x = usize::MAX;
    let mut min_y = usize::MAX;
    let mut max_x = 0usize;
    let mut max_y = 0usize;
    let mut found = false;
    for y in 0..h {
        let row = &data[y * w * 4..(y + 1) * w * 4];
        for x in 0..w {
            if is_non_bg(&row[x * 4..x * 4 + 4], bg, tol) {
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
                found = true;
            }
        }
    }
    if found {
        Some(Rect::new(
            min_x as f32,
            min_y as f32,
            max_x as f32,
            max_y as f32,
        ))
    } else {
        None
    }
}

#[test]
fn all_18_fixtures_render_alpha_ink_determinism_svg_png_pdf() {
    let mut fonts = load_fonts();
    let mut cache = RenderCache::new();
    let opt = resvg::usvg::Options::default();

    for name in ALL_FIXTURES {
        let mut eng = make_engine();
        let src = read_fixture(name);
        eng.load_source(&src, LoadOptions::default());
        let mut ro = eng.render_options().clone();
        ro.show_legend = true;
        eng.set_render_options(ro);

        let scene = eng.build_export_scene(ExportSceneOptions::default());
        let pw = scene.width.ceil().max(1.0) as u32;
        let ph = scene.height.ceil().max(1.0) as u32;

        // 1. Render twice and confirm determinism + opaque alpha
        let mut pm_a = Pixmap::new(pw, ph).unwrap();
        let mut pm_b = Pixmap::new(pw, ph).unwrap();
        render_scene(&scene, &mut pm_a, 1.0, &mut fonts, &mut cache);
        render_scene(&scene, &mut pm_b, 1.0, &mut fonts, &mut cache);
        assert_all_opaque(&pm_a, name);
        assert_eq!(pm_a.data(), pm_b.data(), "[{name}] render not deterministic");

        // 2. Global ink bbox must exist and overlap canvas bounds
        let bbox = ink_bbox(&pm_a, scene.background, 4)
            .unwrap_or_else(|| panic!("[{name}] rendered completely blank canvas"));
        let canvas = Rect::new(0.0, 0.0, pw as f32, ph as f32);
        assert!(
            bbox.intersects(&canvas),
            "[{name}] ink bbox {bbox:?} outside canvas {canvas:?}"
        );

        // 3. Every SceneNode, SceneLabel, and SceneLegend must paint non-bg ink
        for node in &scene.nodes {
            let pr = world_rect_to_px(&scene, node.rect, 1.0);
            assert!(
                rect_has_ink(&pm_a, pr, scene.background, 3, 2),
                "[{name}] node '{}' rect {pr:?} painted zero non-background ink",
                node.id
            );
        }
        for lbl in &scene.labels {
            let pr = world_rect_to_px(&scene, lbl.rect, 1.0);
            assert!(
                rect_has_ink(&pm_a, pr, scene.background, 3, 2),
                "[{name}] label {} rect {pr:?} painted zero non-background ink",
                lbl.edge_idx
            );
        }
        if let Some(leg) = &scene.legend {
            let pr = if leg.in_world_space {
                world_rect_to_px(&scene, leg.rect, 1.0)
            } else {
                leg.rect
            };
            assert!(
                rect_has_ink(&pm_a, pr, scene.background, 3, 2),
                "[{name}] legend rect {pr:?} painted zero non-background ink"
            );
        }

        // 4. SVG validity, key markers, legend, and resvg rasterization parity
        let svg = scene_to_svg(&scene);
        assert!(svg.contains("<svg"), "[{name}] SVG missing <svg>");
        assert!(svg.contains("</svg>"), "[{name}] SVG missing </svg>");
        if scene.legend.is_some() {
            assert!(
                svg.contains("topo-legend"),
                "[{name}] SVG missing topo-legend group"
            );
        }
        if name == "01_multi_cloud.d2" {
            assert!(
                svg.contains("viewBox="),
                "[01_multi_cloud.d2] SVG missing official icon viewBox"
            );
        }
        if name == "06_uml_class.mmd" {
            assert!(
                svg.contains("<polygon"),
                "[06_uml_class.mmd] SVG missing UML marker polygons"
            );
        }
        let tree = resvg::usvg::Tree::from_str(&svg, &opt)
            .unwrap_or_else(|e| panic!("[{name}] resvg failed to parse SVG: {e}"));
        let tw = tree.size().width().round().max(1.0) as u32;
        let th = tree.size().height().round().max(1.0) as u32;
        assert!(
            (tw as i32 - pw as i32).abs() <= 2 && (th as i32 - ph as i32).abs() <= 2,
            "[{name}] SVG size {tw}x{th} diverges from Scene size {pw}x{ph}"
        );
        let mut svg_pm = Pixmap::new(tw, th).unwrap();
        resvg::render(&tree, tiny_skia::Transform::default(), &mut svg_pm.as_mut());
        assert!(
            ink_bbox(&svg_pm, scene.background, 4).is_some(),
            "[{name}] resvg rasterized empty SVG"
        );

        // 5. PNG decode validity (scale=1.0 for speed, exact expected dimensions)
        let png = eng
            .export_png(ExportPngOptions {
                scale: 1.0,
                ..Default::default()
            })
            .unwrap_or_else(|e| panic!("[{name}] export_png failed: {e}"));
        let decoded = image::load_from_memory(&png)
            .unwrap_or_else(|e| panic!("[{name}] image decode PNG failed: {e}"));
        assert_eq!(decoded.width(), pw, "[{name}] PNG width mismatch");
        assert_eq!(decoded.height(), ph, "[{name}] PNG height mismatch");

        // 6. PDF validity
        let pdf = eng
            .export_pdf(1.0)
            .unwrap_or_else(|e| panic!("[{name}] export_pdf failed: {e}"));
        assert!(
            pdf.starts_with(b"%PDF-1.4\n"),
            "[{name}] PDF missing %PDF-1.4 header"
        );
        assert!(
            pdf.ends_with(b"%%EOF"),
            "[{name}] PDF missing %%EOF trailer"
        );
    }
}

#[test]
fn multi_cloud_full_style_matrix_60_combos() {
    let src = read_fixture("01_multi_cloud.d2");
    let mut eng = make_engine();
    eng.load_source(&src, LoadOptions::default());
    eng.set_viewport(800.0, 450.0, 1.0);
    eng.fit_view(&FitCameraOptions::default());

    let mut fonts = load_fonts();
    let mut cache = RenderCache::new();
    let mut pm = Pixmap::new(800, 450).unwrap();
    let mut combos = 0usize;

    for theme_id in ThemeId::ALL {
        for card_style in [
            NodeCardStyle::Bento,
            NodeCardStyle::Stripe,
            NodeCardStyle::Icon,
        ] {
            for routing in [RoutingMode::Orthogonal, RoutingMode::Curved] {
                for sketch_mode in [false, true] {
                    eng.set_routing_mode(routing);
                    let mut opts = eng.render_options().clone();
                    opts.theme_id = theme_id;
                    opts.card_style = card_style;
                    opts.sketch_mode = sketch_mode;
                    opts.show_grid = true;
                    opts.show_labels = true;
                    opts.show_legend = true;
                    eng.set_render_options(opts);

                    let scene = eng.build_viewport_scene(0.0);
                    render_scene(&scene, &mut pm, 1.0, &mut fonts, &mut cache);
                    let tag = format!(
                        "{:?}/{:?}/{:?}/sketch={sketch_mode}",
                        theme_id, card_style, routing
                    );
                    assert_all_opaque(&pm, &tag);
                    assert!(
                        ink_bbox(&pm, scene.background, 4).is_some(),
                        "[{tag}] blank render"
                    );
                    combos += 1;
                }
            }
        }
    }
    assert_eq!(combos, 60, "expected 5x3x2x2 = 60 render combos");
}

#[test]
fn animation_delta_moves_dashes_while_static_node_interiors_stay_bit_identical() {
    let mut eng = make_engine();
    eng.load_source(&read_fixture("01_multi_cloud.d2"), LoadOptions::default());
    eng.set_viewport(1280.0, 720.0, 1.0);
    eng.fit_view(&FitCameraOptions::default());
    let mut opts = eng.render_options().clone();
    opts.animate_edges = true;
    eng.set_render_options(opts);

    let mut fonts = load_fonts();
    let mut cache = RenderCache::new();
    let mut pm0 = Pixmap::new(1280, 720).unwrap();
    let mut pm1 = Pixmap::new(1280, 720).unwrap();

    let s0 = eng.build_viewport_scene(0.0);
    let s1 = eng.build_viewport_scene(0.5);
    render_scene(&s0, &mut pm0, 1.0, &mut fonts, &mut cache);
    render_scene(&s1, &mut pm1, 1.0, &mut fonts, &mut cache);

    assert_all_opaque(&pm0, "anim_t0");
    assert_all_opaque(&pm1, "anim_t0.5");
    assert_ne!(
        pm0.data(),
        pm1.data(),
        "animated dashes must change pixels between t=0.0 and t=0.5"
    );

    // Every opaque static node card's interior must remain bit-identical across animated frames
    let d0 = pm0.data();
    let d1 = pm1.data();
    let stride = 1280usize * 4;
    let mut checked_pixels = 0usize;
    for node in &s0.nodes {
        let pr = world_rect_to_px(&s0, node.rect.expand(-6.0, -6.0), 1.0);
        let x0 = (pr.min_x.ceil() as i32).clamp(0, 1279);
        let y0 = (pr.min_y.ceil() as i32).clamp(0, 719);
        let x1 = (pr.max_x.floor() as i32).clamp(0, 1279);
        let y1 = (pr.max_y.floor() as i32).clamp(0, 719);
        for y in y0..=y1 {
            let row0 = &d0[y as usize * stride..];
            let row1 = &d1[y as usize * stride..];
            for x in x0..=x1 {
                let off = x as usize * 4;
                assert_eq!(
                    &row0[off..off + 4],
                    &row1[off..off + 4],
                    "static interior pixel ({x},{y}) inside node '{}' changed during animation",
                    node.id
                );
                checked_pixels += 1;
            }
        }
    }
    assert!(
        checked_pixels > 1000,
        "expected to verify > 1000 static interior pixels, got {checked_pixels}"
    );
}

#[test]
fn performance_budget_1600x900_release() {
    let mut eng = make_engine();
    eng.load_source(&read_fixture("01_multi_cloud.d2"), LoadOptions::default());
    eng.set_viewport(1600.0, 900.0, 1.0);
    eng.fit_view(&FitCameraOptions::default());
    let mut opts = eng.render_options().clone();
    opts.animate_edges = true;
    eng.set_render_options(opts);

    let mut fonts = load_fonts();
    let mut cache = RenderCache::new();
    let mut pm = Pixmap::new(1600, 900).unwrap();

    let s0 = eng.build_viewport_scene(0.0);
    let t_cold = Instant::now();
    render_scene(&s0, &mut pm, 1.0, &mut fonts, &mut cache);
    let cold_ms = t_cold.elapsed().as_secs_f64() * 1000.0;

    let s1 = eng.build_viewport_scene(0.016);
    let t_cached = Instant::now();
    render_scene(&s1, &mut pm, 1.0, &mut fonts, &mut cache);
    let cached_ms = t_cached.elapsed().as_secs_f64() * 1000.0;

    println!(
        "perf 01_multi_cloud.d2 @ 1600x900: cold={cold_ms:.2} ms, cached_animated={cached_ms:.2} ms"
    );

    assert!(
        cold_ms < 30.0,
        "cold render {cold_ms:.2} ms exceeded 30 ms budget"
    );
    assert!(
        cached_ms < 10.0,
        "cached animated render {cached_ms:.2} ms exceeded 10 ms budget"
    );
}
