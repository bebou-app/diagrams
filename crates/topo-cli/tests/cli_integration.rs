use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::Value;

const BIN: &str = env!("CARGO_BIN_EXE_bebou-diagrams");

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "bebou-diagrams-cli-test-{}-{name}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp test dir");
        Self { path }
    }

    fn join(&self, rel: &str) -> PathBuf {
        self.path.join(rel)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn fixture_path(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../topo-core/tests/fixtures")
        .join(name)
}

fn run_cli(args: &[&str]) -> std::process::Output {
    Command::new(BIN)
        .args(args)
        .output()
        .expect("spawn bebou-diagrams")
}

fn ffprobe_json(path: &Path, extra_args: &[&str]) -> Value {
    let mut cmd = Command::new("ffprobe");
    cmd.args(["-v", "error", "-print_format", "json"]);
    cmd.args(extra_args);
    cmd.arg(path);
    let out = cmd.output().expect("spawn ffprobe");
    assert!(
        out.status.success(),
        "ffprobe failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("parse ffprobe JSON")
}

#[test]
fn svg_output_multi_cloud() {
    let tmp = TempDir::new("svg");
    let out = tmp.join("multi_cloud.svg");
    let fixture = fixture_path("01_multi_cloud.d2");

    let res = run_cli(&[
        fixture.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
        "--metrics-json",
    ]);
    assert!(
        res.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&res.stderr)
    );

    let svg = fs::read_to_string(&out).expect("read svg");
    assert!(svg.starts_with("<svg "), "missing <svg header");
    assert!(svg.trim_end().ends_with("</svg>"), "missing </svg> footer");
    assert!(svg.contains("AWS"), "SVG missing AWS label");
    assert!(svg.contains("topo-legend"), "SVG missing topo-legend");

    let metrics: Value = serde_json::from_slice(&res.stdout).expect("valid metrics JSON on stdout");
    assert_eq!(metrics["format"], "svg");
    assert!(metrics["nodes"].as_u64().unwrap() >= 13);
    assert!(metrics["edges"].as_u64().unwrap() >= 13);
    assert!(metrics["groups"].as_u64().unwrap() >= 4);
    assert!(metrics["bounds"].as_array().unwrap().len() == 4);
}

#[test]
fn png_auto_bounds_and_explicit_size() {
    let tmp = TempDir::new("png");
    let fixture = fixture_path("01_multi_cloud.d2");

    // Auto-bounds PNG
    let auto_out = tmp.join("auto.png");
    let res_auto = run_cli(&[fixture.to_str().unwrap(), "--out", auto_out.to_str().unwrap()]);
    assert!(
        res_auto.status.success(),
        "auto PNG stderr: {}",
        String::from_utf8_lossy(&res_auto.stderr)
    );
    let auto_bytes = fs::read(&auto_out).expect("read auto png");
    let auto_img = image::load_from_memory(&auto_bytes).expect("decode auto PNG");
    assert!(auto_img.width() > 300 && auto_img.height() > 200);

    // Explicit --size 1280x720 --scale 1
    let fixed_out = tmp.join("fixed.png");
    let res_fixed = run_cli(&[
        fixture.to_str().unwrap(),
        "--out",
        fixed_out.to_str().unwrap(),
        "--size",
        "1280x720",
        "--scale",
        "1",
    ]);
    assert!(
        res_fixed.status.success(),
        "fixed PNG stderr: {}",
        String::from_utf8_lossy(&res_fixed.stderr)
    );
    let fixed_bytes = fs::read(&fixed_out).expect("read fixed png");
    let fixed_img = image::load_from_memory(&fixed_bytes).expect("decode fixed PNG");
    assert_eq!(fixed_img.width(), 1280);
    assert_eq!(fixed_img.height(), 720);
}

#[test]
fn pdf_output_valid_signature() {
    let tmp = TempDir::new("pdf");
    let fixture = fixture_path("01_multi_cloud.d2");
    let out = tmp.join("multi_cloud.pdf");

    let res = run_cli(&[
        fixture.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
        "--scale",
        "2",
    ]);
    assert!(
        res.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&res.stderr)
    );
    let bytes = fs::read(&out).expect("read pdf");
    assert!(bytes.starts_with(b"%PDF-1.4\n"), "missing %PDF-1.4 header");
    assert!(bytes.ends_with(b"%%EOF"), "missing %%EOF trailer");
}

