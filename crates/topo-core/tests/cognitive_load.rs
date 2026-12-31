//! Baseline evaluation of Cognitive Load Index (CLI) across all 19 fixtures.

use std::path::Path;

use topo_core::engine::{DiagramEngine, LoadOptions};
use topo_core::fonts::FontRegistry;

const FIXTURES: &[&str] = &[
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
    FontRegistry::from_font_dir(dir).expect("load bundled woff2 fonts")
}

fn fmt_opt(v: Option<f32>) -> String {
    match v {
        Some(x) => format!("{x:.1}"),
        None => "-".to_string(),
    }
}

#[test]
fn all_19_fixtures_cognitive_load_baseline() {
    let fixtures_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");

    println!();
    println!(
        "| Fixture | CLI | Band | Crowd | <18% | Cross | Digon | Bends/e | UTurn | PInv | Stub<22 | Occ | Inline% | Labels | Ports |"
    );
    println!(
        "|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|"
    );

    let mut failures: Vec<String> = Vec::new();
    for name in FIXTURES {
        let src = std::fs::read_to_string(fixtures_dir.join(name))
            .unwrap_or_else(|e| panic!("failed to read fixture {name}: {e}"));

        let mut engine = DiagramEngine::with_fonts(load_fonts());
        engine.load_source(&src, LoadOptions::default());
        let r1 = engine.cognitive_load();

        // Determinism: repeat load & analysis must produce bit-identical CLI score and diagnostics.
        let mut engine2 = DiagramEngine::with_fonts(load_fonts());
        engine2.load_source(&src, LoadOptions::default());
        let r2 = engine2.cognitive_load();

        assert!(
            r1.cli_score.is_finite() && (0.0..=100.0).contains(&r1.cli_score),
            "{name}: cli_score out of range: {}",
            r1.cli_score
        );
        for (label, val) in [
            ("edge_crowding", r1.edge_crowding),
            ("crossings", r1.crossings),
            ("clearance", r1.clearance),
            ("bends", r1.bends),
            ("labels", r1.labels),
            ("ports", r1.ports),
            ("density", r1.density),
            ("sprawl", r1.sprawl),
        ] {
            assert!(
                val.is_finite() && (0.0..=1.0).contains(&val),
                "{name}: {label} out of [0, 1]: {val}"
            );
        }

        assert_eq!(
            r1.cli_score.to_bits(),
            r2.cli_score.to_bits(),
            "{name}: non-deterministic cli_score ({} vs {})",
            r1.cli_score,
            r2.cli_score
        );
        assert_eq!(r1.raw_crossings, r2.raw_crossings, "{name}: non-deterministic crossings");
        assert_eq!(r1.total_bends, r2.total_bends, "{name}: non-deterministic bends");

        // Permanent cognitive-load regression gates per fixture tier (~15% margin above v0.3.0).
        let (max_cli, max_close18, max_collin) = match *name {
            "05_mermaid_cicd.mmd"
            | "09_agent_workflow.d2"
            | "12_parallel_opposing.d2"
            | "14_minimal_narrow.d2"
            | "15_unicode_multiline_pins.d2"
            | "17_sketch_paper.d2"
            | "18_icon_card_blueprint.d2" => (15.0, 0.05, 0usize),
            "10_high_classes_24.d2" => (38.0, 0.16, 0usize),
            "13_large_mesh_60.d2" => (16.0, 0.03, 0usize),
            // Synthetic 66-node ecosystem stress fixture allows 1 residual port-stub collinear pair.
            "19_ecosystem_scale_stress.d2" => (42.0, 0.10, 1usize),
            _ => (22.0, 0.06, 0usize),
        };
        if r1.collinear_overlaps > max_collin {
            failures.push(format!(
                "{name}: expected <= {max_collin} collinear overlaps, got {}",
                r1.collinear_overlaps
            ));
        }
        if r1.cli_score > max_cli {
            failures.push(format!(
                "{name}: cli_score {:.2} exceeded CI ceiling {:.2}",
                r1.cli_score,
                max_cli
            ));
        }
        if r1.close_parallel_frac_18 > max_close18 {
            failures.push(format!(
                "{name}: close_parallel_frac_18 {:.3} exceeded CI ceiling {:.3}",
                r1.close_parallel_frac_18,
                max_close18
            ));
        }
        if r1.short_stub_count > 0 {
            failures.push(format!(
                "{name}: expected 0 short stubs (< 21.5 px), got {} (min_stub_px={:?})",
                r1.short_stub_count,
                r1.min_stub_px
            ));
        }

        let _ = fmt_opt;
        println!(
            "| `{name}` | {:.1} | {} | {:.2} | {:.1}% | {} | {} | {:.2} | {} | {} | {} | {} | {:.0}% | {:.2} | {:.2} |",
            r1.cli_score,
            r1.band.as_str(),
            r1.edge_crowding,
            r1.close_parallel_frac_18 * 100.0,
            r1.raw_crossings,
            r1.double_crossing_pairs,
            r1.bends_per_edge,
            r1.u_turn_count,
            r1.port_order_inversions,
            r1.short_stub_count,
            r1.edge_box_occlusions,
            r1.inline_label_rate * 100.0,
            r1.labels,
            r1.ports,
        );
    }
    println!();
    assert!(
        failures.is_empty(),
        "Cognitive load gate failures ({}):\n- {}",
        failures.len(),
        failures.join("\n- ")
    );
}
