//! Synthetic anonymized regression suite replicating concrete geometric & layout
//! defects reported during visual review (zero private diagram names or data).

use std::path::Path;

use topo_core::engine::{DiagramEngine, LoadOptions};
use topo_core::fonts::FontRegistry;
use topo_core::router::Side;

fn load_fonts() -> FontRegistry {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts");
    FontRegistry::from_font_dir(dir).expect("load bundled woff2 fonts")
}

fn load_engine(src: &str) -> DiagramEngine {
    let mut eng = DiagramEngine::with_fonts(load_fonts());
    eng.load_source(src, LoadOptions::default());
    eng
}

/// Comment #0: Stacked cards inside a group should connect directly Bottom -> Top
/// without wrapping out the left face and back around the source card.
#[test]
fn stacked_cards_connect_bottom_to_top_without_left_u_wrap() {
    let src = r#"
# @bebou routing: step
# @bebou flow: free
# @bebou pos group_a.left_card: -220,0
# @bebou pos group_a.top_card: 0,0
# @bebou pos group_a.bot_card: 20,140

group_a: Design Group {
  left_card: Mapper
  top_card: Variant Studio
  bot_card: Visual Critic
}

group_a.left_card -> group_a.top_card: screens
group_a.top_card -> group_a.bot_card: blind jury
"#;
    let eng = load_engine(src);
    let report = eng.cognitive_load();
    let (_, _, routed, _) = eng.inspect();
    let e1 = &routed[1];

    assert_eq!(
        report.own_box_wrap_count, 0,
        "expected 0 own-box wraps, got {} (e1 side={:?}->{:?} pts={:?})",
        report.own_box_wrap_count, e1.s_side, e1.t_side, e1.control_pts
    );
    assert_eq!(e1.s_side, Side::Bottom, "expected Bottom exit, got {:?}", e1.s_side);
    assert_eq!(e1.t_side, Side::Top, "expected Top arrival, got {:?}", e1.t_side);
    assert!(
        e1.control_pts.len().saturating_sub(2) <= 1,
        "expected <= 1 bend between stacked cards, got pts={:?}",
        e1.control_pts
    );
}

/// Comment #1: Facing cards offset by only 5 px vertically should align ports
/// into a crisp 0-bend straight arrow instead of a tiny 5 px micro-step.
#[test]
fn nearly_aligned_facing_cards_produce_straight_arrow_without_micro_step() {
    let src = r#"
# @bebou routing: step
# @bebou flow: free
# @bebou pos left_box: 0,0
# @bebou pos right_box: 300,5

left_box: Hub Router
right_box: Target Cluster

left_box -> right_box
"#;
    let eng = load_engine(src);
    let report = eng.cognitive_load();
    let (_, _, routed, _) = eng.inspect();
    let e = &routed[0];

    assert_eq!(
        report.avoidable_micro_step_count, 0,
        "expected 0 avoidable micro-steps, got {} (pts={:?})",
        report.avoidable_micro_step_count, e.control_pts
    );
    assert_eq!(
        e.control_pts.len().saturating_sub(2),
        0,
        "expected 0-bend straight arrow, got pts={:?}",
        e.control_pts
    );
    assert_eq!(report.micro_jog_count, 0);
}

/// Comment #2: Vertically offset cards (upper slightly right of lower) should slide
/// the departure port left along the bottom face to emit a single-bend L-shape.
#[test]
fn offset_vertical_cards_slide_port_to_single_bend_l_shape() {
    let src = r#"
# @bebou routing: step
# @bebou flow: free
# @bebou pos grp.trainer: 0,0
# @bebou pos grp.worker: 150,150

grp: Compute {
  trainer: Training Job
  worker: Cloud Worker
}

grp.trainer -> grp.worker: gpu
"#;
    let eng = load_engine(src);
    let report = eng.cognitive_load();
    let (_, _, routed, _) = eng.inspect();
    let e = &routed[0];
    let bends = e.control_pts.len().saturating_sub(2);

    assert!(
        bends <= 1,
        "expected <= 1 bend L-shape by sliding port, got {bends} bends (pts={:?})",
        e.control_pts
    );
    assert_eq!(report.u_turn_count, 0);
    assert_eq!(
        report.port_slide_bend_savings, 0,
        "expected 0 remaining port-slide bend savings, got {}",
        report.port_slide_bend_savings
    );
}