#[test]
fn mp4_all_intra_verified_with_ffprobe() {
    let tmp = TempDir::new("mp4");
    let fixture = fixture_path("01_multi_cloud.d2");
    let out = tmp.join("all_intra.mp4");

    let res = run_cli(&[
        fixture.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
        "--size",
        "640x360",
        "--duration",
        "0.5",
        "--fps",
        "30",
        "--all-intra",
    ]);
    let stderr = String::from_utf8_lossy(&res.stderr);
    assert!(res.status.success(), "stderr: {stderr}");
    assert!(stderr.contains("Rendered MP4 (640x360, 15 frames @ 30 fps"));

    let info = ffprobe_json(
        &out,
        &[
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=codec_name,width,height,r_frame_rate,nb_frames",
        ],
    );
    let stream = &info["streams"][0];
    assert_eq!(stream["codec_name"], "h264");
    assert_eq!(stream["width"], 640);
    assert_eq!(stream["height"], 360);
    assert_eq!(stream["r_frame_rate"], "30/1");
    assert_eq!(stream["nb_frames"], "15");

    let frames = ffprobe_json(
        &out,
        &[
            "-select_streams",
            "v:0",
            "-show_entries",
            "frame=key_frame,pict_type",
        ],
    );
    let frame_list = frames["frames"].as_array().expect("frames array");
    assert_eq!(frame_list.len(), 15);
    assert!(
        frame_list
            .iter()
            .all(|f| f["key_frame"] == 1 && f["pict_type"] == "I"),
        "expected all 15 frames to be I-frame keyframes: {frame_list:?}"
    );
}

#[test]
fn mp4_stages_lock_camera_verified_with_ffprobe() {
    let tmp = TempDir::new("stages");
    fs::write(tmp.join("s1.d2"), "client -> api: HTTPS\n").expect("write stage 1");
    fs::write(
        tmp.join("s2.d2"),
        "client -> api: HTTPS\napi -> db: SQL\napi -> cache: Redis\n",
    )
    .expect("write stage 2");
    let timeline = tmp.join("timeline.json");
    fs::write(
        &timeline,
        r#"{
  "lockCameraToFinal": true,
  "stages": [
    { "file": "s1.d2", "duration": 0.25, "settleTicks": 60 },
    { "file": "s2.d2", "duration": 0.25, "preservePositions": true, "settleTicks": 80 }
  ]
}"#,
    )
    .expect("write timeline.json");

    let out = tmp.join("reveal.mp4");
    let res = run_cli(&[
        "--stages",
        timeline.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
        "--size",
        "640x360",
        "--fps",
        "20",
        "--encoder",
        "x264",
    ]);
    assert!(
        res.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&res.stderr)
    );

    let info = ffprobe_json(
        &out,
        &[
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=codec_name,width,height,r_frame_rate,nb_frames",
        ],
    );
    let stream = &info["streams"][0];
    assert_eq!(stream["codec_name"], "h264");
    assert_eq!(stream["width"], 640);
    assert_eq!(stream["height"], 360);
    assert_eq!(stream["r_frame_rate"], "20/1");
    assert_eq!(stream["nb_frames"], "10");
}

