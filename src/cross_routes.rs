use objc2_foundation::{NSPoint, NSRect};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap, HashMap};

pub type Segment = (NSPoint, NSPoint);

pub fn network(
    target: (i64, NSRect),
    sources: &[(i64, NSRect, bool)],
    obstacles: &[(i64, NSRect)],
) -> (Vec<Segment>, Option<NSPoint>) {
    let (target_id, end) = target;
    let vertical = end.size.height > end.size.width;
    let common_stem = !vertical
        && !sources.is_empty()
        && sources
            .iter()
            .all(|(_, b, _)| right(*b) < end.origin.x - 12.0);
    let junction = common_stem.then(|| {
        let furthest = sources
            .iter()
            .map(|(_, b, _)| right(*b))
            .fold(0.0, f64::max);
        NSPoint::new((end.origin.x - 24.0).min(furthest + 24.0), middle_y(end))
    });
    let mut pieces = Vec::new();
    for &(source_id, start, children) in sources {
        if start == end {
            continue;
        }
        let request = Route {
            start,
            end,
            source_id,
            target_id,
            obstacles,
        };
        let mut path = initial(start, end, vertical, junction, children);
        if path.is_empty() || !request.clear(&path) {
            path = request.fallback(children).unwrap_or_default();
        }
        pieces.extend(
            path.windows(2)
                .filter(|p| p[0] != p[1])
                .map(|p| (p[0], p[1])),
        );
    }
    (merge(pieces), junction)
}

fn initial(
    start: NSRect,
    end: NSRect,
    vertical: bool,
    junction: Option<NSPoint>,
    children: bool,
) -> Vec<NSPoint> {
    let sy = middle_y(start);
    let ty = middle_y(end);
    if let Some(join) = junction {
        let y = departure(start, end, children);
        return vec![
            NSPoint::new(right(start), y),
            NSPoint::new(join.x, y),
            join,
            NSPoint::new(end.origin.x, join.y),
        ];
    }
    if vertical && right(start) <= end.origin.x {
        let x = end.origin.x + end.size.width / 2.0;
        if bottom(start) <= end.origin.y {
            return vec![
                NSPoint::new(right(start), sy),
                NSPoint::new(x, sy),
                NSPoint::new(x, end.origin.y),
            ];
        }
        if start.origin.y >= bottom(end) {
            return vec![
                NSPoint::new(right(start), sy),
                NSPoint::new(x, sy),
                NSPoint::new(x, bottom(end)),
            ];
        }
        let y = ((start.origin.y + 10.0).max(end.origin.y)
            + (bottom(start) - 10.0).min(bottom(end)))
            / 2.0;
        return vec![NSPoint::new(right(start), y), NSPoint::new(end.origin.x, y)];
    }
    let left = start.origin.x.max(end.origin.x);
    let right_edge = right(start).min(right(end));
    let below = sy < ty;
    if right_edge - left >= 28.0 && (bottom(start) <= end.origin.y || bottom(end) <= start.origin.y)
    {
        let x = (end.origin.x + end.size.width / 2.0).clamp(left + 12.0, right_edge - 12.0);
        return vec![
            NSPoint::new(x, if below { bottom(start) } else { start.origin.y }),
            NSPoint::new(x, if below { end.origin.y } else { bottom(end) }),
        ];
    }
    Vec::new()
}

struct Route<'a> {
    start: NSRect,
    end: NSRect,
    source_id: i64,
    target_id: i64,
    obstacles: &'a [(i64, NSRect)],
}

