//! Camera framing, coordinate transforms, zooming, and pointer hit-testing.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Camera {
    pub x: f32,
    pub y: f32,
    pub zoom: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            zoom: 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FitCameraOptions {
    pub padding: Option<f32>,
    pub pad_top: Option<f32>,
    pub pad_bottom: Option<f32>,
    pub pad_side: Option<f32>,
    pub min_zoom: Option<f32>,
    pub max_zoom: Option<f32>,
}

/// Compute a camera centered on `bounds = [min_x, min_y, max_x, max_y]` fitting `(viewport_w, viewport_h)`.
pub fn compute_fit_camera(
    bounds: [f32; 4],
    viewport_w: f32,
    viewport_h: f32,
    opts: &FitCameraOptions,
) -> Camera {
    let [min_x, min_y, max_x, max_y] = bounds;
    let bw = (max_x - min_x).max(120.0);
    let bh = (max_y - min_y).max(100.0);
    let base_pad = opts.padding;
    let pad_top = opts.pad_top.or(base_pad).unwrap_or(28.0);
    let pad_bottom = opts.pad_bottom.or(base_pad).unwrap_or(56.0);
    let pad_side = opts.pad_side.or(base_pad).unwrap_or(36.0);
    let min_zoom = opts.min_zoom.unwrap_or(0.15);
    let max_zoom = opts.max_zoom.unwrap_or(1.22);

    let avail_w = (viewport_w - pad_side * 2.0).max(80.0);
    let avail_h = (viewport_h - pad_top - pad_bottom).max(80.0);
    let zoom = (avail_w / bw).min(avail_h / bh).clamp(min_zoom, max_zoom);
    Camera {
        x: (min_x + max_x) * 0.5,
        y: (min_y + max_y) * 0.5 - ((pad_top - pad_bottom) * 0.5) / zoom,
        zoom,
    }
}

#[inline]
pub fn screen_to_world(
    cam: &Camera,
    viewport_w: f32,
    viewport_h: f32,
    sx: f32,
    sy: f32,
) -> (f32, f32) {
    (
        (sx - viewport_w * 0.5) / cam.zoom + cam.x,
        (sy - viewport_h * 0.5) / cam.zoom + cam.y,
    )
}

#[inline]
pub fn world_to_screen(
    cam: &Camera,
    viewport_w: f32,
    viewport_h: f32,
    wx: f32,
    wy: f32,
) -> (f32, f32) {
    (
        (wx - cam.x) * cam.zoom + viewport_w * 0.5,
        (wy - cam.y) * cam.zoom + viewport_h * 0.5,
    )
}

/// Zoom camera around screen point `(sx, sy)` keeping the world point under cursor fixed.
pub fn zoom_at(
    cam: &mut Camera,
    viewport_w: f32,
    viewport_h: f32,
    sx: f32,
    sy: f32,
    factor: f32,
    min_zoom: f32,
    max_zoom: f32,
) {
    let (bx, by) = screen_to_world(cam, viewport_w, viewport_h, sx, sy);
    cam.zoom = (cam.zoom * factor).clamp(min_zoom, max_zoom);
    let (ax, ay) = screen_to_world(cam, viewport_w, viewport_h, sx, sy);
    cam.x += bx - ax;
    cam.y += by - ay;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitTarget {
    Node(usize),
    Group(usize),
}

/// Hit-test flat engine buffers (`nodes = [x, y, w, h, pinned]*N`, `groups = [min_x, min_y, max_x, max_y, depth]*G`).
pub fn hit_test(nodes_buf: &[f32], groups_buf: &[f32], wx: f32, wy: f32) -> Option<HitTarget> {
    let n = nodes_buf.len() / 5;
    for i in (0..n).rev() {
        let b = i * 5;
        let x = nodes_buf[b];
        let y = nodes_buf[b + 1];
        let hw = nodes_buf[b + 2] * 0.5;
        let hh = nodes_buf[b + 3] * 0.5;
        if wx >= x - hw && wx <= x + hw && wy >= y - hh && wy <= y + hh {
            return Some(HitTarget::Node(i));
        }
    }
    let g = groups_buf.len() / 5;
    for gi in 0..g {
        let b = gi * 5;
        let min_x = groups_buf[b];
        let min_y = groups_buf[b + 1];
        let max_x = groups_buf[b + 2];
        if wx >= min_x && wx <= max_x && wy >= min_y - 10.0 && wy <= min_y + 34.0 {
            return Some(HitTarget::Group(gi));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_fit_zoom_and_hit_test() {
        let cam = compute_fit_camera(
            [0.0, 0.0, 800.0, 400.0],
            1600.0,
            900.0,
            &FitCameraOptions {
                padding: Some(40.0),
                ..Default::default()
            },
        );
        assert!((cam.x - 400.0).abs() < 1e-3);
        assert!((cam.y - 200.0).abs() < 1e-3);
        assert!((cam.zoom - 1.22).abs() < 1e-3);

        let mut zoomed = cam;
        let (wx0, wy0) = screen_to_world(&zoomed, 1600.0, 900.0, 620.0, 310.0);
        zoom_at(&mut zoomed, 1600.0, 900.0, 620.0, 310.0, 1.5, 0.15, 2.6);
        let (wx1, wy1) = screen_to_world(&zoomed, 1600.0, 900.0, 620.0, 310.0);
        assert!((wx0 - wx1).abs() < 1e-2);
        assert!((wy0 - wy1).abs() < 1e-2);

        let nodes = [100.0, 100.0, 160.0, 54.0, 0.0, 140.0, 100.0, 160.0, 54.0, 0.0];
        let groups = [0.0, 0.0, 300.0, 200.0, 0.0];
        assert_eq!(hit_test(&nodes, &groups, 140.0, 100.0), Some(HitTarget::Node(1)));
        assert_eq!(hit_test(&nodes, &groups, 30.0, 100.0), Some(HitTarget::Node(0)));
        assert_eq!(hit_test(&nodes, &groups, 10.0, 10.0), Some(HitTarget::Group(0)));
        assert_eq!(hit_test(&nodes, &groups, 500.0, 500.0), None);
    }
}