/// Comment #3: Vertically stacked muted pair should connect straight Bottom -> Top
/// with 0 bends rather than looping out the left side.
#[test]
fn muted_stacked_pair_uses_direct_vertical_bottom_to_top() {
    let src = r##"
# @bebou routing: step
# @bebou flow: free
# @bebou pos aux.sender: 0,0
# @bebou pos aux.signer: 0,140

classes: {
  muted: {
    style.stroke: "#6E6E73"
  }
}

aux: Utility Skills {
  class: muted
  sender: Mail Dispatch { class: muted }
  signer: Signature Tool { class: muted }
}

aux.sender -> aux.signer: sign { class: muted }
"##;
    let eng = load_engine(src);
    let report = eng.cognitive_load();
    let (_, _, routed, _) = eng.inspect();
    let e = &routed[0];

    assert_eq!(e.s_side, Side::Bottom, "expected Bottom exit, got {:?}", e.s_side);
    assert_eq!(e.t_side, Side::Top, "expected Top arrival, got {:?}", e.t_side);
    assert_eq!(
        e.control_pts.len().saturating_sub(2),
        0,
        "expected 0-bend straight vertical arrow, got pts={:?}",
        e.control_pts
    );
    assert_eq!(report.own_box_wrap_count, 0);
}

/// Comment #4: Dense labeled hub-and-spoke cluster inside a nested compound diagram
/// (with short `@bebou edge-length: 85`) must keep generous inter-card gaps, inline
/// labels, and zero edge-to-box skimming (< 12 px).
#[test]
fn labeled_hub_cluster_keeps_generous_card_gaps_and_zero_box_skim() {
    let src = r#"
# @bebou routing: step
# @bebou flow: free
# @bebou edge-length: 85
# @bebou group-gap: 36

outer_a: Platform Repos {
  core: Main Runtime
  cli: Diagram CLI
  hub: CI Hub
  svc_a: Service Alpha
  svc_b: Service Beta
  svc_c: Service Gamma
  docs: Spec Docs
}

outer_b: Operations {
  sub_ops: Agents {
    planner: Planner
    runner: Runner
  }
  sub_tools: Tools {
    tool_1: Tool One
    tool_2: Tool Two
    tool_3: Tool Three
  }
}

outer_c: External {
  sub_ext: Cloud {
    api: Cloud API
    store: Object Store
  }
}

outer_a.cli -> outer_a.core: bridge
outer_a.docs -> outer_a.core: spec
outer_a.core -> outer_a.hub: deploy.yml
outer_a.cli -> outer_a.hub: deploy.yml
outer_a.svc_a -> outer_a.hub: deploy.yml
outer_a.svc_b -> outer_a.hub: deploy.yml
outer_a.svc_c -> outer_a.hub: deploy.yml
outer_b.sub_ops.planner -> outer_b.sub_ops.runner: task
outer_b.sub_ops.runner -> outer_b.sub_tools.tool_1: run
outer_b.sub_ops.runner -> outer_b.sub_tools.tool_2: render
outer_b.sub_ops.runner -> outer_a.core: engine
outer_b.sub_ops.planner -> outer_c.sub_ext.store: sync
outer_b.sub_tools.tool_3 -> outer_c.sub_ext.api: media
outer_b.sub_tools.tool_1 -> outer_a.svc_a: capture
outer_b.sub_tools.tool_2 -> outer_a.svc_b: build
outer_b.sub_tools.tool_3 -> outer_a.svc_c: publish
outer_c.sub_ext.api -> outer_c.sub_ext.store: archive
outer_c.sub_ext.store -> outer_a.hub: webhook
outer_a.core -> outer_c.sub_ext.api: call
outer_a.svc_a -> outer_b.sub_ops.planner: alert
outer_a.svc_b -> outer_b.sub_ops.runner: metric
outer_a.svc_c -> outer_b.sub_tools.tool_1: trace
outer_b.sub_ops.planner -> outer_b.sub_tools.tool_3: schedule
outer_b.sub_tools.tool_2 -> outer_a.docs: docs
outer_a.docs -> outer_b.sub_ops.runner: rules
"#;
    let eng = load_engine(src);
    let report = eng.cognitive_load();
    let (graph, layout, _, _) = eng.inspect();

    // Measure minimum vertical center-gap between stacked siblings inside `outer_a`.
    let core_i = graph.leaves.iter().position(|l| l.id == "outer_a.core").unwrap();
    let hub_i = graph.leaves.iter().position(|l| l.id == "outer_a.hub").unwrap();
    let core_r = layout.node_rect(core_i);
    let hub_r = layout.node_rect(hub_i);
    let vert_gap = (core_r.min_y.max(hub_r.min_y) - core_r.max_y.min(hub_r.max_y)).max(0.0);
    let horiz_gap = (core_r.min_x.max(hub_r.min_x) - core_r.max_x.min(hub_r.max_x)).max(0.0);
    let sep = vert_gap.max(horiz_gap);

    assert!(
        sep >= 54.0,
        "expected >= 54 px gap between hub & core in dense cluster, got {sep:.1} px (v={vert_gap:.1}, h={horiz_gap:.1})"
    );
    assert_eq!(report.short_stub_count, 0, "short_stub_count={}", report.short_stub_count);
    let (_, _, routed_dbg, _) = eng.inspect();
    let mut skim_info = Vec::new();
    for (ei, r) in routed_dbg.iter().enumerate() {
        let e = &graph.edges[ei];
        for (si, w) in r.control_pts.windows(2).enumerate() {
            let (ax, ay) = w[0];
            let (bx, by) = w[1];
            for k in 0..graph.leaves.len() {
                if k == e.from || k == e.to {
                    if si == 0 && k == e.from { continue; }
                    if si + 2 == r.control_pts.len() && k == e.to { continue; }
                    if r.control_pts.len() < 3 { continue; }
                }
                let rr = layout.node_rect(k);
                let x0 = ax.min(bx); let x1 = ax.max(bx);
                let y0 = ay.min(by); let y1 = ay.max(by);
                let dx = (rr.min_x - x1).max(0.0).max(x0 - rr.max_x);
                let dy = (rr.min_y - y1).max(0.0).max(y0 - rr.max_y);
                let d = (dx * dx + dy * dy).sqrt();
                if d < 12.0 {
                    skim_info.push(format!(
                        "{}->{} ({}) seg#{}/{} ({:.1},{:.1})->({:.1},{:.1}) near {} d={:.2}",
                        graph.leaves[e.from].id, graph.leaves[e.to].id, e.label,
                        si, r.control_pts.len()-1, ax, ay, bx, by, graph.leaves[k].id, d
                    ));
                }
            }
        }
    }
    assert!(
        report.min_edge_box_gap_px.unwrap_or(99.0) >= 10.0,
        "expected min_edge_box_gap_px >= 10.0, got {:?} details={skim_info:?}",
        report.min_edge_box_gap_px
    );
    assert_eq!(
        report.edge_box_skim_count, 0,
        "expected 0 skimming edges (< 12 px), got {} (min_gap={:?}) details={skim_info:?}",
        report.edge_box_skim_count, report.min_edge_box_gap_px
    );
    let (_, _, _, labels_dbg) = eng.inspect();
    let detached_info: Vec<String> = labels_dbg
        .iter()
        .filter_map(|lp| {
            let e = &graph.edges[lp.edge_idx];
            let r = &routed_dbg[lp.edge_idx];
            let near = r.nearest_point(lp.x, lp.y);
            let dist = ((lp.x - near.0).powi(2) + (lp.y - near.1).powi(2)).sqrt();
            let half_diag = (lp.w * 0.5).hypot(lp.h * 0.5);
            let rect_dist = ((near.0 - lp.x).abs() - lp.w * 0.5)
                .max(0.0)
                .hypot(((near.1 - lp.y).abs() - lp.h * 0.5).max(0.0));
            if rect_dist > 14.0 {
                Some(format!(
                    "{}->{} ({}) lbl=({:.1},{:.1}) {}x{} near=({:.1},{:.1}) rect_d={:.1} c_d={:.1} hd={:.1} total_len={:.1}",
                    graph.leaves[e.from].id, graph.leaves[e.to].id, e.label,
                    lp.x, lp.y, lp.w, lp.h, near.0, near.1, rect_dist, dist, half_diag, r.total_len
                ))
            } else {
                None
            }
        })
        .collect();
    assert_eq!(
        report.detached_leader_count, 0,
        "expected 0 detached leaders in spacious hub cluster, got {} details={detached_info:?}",
        report.detached_leader_count
    );
}