impl Route<'_> {
    fn clear(&self, points: &[NSPoint]) -> bool {
        points.windows(2).all(|pair| {
            !self.obstacles.iter().any(|&(id, b)| {
                let margin = if id == self.source_id || id == self.target_id {
                    0.0
                } else {
                    4.0
                };
                hits(pair[0], pair[1], b, margin)
            })
        })
    }

    fn fallback(&self, children: bool) -> Option<Vec<NSPoint>> {
        let y = middle_y(self.start);
        let dy = middle_y(self.end) - y;
        let preferred = if dy.abs() > self.start.size.height {
            if dy > 0.0 { 1 } else { 3 }
        } else {
            0
        };
        let mut pairs = Vec::new();
        for from in [0, 1, 3, 2] {
            let a = port(
                self.start,
                from,
                (from == 0 && children).then(|| departure(self.start, self.end, true)),
            );
            for to in [2, 3, 1, 0] {
                let b = port(self.end, to, None);
                let bias = if from == 2 { 90.0 } else { 0.0 }
                    + if to == 0 { 48.0 } else { 0.0 }
                    + if from != preferred { 16.0 } else { 0.0 };
                pairs.push((a, b, bias));
            }
        }
        pairs.sort_by(|(a, b, bias), (c, d, other)| {
            (distance(a.0, b.0) + bias).total_cmp(&(distance(c.0, d.0) + other))
        });
        let mut best = None;
        let mut best_cost = f64::INFINITY;
        for &((at, out), (end, exit), bias) in &pairs {
            let axes = |a: f64, b: f64| [a, b, (a + b) / 2.0, a.min(b) - 24.0, a.max(b) + 24.0];
            let routes = axes(out.x, exit.x)
                .map(|x| [NSPoint::new(x, out.y), NSPoint::new(x, exit.y)])
                .into_iter()
                .chain(
                    axes(out.y, exit.y).map(|y| [NSPoint::new(out.x, y), NSPoint::new(exit.x, y)]),
                );
            for [first, second] in routes {
                let route = simplify([at, out, first, second, exit, end]);
                let cost = route.windows(2).map(|p| distance(p[0], p[1])).sum::<f64>()
                    + 24.0 * route.len().saturating_sub(2) as f64
                    + bias;
                if cost < best_cost && self.clear(&route) {
                    best = Some(route);
                    best_cost = cost;
                }
            }
        }
        if best.is_some() {
            return best;
        }
        pairs.into_iter().find_map(|((a, out), (b, exit), _)| {
            let path = self.grid_route(out, exit)?;
            let path = simplify(std::iter::once(a).chain(path).chain(std::iter::once(b)));
            self.clear(&path).then_some(path)
        })
    }

    fn grid_route(&self, a: NSPoint, b: NSPoint) -> Option<Vec<NSPoint>> {
        let left = a.x.min(b.x) - 296.0;
        let right_edge = a.x.max(b.x) + 296.0;
        let top = a.y.min(b.y) - 120.0;
        let low = a.y.max(b.y) + 120.0;
        let nearby = self
            .obstacles
            .iter()
            .copied()
            .filter(|&(_, rect)| {
                rect.origin.x < right_edge
                    && right(rect) > left
                    && rect.origin.y < low
                    && bottom(rect) > top
            })
            .collect::<Vec<_>>();
        let mut xs = vec![a.x, b.x, left, right_edge];
        let mut ys = vec![a.y, b.y, top, low];
        for &(_, rect) in &nearby {
            xs.extend([rect.origin.x - 6.0, right(rect) + 6.0]);
            ys.extend([rect.origin.y - 6.0, bottom(rect) + 6.0]);
        }
        xs.sort_by(f64::total_cmp);
        xs.dedup();
        ys.sort_by(f64::total_cmp);
        ys.dedup();
        let width = xs.len();
        let count = width * ys.len();
        if count > 60_000 {
            return None;
        }
        let index = |p: NSPoint| {
            Some(ys.iter().position(|&y| y == p.y)? * width + xs.iter().position(|&x| x == p.x)?)
        };
        let start = index(a)? * 2;
        let goal = index(b)?;
        let mut costs = vec![f64::INFINITY; count * 2];
        let mut prev = vec![usize::MAX; count * 2];
        let mut pending = BinaryHeap::new();
        let mut blocked = HashMap::new();
        pending.push(Queue(start, distance(a, b)));
        costs[start] = 0.0;
        while let Some(Queue(node, allowed)) = pending.pop() {
            let (cell, axis) = (node / 2, node % 2);
            let (x, y) = (cell % width, cell / width);
            let p = NSPoint::new(xs[x], ys[y]);
            if allowed > costs[node] + distance(p, b) {
                continue;
            }
            if cell == goal {
                let mut path = Vec::new();
                let mut current = node;
                while current != usize::MAX {
                    let cell = current / 2;
                    path.push(NSPoint::new(xs[cell % width], ys[cell / width]));
                    current = prev[current];
                }
                path.reverse();
                return Some(simplify(path));
            }
            for (nx, ny, new_axis) in [
                (x.wrapping_sub(1), y, 0),
                (x + 1, y, 0),
                (x, y.wrapping_sub(1), 1),
                (x, y + 1, 1),
            ] {
                if nx >= width || ny >= ys.len() {
                    continue;
                }
                let next_cell = ny * width + nx;
                let next = next_cell * 2 + new_axis;
                let q = NSPoint::new(xs[nx], ys[ny]);
                if *blocked
                    .entry((cell.min(next_cell), cell.max(next_cell)))
                    .or_insert_with(|| {
                        nearby.iter().any(|&(id, r)| {
                            hits(
                                p,
                                q,
                                r,
                                if id == self.source_id || id == self.target_id {
                                    0.0
                                } else {
                                    4.0
                                },
                            )
                        })
                    })
                {
                    continue;
                }
                let cost = costs[node] + distance(p, q) + if axis == new_axis { 0.0 } else { 24.0 };
                if cost >= costs[next] {
                    continue;
                }
                prev[next] = node;
                costs[next] = cost;
                pending.push(Queue(next, cost + distance(q, b)));
            }
        }
        None
    }
}