#[test]
fn print_url_roundtrip_utf8_unicode() {
    let tmp = TempDir::new("url");
    let input = tmp.join("unicode.d2");
    let d2_source = "a: \"«Réseau» 東京 → Edge\"\nb: \"Sécurité 🔐\"\na -> b: \"TLS 1.3 · €\"\n";
    fs::write(&input, d2_source).expect("write unicode d2");

    let res = run_cli(&[
        input.to_str().unwrap(),
        "--print-url",
        "--theme",
        "darkops",
    ]);
    assert!(
        res.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&res.stderr)
    );
    let url = String::from_utf8(res.stdout).expect("utf8 stdout");
    let url = url.trim();
    let prefix = "https://diagrams.bebou.app/?theme=darkops#d2=";
    assert!(url.starts_with(prefix), "unexpected URL: {url}");
    let b64 = &url[prefix.len()..];
    let decoded = URL_SAFE_NO_PAD.decode(b64).expect("decode base64url");
    let decoded_str = String::from_utf8(decoded).expect("utf8 roundtrip");
    assert_eq!(decoded_str, d2_source);
}

#[test]
fn theme_darkops_fallback_applies() {
    let tmp = TempDir::new("darkops");
    let input = tmp.join("plain.d2");
    fs::write(&input, "app: Service\ndb: Postgres\napp -> db: SQL\n").expect("write plain d2");
    let out = tmp.join("dark.svg");

    let res = run_cli(&[
        input.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
        "--theme",
        "darkops",
    ]);
    assert!(
        res.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&res.stderr)
    );
    let svg = fs::read_to_string(&out).expect("read dark svg");
    assert!(svg.starts_with("<svg "));
    // darkops background is dark (#0F172A or #0B1120 — check background rect isn't white #FFFFFF / #FAFAFA)
    let first_rect = svg
        .lines()
        .find(|l| l.starts_with("<rect "))
        .unwrap_or_else(|| panic!("missing background rect in SVG:\n{}", &svg[..svg.len().min(400)]));
    assert!(
        first_rect.contains("fill=\"#0E1117\""),
        "expected darkops dark background #0E1117, got: {first_rect}"
    );
}

#[test]
fn minimal_cards_suppresses_generic_subtitles_keeps_stereotypes() {
    let tmp = TempDir::new("minimal_cards");
    let input = tmp.join("cards.d2");
    fs::write(
        &input,
        r#"
doc_node: Spec Doc { icon: agent/doc }
custom_node: Auth API { shape: component; stereotype: "gateway" }
doc_node -> custom_node: calls
"#,
    )
    .expect("write d2");

    let full_svg = tmp.join("full.svg");
    let min_svg = tmp.join("min.svg");
    let r_full = run_cli(&[input.to_str().unwrap(), "--out", full_svg.to_str().unwrap()]);
    assert!(r_full.status.success(), "{}", String::from_utf8_lossy(&r_full.stderr));
    let r_min = run_cli(&[
        input.to_str().unwrap(),
        "--out",
        min_svg.to_str().unwrap(),
        "--minimal-cards",
    ]);
    assert!(r_min.status.success(), "{}", String::from_utf8_lossy(&r_min.stderr));

    let full = fs::read_to_string(&full_svg).expect("read full svg");
    let min = fs::read_to_string(&min_svg).expect("read min svg");
    assert!(full.contains("Agent · doc"), "expected default subtitle in full SVG");
    assert!(!min.contains("Agent · doc"), "expected generic subtitle suppressed in minimal SVG");
    assert!(min.contains("Spec Doc"), "title must remain");
    assert!(min.contains("Auth API"), "title must remain");
    assert!(min.contains("«gateway»"), "custom stereotype must remain");
}