/// Comment #5: A passing cross-zone edge must route around a foreign subgroup box
/// (e.g. swapping exit ports with a sibling edge entering that subgroup) instead of
/// piercing through the foreign group's interior.
#[test]
fn passing_edge_routes_around_foreign_group_via_port_order() {
    let src = r#"
# @bebou routing: step
# @bebou flow: free
# @bebou pos workspace.agents.runner: 0,0
# @bebou pos workspace.guides.guide_a: 240,260
# @bebou pos workspace.guides.guide_b: 520,260
# @bebou pos workspace.guides.guide_c: 380,380
# @bebou pos target_zone.engine: 380,680

workspace: Main Workspace {
  agents: Core Agents {
    runner: Build Runner
  }
  guides: Guide Library {
    guide_a: Guide Alpha
    guide_b: Guide Beta
    guide_c: Guide Gamma
  }
}

target_zone: Downstream {
  engine: Native Engine
}

workspace.guides.guide_b -> workspace.agents.runner: cover clip
workspace.agents.runner -> target_zone.engine: native cli
"#;
    let eng = load_engine(src);
    let report = eng.cognitive_load();

    assert_eq!(
        report.foreign_group_intrusions, 0,
        "expected 0 foreign-group intrusions for passing edge, got {}",
        report.foreign_group_intrusions
    );
    assert_eq!(report.double_crossing_pairs, 0);
}

