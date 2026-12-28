//! Obstacle geometry for text flow: which horizontal intervals of a text band
//! remain free around circular photos and rectangular figures.

/// Breathing room kept between an obstacle and the text.
pub const PHOTO_MARGIN: f64 = 18.0;
/// Side gaps narrower than this are not used.
pub const MIN_LINE_WIDTH: f64 = 64.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub left: f64,
    pub right: f64,
    pub top: f64,
    pub bottom: f64,
}

impl Rect {
    pub fn width(&self) -> f64 {
        self.right - self.left
    }
    pub fn height(&self) -> f64 {
        self.bottom - self.top
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Obstacle {
    Circle { cx: f64, cy: f64, radius: f64 },
    Rect(Rect),
}

/// JS `Math.round` (ties toward +∞).
fn js_round(x: f64) -> i64 {
    (x + 0.5).floor() as i64
}

impl Obstacle {
    fn top(&self) -> f64 {
        match *self {
            Obstacle::Circle { cy, radius, .. } => cy - radius,
            Obstacle::Rect(r) => r.top,
        }
    }

    /// Bottom edge including the margin.
    pub fn bottom_with_margin(&self) -> f64 {
        match *self {
            Obstacle::Circle { cy, radius, .. } => cy + radius + PHOTO_MARGIN,
            Obstacle::Rect(r) => r.bottom + PHOTO_MARGIN,
        }
    }

    pub fn shifted(self, dx: f64, dy: f64) -> Self {
        match self {
            Obstacle::Circle { cx, cy, radius } => Obstacle::Circle { cx: cx + dx, cy: cy + dy, radius },
            Obstacle::Rect(r) => Obstacle::Rect(Rect { left: r.left + dx, right: r.right + dx, top: r.top + dy, bottom: r.bottom + dy }),
        }
    }

    /// Rounded geometry, so layout is skipped only when nothing moved.
    pub fn key(&self) -> [i64; 4] {
        match *self {
            Obstacle::Circle { cx, cy, radius } => [js_round(cx), js_round(cy), js_round(radius), i64::MIN],
            Obstacle::Rect(r) => [r.left, r.right, r.top, r.bottom].map(|n| js_round(n * 10.0)),
        }
    }
}

/// `obstaclesRelTo`: obstacles in `block`-relative coordinates. `shapes` are
/// document rects with `true` for rectangles (else the inscribed circle).
/// Returns nothing when no obstacle reaches the block's first
/// `max(height, min_height)` pixels: below that it cannot affect layout.
pub fn relative_obstacles(block: Rect, shapes: impl IntoIterator<Item = (bool, Rect)>, min_height: f64) -> Vec<Obstacle> {
    let m = PHOTO_MARGIN;
    let out: Vec<Obstacle> = shapes
        .into_iter()
        .filter(|(_, r)| r.width() > 0.0 && r.height() > 0.0)
        .filter(|(_, r)| !(r.bottom + m <= block.top || r.right + m <= block.left || r.left - m >= block.right))
        .map(|(is_rect, r)| {
            let r = Rect { left: r.left - block.left, right: r.right - block.left, top: r.top - block.top, bottom: r.bottom - block.top };
            if is_rect {
                Obstacle::Rect(r)
            } else {
                Obstacle::Circle { cx: (r.left + r.right) / 2.0, cy: (r.top + r.bottom) / 2.0, radius: r.width().min(r.height()) / 2.0 }
            }
        })
        .collect();
    let limit = block.height().max(min_height);
    if out.iter().any(|o| o.top() - m < limit) { out } else { Vec::new() }
}

/// `buildSegmentsFn`: free `(x, width)` intervals of the band
/// `[y, y + band_height)` within `[0, col_width]`, in reading order. Gaps
/// narrower than `min_gap` are dropped; a fully blocked band yields none.
pub fn free_segments(col_width: f64, obstacles: &[Obstacle], y: f64, band_height: f64, min_gap: f64, out: &mut Vec<(f64, f64)>) {
    out.clear();
    let bottom = y + band_height;
    let mut excludes: Vec<(f64, f64)> = Vec::new();
    for o in obstacles {
        match *o {
            Obstacle::Rect(r) => {
                if bottom <= r.top - PHOTO_MARGIN || y >= r.bottom + PHOTO_MARGIN {
                    continue;
                }
                let (left, right) = ((r.left - PHOTO_MARGIN).max(0.0), (r.right + PHOTO_MARGIN).min(col_width));
                if right > left {
                    excludes.push((left, right));
                }
            }
            Obstacle::Circle { cx, cy, radius } => {
                if radius <= 0.0 {
                    continue;
                }
                let r = radius + PHOTO_MARGIN;
                let dy = if cy < y { y - cy } else if cy > bottom { cy - bottom } else { 0.0 };
                if dy >= r {
                    continue;
                }
                let half = (r * r - dy * dy).sqrt();
                let (left, right) = (cx - half, cx + half);
                if right <= 0.0 || left >= col_width {
                    continue;
                }
                excludes.push((left.max(0.0), right.min(col_width)));
            }
        }
    }
    if excludes.is_empty() {
        out.push((0.0, col_width));
        return;
    }
    excludes.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut cursor = 0.0f64;
    let mut merged: Option<(f64, f64)> = None;
    let mut emit = |(l, r): (f64, f64), cursor: &mut f64| {
        if l - *cursor >= min_gap {
            out.push((*cursor, l - *cursor));
        }
        if r > *cursor {
            *cursor = r;
        }
    };
    for (l, r) in excludes {
        merged = match merged {
            Some((ml, mr)) if l <= mr => Some((ml, mr.max(r))),
            Some(m) => {
                emit(m, &mut cursor);
                Some((l, r))
            }
            None => Some((l, r)),
        };
    }
    emit(merged.unwrap(), &mut cursor);
    if col_width - cursor >= min_gap {
        out.push((cursor, col_width - cursor));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn segs(obstacles: &[Obstacle], y: f64, min_gap: f64) -> Vec<(f64, f64)> {
        let mut out = Vec::new();
        free_segments(600.0, obstacles, y, 20.0, min_gap, &mut out);
        out
    }

    fn circle(cx: f64, cy: f64, radius: f64) -> Obstacle {
        Obstacle::Circle { cx, cy, radius }
    }

    #[test]
    fn full_width_without_obstacles() {
        assert_eq!(segs(&[], 0.0, 64.0), [(0.0, 600.0)]);
        assert_eq!(segs(&[circle(300.0, 500.0, 50.0)], 0.0, 64.0), [(0.0, 600.0)]);
    }

    #[test]
    fn circle_splits_band() {
        // Band covers the circle's center row: excluded [232, 368].
        assert_eq!(segs(&[circle(300.0, 10.0, 50.0)], 0.0, 64.0), [(0.0, 232.0), (368.0, 232.0)]);
    }

    #[test]
    fn overlapping_circles_merge() {
        let s = segs(&[circle(250.0, 10.0, 50.0), circle(330.0, 10.0, 50.0)], 0.0, 64.0);
        assert_eq!(s, [(0.0, 182.0), (398.0, 202.0)]);
    }

    #[test]
    fn two_gaps_between_obstacles_and_min_gap() {
        let s = segs(&[circle(100.0, 10.0, 30.0), circle(500.0, 10.0, 30.0)], 0.0, 64.0);
        assert_eq!(s, [(148.0, 304.0)]);
        let s = segs(&[circle(100.0, 10.0, 30.0), circle(500.0, 10.0, 30.0)], 0.0, 10.0);
        assert_eq!(s, [(0.0, 52.0), (148.0, 304.0), (548.0, 52.0)]);
    }

    #[test]
    fn blocked_band_and_rect_clamp() {
        let wide = Obstacle::Rect(Rect { left: -50.0, right: 700.0, top: 0.0, bottom: 100.0 });
        assert!(segs(&[wide], 10.0, 64.0).is_empty());
        let rect = Obstacle::Rect(Rect { left: -10.0, right: 100.0, top: 0.0, bottom: 100.0 });
        assert_eq!(segs(&[rect], 10.0, 64.0), [(118.0, 482.0)]);
        assert_eq!(segs(&[rect], 118.0, 64.0), [(0.0, 600.0)]);
    }

    #[test]
    fn relative_filters() {
        let block = Rect { left: 100.0, right: 700.0, top: 200.0, bottom: 300.0 };
        let above = (false, Rect { left: 100.0, right: 200.0, top: 0.0, bottom: 150.0 });
        let inside = (false, Rect { left: 150.0, right: 250.0, top: 250.0, bottom: 350.0 });
        let below = (true, Rect { left: 150.0, right: 250.0, top: 900.0, bottom: 950.0 });
        assert!(relative_obstacles(block, [above], 0.0).is_empty());
        assert!(relative_obstacles(block, [below], 0.0).is_empty());
        assert_eq!(relative_obstacles(block, [below], f64::INFINITY).len(), 1);
        let rel = relative_obstacles(block, [inside, below], 0.0);
        assert_eq!(rel[0], circle(100.0, 100.0, 50.0));
        assert_eq!(rel.len(), 2);
    }
}