#[test]
fn focus_dims_non_matching_class_and_group_elements() {
    let tmp = TempDir::new("focus");
    let input = tmp.join("focus.d2");
    fs::write(
        &input,
        r##"
classes: {
  delegates: { stroke: "#2563EB" }
  symlink: { stroke: "#64748B" }
}
alpha: "Alpha Group" {
  a1: Agent A
  a2: Agent B
  a1 -> a2: task { class: delegates }
}
beta: "Beta Group" {
  b1: Worker X
  b2: Worker Y
  b1 -> b2: link { class: symlink; style.stroke-dash: 4 }
}
"##,
    )
    .expect("write d2");

    let by_class_svg = tmp.join("focus_class.svg");
    let r1 = run_cli(&[
        input.to_str().unwrap(),
        "--out",
        by_class_svg.to_str().unwrap(),
        "--focus",
        "delegates",
    ]);
    assert!(r1.status.success(), "{}", String::from_utf8_lossy(&r1.stderr));
    let s1 = fs::read_to_string(&by_class_svg).expect("read focus class svg");
    assert!(
        s1.contains(r#"opacity="0.15""#),
        "expected non-matching elements dimmed to opacity=0.15"
    );
    assert!(s1.contains("Agent A") && s1.contains("task"));

    let by_group_svg = tmp.join("focus_group.svg");
    let r2 = run_cli(&[
        input.to_str().unwrap(),
        "--out",
        by_group_svg.to_str().unwrap(),
        "--focus",
        "beta",
    ]);
    assert!(r2.status.success(), "{}", String::from_utf8_lossy(&r2.stderr));
    let s2 = fs::read_to_string(&by_group_svg).expect("read focus group svg");
    assert!(
        s2.contains(r#"opacity="0.15""#),
        "expected non-matching alpha group dimmed to opacity=0.15"
    );
    assert!(s2.contains("Worker X") && s2.contains("Worker Y"));
}

#[test]
fn detail_macro_collapses_groups_and_aggregates_edges() {
    let tmp = TempDir::new("macro");
    let fixture = fixture_path("01_multi_cloud.d2");
    let full_svg = tmp.join("full.svg");
    let macro_svg = tmp.join("macro.svg");

    let r_full = run_cli(&[
        fixture.to_str().unwrap(),
        "--out",
        full_svg.to_str().unwrap(),
        "--metrics-json",
    ]);
    assert!(r_full.status.success(), "{}", String::from_utf8_lossy(&r_full.stderr));
    let m_full: Value = serde_json::from_slice(&r_full.stdout).expect("parse full metrics");

    let r_macro = run_cli(&[
        fixture.to_str().unwrap(),
        "--out",
        macro_svg.to_str().unwrap(),
        "--detail",
        "macro",
        "--metrics-json",
    ]);
    assert!(r_macro.status.success(), "{}", String::from_utf8_lossy(&r_macro.stderr));
    let m_macro: Value = serde_json::from_slice(&r_macro.stdout).expect("parse macro metrics");

    assert_eq!(m_macro["groups"].as_u64().unwrap(), 0, "macro view must collapse groups");
    assert!(
        m_macro["nodes"].as_u64().unwrap() < m_full["nodes"].as_u64().unwrap(),
        "macro view must have fewer nodes than full view"
    );
    assert!(
        m_macro["edges"].as_u64().unwrap() <= m_full["edges"].as_u64().unwrap(),
        "macro view must aggregate edges"
    );
    let svg = fs::read_to_string(&macro_svg).expect("read macro svg");
    assert!(svg.contains("node"), "macro summary cards must display node counts");
}

#[test]
fn collapse_labels_consolidates_repeated_sibling_fan_in() {
    let tmp = TempDir::new("collapse_labels");
    let input = tmp.join("fanin.d2");
    fs::write(
        &input,
        r#"
s1: Repo 1
s2: Repo 2
s3: Repo 3
s4: Repo 4
ci: Deploy Hub
s1 -> ci: deploy.yml
s2 -> ci: deploy.yml
s3 -> ci: deploy.yml
s4 -> ci: deploy.yml
"#,
    )
    .expect("write d2");

    let raw_svg = tmp.join("raw.svg");
    let col_svg = tmp.join("collapsed.svg");
    let r_raw = run_cli(&[input.to_str().unwrap(), "--out", raw_svg.to_str().unwrap()]);
    assert!(r_raw.status.success(), "{}", String::from_utf8_lossy(&r_raw.stderr));
    let r_col = run_cli(&[
        input.to_str().unwrap(),
        "--out",
        col_svg.to_str().unwrap(),
        "--collapse-labels",
    ]);
    assert!(r_col.status.success(), "{}", String::from_utf8_lossy(&r_col.stderr));

    let raw = fs::read_to_string(&raw_svg).expect("read raw svg");
    let col = fs::read_to_string(&col_svg).expect("read collapsed svg");
    assert_eq!(raw.matches(">deploy.yml<").count(), 4, "expected 4 duplicate labels without flag");
    assert!(col.contains("deploy.yml (×4)"), "expected consolidated badge with (×4)");
    assert_eq!(col.matches("deploy.yml").count(), 1, "expected only 1 deploy.yml label pill");
}

#[test]
fn line_jump_hop_arcs_rendered_in_svg_and_png() {
    let tmp = TempDir::new("jumps");
    let fixture = fixture_path("16_crossing_stress.d2");
    let svg_out = tmp.join("cross.svg");
    let png_out = tmp.join("cross.png");

    let r_svg = run_cli(&[fixture.to_str().unwrap(), "--out", svg_out.to_str().unwrap()]);
    assert!(r_svg.status.success(), "{}", String::from_utf8_lossy(&r_svg.stderr));
    let svg = fs::read_to_string(&svg_out).expect("read svg");
    assert!(
        svg.contains(r#"class="topo-edge-jumps""#) && svg.contains("A6.0 6.0 0 0 1"),
        "expected line-jump hop arcs in SVG for 16_crossing_stress.d2"
    );

    let r_png = run_cli(&[
        fixture.to_str().unwrap(),
        "--out",
        png_out.to_str().unwrap(),
        "--scale",
        "1",
    ]);
    assert!(r_png.status.success(), "{}", String::from_utf8_lossy(&r_png.stderr));
    let png_bytes = fs::read(&png_out).expect("read png");
    let img = image::load_from_memory(&png_bytes).expect("decode png");
    assert!(img.width() > 200 && img.height() > 150);
}

#[test]
fn help_and_version_output_are_structured_and_clean() {
    let help = run_cli(&["--help"]);
    assert!(
        help.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&help.stderr)
    );
    let stdout = String::from_utf8(help.stdout).expect("utf8 --help output");

    for section in [
        "Usage: bebou-diagrams",
        "Input & Output:",
        "Layout & Visual Declutter:",
        "Video & Motion (MP4):",
        "Inspection & Sharing:",
        "EXAMPLES:",
    ] {
        assert!(
            stdout.contains(section),
            "--help missing section {section:?}:\n{stdout}"
        );
    }

    for flag in [
        "--out",
        "--size",
        "--scale",
        "--theme",
        "--minimal-cards",
        "--collapse-labels",
        "--focus",
        "--detail",
        "--fps",
        "--duration",
        "--all-intra",
        "--encoder",
        "--stages",
        "--print-url",
        "--metrics-json",
    ] {
        assert!(
            stdout.contains(flag),
            "--help missing flag {flag:?}:\n{stdout}"
        );
    }

    assert!(
        stdout.contains("# @bebou <key>: <value>"),
        "--help missing D2 @bebou colon syntax"
    );
    assert!(
        stdout.contains("%% @bebou <key>: <value>"),
        "--help missing Mermaid @bebou colon syntax"
    );
    assert!(
        stdout.contains("https://diagrams.bebou.app"),
        "--help missing docs URL"
    );

    let ver = run_cli(&["--version"]);
    assert!(
        ver.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&ver.stderr)
    );
    let ver_str = String::from_utf8(ver.stdout).expect("utf8 --version output");
    let expected = format!("bebou-diagrams {}", env!("CARGO_PKG_VERSION"));
    assert_eq!(ver_str.trim(), expected);
}