/// Critic Defect #1: A label pill placed on a vertical edge must never sit squarely over a
/// perpendicular foreign horizontal edge crossing it.
#[test]
fn label_pill_never_occludes_perpendicular_foreign_edge() {
    let src = r#"
# @bebou routing: step
# @bebou flow: free
# @bebou pos top_node: 0,0
# @bebou pos left_node: -200,140
# @bebou pos bot_node: 0,280
# @bebou pos right_node: 200,140

top_node: Top Service
left_node: Left Service
bot_node: Bottom Hub
right_node: Right Service

top_node -> bot_node: deploy
left_node -> right_node: link
"#;
    let eng = load_engine(src);
    let report = eng.cognitive_load();

    assert_eq!(
        report.label_foreign_edge_overlap_count, 0,
        "expected 0 label-over-foreign-edge overlaps, got {} (edges={:?})",
        report.label_foreign_edge_overlap_count, report.label_overlap_edges
    );
}

/// Critic Defect #2: A hub fanning edges out to left, bottom, right-upper, and right-lower
/// targets must order exit ports cleanly so edges avoid unnecessary crossings.
#[test]
fn hub_bottom_fan_orders_ports_without_avoidable_crossings() {
    let src = r#"
# @bebou routing: step
# @bebou flow: free
# @bebou pos hub: 0,0
# @bebou pos left_t: -240,180
# @bebou pos down_t: 0,340
# @bebou pos right_hi: 260,130
# @bebou pos right_lo: 260,240

hub: Central Hub
left_t: Left Tool
down_t: Native CLI
right_hi: Upper Format
right_lo: Lower Format

hub -> left_t: captures
left_t -> hub: gates
hub -> down_t: cli
hub -> right_hi: wide
hub -> right_lo: tall
"#;
    let eng = load_engine(src);
    let report = eng.cognitive_load();

    assert!(
        report.raw_crossings <= 1,
        "expected <= 1 crossing on ordered hub fan-out, got {} (port_inversions={})",
        report.raw_crossings, report.port_order_inversions
    );
    assert_eq!(report.double_crossing_pairs, 0);
}