#[derive(Clone, Copy)]
struct Queue(usize, f64);
impl PartialEq for Queue {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0 && self.1.total_cmp(&other.1) == Ordering::Equal
    }
}
impl Eq for Queue {}
impl PartialOrd for Queue {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Queue {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .1
            .total_cmp(&self.1)
            .then_with(|| other.0.cmp(&self.0))
    }
}

fn port(box_: NSRect, side: usize, along: Option<f64>) -> (NSPoint, NSPoint) {
    let y = along.unwrap_or_else(|| middle_y(box_));
    let x = along.unwrap_or(box_.origin.x + box_.size.width / 2.0);
    match side {
        0 => (
            NSPoint::new(right(box_), y),
            NSPoint::new(right(box_) + 6.0, y),
        ),
        1 => (
            NSPoint::new(x, bottom(box_)),
            NSPoint::new(x, bottom(box_) + 6.0),
        ),
        2 => (
            NSPoint::new(box_.origin.x, y),
            NSPoint::new(box_.origin.x - 6.0, y),
        ),
        _ => (
            NSPoint::new(x, box_.origin.y),
            NSPoint::new(x, box_.origin.y - 6.0),
        ),
    }
}

fn merge(lines: Vec<Segment>) -> Vec<Segment> {
    let mut spans = BTreeMap::<(bool, u64), Vec<(f64, f64)>>::new();
    for (from, to) in lines {
        let vertical = from.x == to.x;
        let (fixed, a, b) = if vertical {
            (from.x, from.y, to.y)
        } else {
            (from.y, from.x, to.x)
        };
        spans
            .entry((vertical, fixed.to_bits()))
            .or_default()
            .push((a.min(b), a.max(b)));
    }
    spans
        .into_iter()
        .flat_map(|((vertical, fixed), mut spans)| {
            spans.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut intervals: Vec<(f64, f64)> = Vec::new();
            for (start, end) in spans {
                if let Some(last) = intervals.last_mut()
                    && start <= last.1
                {
                    last.1 = last.1.max(end);
                } else {
                    intervals.push((start, end));
                }
            }
            let fixed = f64::from_bits(fixed);
            intervals.into_iter().map(move |(start, end)| {
                if vertical {
                    (NSPoint::new(fixed, start), NSPoint::new(fixed, end))
                } else {
                    (NSPoint::new(start, fixed), NSPoint::new(end, fixed))
                }
            })
        })
        .collect()
}

fn simplify(points: impl IntoIterator<Item = NSPoint>) -> Vec<NSPoint> {
    let mut result = Vec::new();
    for p in points {
        if result.last() == Some(&p) {
            continue;
        }
        while let [.., a, b] = result.as_slice() {
            if (a.x == b.x && b.x == p.x && (b.y - a.y) * (p.y - b.y) >= 0.0)
                || (a.y == b.y && b.y == p.y && (b.x - a.x) * (p.x - b.x) >= 0.0)
            {
                result.pop();
            } else {
                break;
            }
        }
        result.push(p);
    }
    result
}

fn hits(a: NSPoint, b: NSPoint, r: NSRect, pad: f64) -> bool {
    let (x, y) = (r.origin.x - pad + 0.001, r.origin.y - pad + 0.001);
    let (right_edge, low) = (right(r) + pad - 0.001, bottom(r) + pad - 0.001);
    if a.x == b.x {
        a.x > x && a.x < right_edge && a.y.max(b.y) > y && a.y.min(b.y) < low
    } else {
        a.y > y && a.y < low && a.x.max(b.x) > x && a.x.min(b.x) < right_edge
    }
}
fn departure(start: NSRect, end: NSRect, children: bool) -> f64 {
    if !children {
        middle_y(start)
    } else if middle_y(end) < middle_y(start) {
        start.origin.y + 18.0
    } else {
        bottom(start) - 18.0
    }
}
fn distance(a: NSPoint, b: NSPoint) -> f64 {
    (a.x - b.x).abs() + (a.y - b.y).abs()
}
fn right(r: NSRect) -> f64 {
    r.origin.x + r.size.width
}
fn bottom(r: NSRect) -> f64 {
    r.origin.y + r.size.height
}
fn middle_y(r: NSRect) -> f64 {
    r.origin.y + r.size.height / 2.0
}