/// Critic Defect #3: An edge heading right must not wrap leftward around an unrelated
/// side group positioned to the left of the source node.
#[test]
fn route_avoids_leftward_u_wrap_around_unrelated_side_group() {
    let src = r#"
# @bebou routing: step
# @bebou flow: free
# @bebou pos side_grp.a: -360,80
# @bebou pos side_grp.b: -180,80
# @bebou pos side_grp.c: -360,220
# @bebou pos side_grp.d: -180,220
# @bebou pos src_node: 80,0
# @bebou pos blocker: 80,140
# @bebou pos dst_node: 440,180

side_grp: Side Tools {
  a: Tool A
  b: Tool B
  c: Tool C
  d: Tool D
}

src_node: Config Hub
blocker: Knowledge Base
dst_node: Remote Repo

src_node -> dst_node: routes
"#;
    let eng = load_engine(src);
    let report = eng.cognitive_load();
    let (graph, layout, routed, _) = eng.inspect();
    let si = graph.leaves.iter().position(|l| l.id == "src_node").unwrap();
    let src_left = layout.node_rect(si).min_x;
    let min_x = routed[0].control_pts.iter().map(|p| p.0).fold(f32::INFINITY, f32::min);

    assert!(
        min_x >= src_left - 24.0,
        "expected edge heading right to stay east of src_left ({src_left:.1}), wrapped to min_x={min_x:.1} (pts={:?})",
        routed[0].control_pts
    );
    assert!(report.u_turn_count == 0, "expected 0 U-turns, got {}", report.u_turn_count);
    assert!(
        report.edge_border_hug_frac < 0.05,
        "expected border hug frac < 0.05, got {:.3}",
        report.edge_border_hug_frac
    );
}

/// Critic Defect #5: Two long edges traversing a shared corridor around an obstacle group
/// must maintain >= 12 px parallel separation instead of fusing visually.
#[test]
fn parallel_corridor_maintains_minimum_12px_lane_gap() {
    let src = r#"
# @bebou routing: step
# @bebou flow: free
# @bebou pos src_node: 360,0
# @bebou pos wall.w1: -60,140
# @bebou pos wall.w2: 140,140
# @bebou pos dst_a: -260,340
# @bebou pos dst_b: 180,360

src_node: Rust Crate
wall: Obstacle Group {
  w1: Wall Left
  w2: Wall Right
}
dst_a: Target A
dst_b: Target B

src_node -> dst_a: path a
src_node -> dst_b: path b
"#;
    let eng = load_engine(src);
    let report = eng.cognitive_load();

    assert!(
        report.min_parallel_gap_px.unwrap_or(99.0) >= 12.0,
        "expected min_parallel_gap_px >= 12.0, got {:?}",
        report.min_parallel_gap_px
    );
}

/// Converging hub cross-corner arrival swap: when 4+ edges converge onto a hub whose
/// top face reaches `face_cap = 4`, an edge directly above must swap anchors across the
/// `Left <-> Top` corner with a leftmost incoming edge instead of crossing underneath it.
#[test]
fn converging_hub_swaps_cross_corner_arrival_anchors_to_eliminate_crossings() {
    let src = r#"
# @bebou routing: step
# @bebou flow: free
# @bebou pos upper.src_left: -260,0
# @bebou pos upper.src_mid: -80,0
# @bebou pos upper.src_right: 110,0
# @bebou pos upper.src_far1: 360,-20
# @bebou pos upper.src_far2: 360,120
# @bebou pos target_hub: 110,280

upper: Upstream {
  src_left: Left Source
  src_mid: Middle Source
  src_right: Direct Source
  src_far1: Far Top Source
  src_far2: Far Side Source
}

target_hub: Central Hub

upper.src_left -> target_hub: feed a
upper.src_mid -> target_hub: feed b
upper.src_right -> target_hub: feed c
upper.src_far1 -> target_hub: feed d
upper.src_far2 -> target_hub: feed e
"#;
    let eng = load_engine(src);
    let report = eng.cognitive_load();
    let (graph, _, routed, _) = eng.inspect();
    let direct_ei = graph
        .edges
        .iter()
        .position(|e| graph.leaves[e.from].id == "upper.src_right" && graph.leaves[e.to].id == "target_hub")
        .unwrap();
    let direct_e = &routed[direct_ei];

    assert_eq!(
        report.raw_crossings, 0,
        "expected 0 crossings on converging hub after cross-corner anchor swap, got {} (port_inv={}, pts={:?})",
        report.raw_crossings, report.port_order_inversions, direct_e.control_pts
    );
    assert_eq!(
        direct_e.t_side, Side::Top,
        "expected directly-above edge to arrive on Top face, got {:?} (pts={:?})",
        direct_e.t_side, direct_e.control_pts
    );
    assert!(
        direct_e.control_pts.len().saturating_sub(2) <= 1,
        "expected <= 1 bend on directly-above edge, got pts={:?}",
        direct_e.control_pts
    );
    assert_eq!(report.own_box_wrap_count, 0);
    assert_eq!(report.short_stub_count, 0);
}
