use crate::questions::Node;
use objc2_foundation::{NSPoint, NSRect, NSSize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

const COLUMN: f64 = 308.0;
const CARD: f64 = 260.0;
const ROW: f64 = 144.0;
const CROSS_ROW: f64 = 120.0;
const MARGIN: f64 = 24.0;
const HEIGHT: f64 = 84.0;

pub struct Badge {
    pub id: i64,
    pub frame: NSRect,
    pub vertical: bool,
}

pub struct Edge {
    pub from: NSPoint,
    pub to: NSPoint,
    pub cross: Option<i64>,
    pub dashed: bool,
    pub gutter: Option<f64>,
}

#[derive(Default)]
pub struct Layout {
    pub frames: HashMap<i64, NSRect>,
    pub badges: Vec<Badge>,
    pub edges: Vec<Edge>,
    pub owners: HashMap<i64, i64>,
    pub bands: Vec<NSRect>,
    pub junctions: Vec<(i64, NSPoint)>,
}

impl Layout {
    pub fn translate(&mut self, x: f64, y: f64) {
        for frame in self
            .frames
            .values_mut()
            .chain(self.badges.iter_mut().map(|badge| &mut badge.frame))
        {
            frame.origin.x += x;
            frame.origin.y += y;
        }
        for band in &mut self.bands {
            band.origin.x += x;
            band.origin.y += y;
        }
        for (_, junction) in &mut self.junctions {
            junction.x += x;
            junction.y += y;
        }
        for edge in &mut self.edges {
            edge.from.x += x;
            edge.to.x += x;
            edge.from.y += y;
            edge.to.y += y;
            if let Some(gutter) = &mut edge.gutter {
                *gutter += x;
            }
        }
    }

    pub fn target_bounds(&self) -> NSRect {
        let mut all = self
            .frames
            .values()
            .copied()
            .chain(self.badges.iter().map(|badge| badge.frame));
        let Some(first) = all.next() else {
            return NSRect::ZERO;
        };
        let (x, y, r, b) = all.fold(
            (first.origin.x, first.origin.y, right(first), bottom(first)),
            |(x, y, r, b), frame| {
                (
                    x.min(frame.origin.x),
                    y.min(frame.origin.y),
                    r.max(right(frame)),
                    b.max(bottom(frame)),
                )
            },
        );
        rectangle(x - 40.0, y - 40.0, r - x + 80.0, b - y + 80.0)
    }

    pub fn size(&self) -> NSSize {
        let mut result = NSSize::new(0.0, 0.0);
        for &frame in self
            .frames
            .values()
            .chain(self.badges.iter().map(|badge| &badge.frame))
        {
            result.width = result.width.max(right(frame) + MARGIN);
            result.height = result.height.max(bottom(frame) + MARGIN);
        }
        result
    }
}

#[derive(Clone, Copy)]
struct Grid {
    column: usize,
    row: f64,
}

struct CrossLane {
    id: i64,
    column: usize,
    rows: usize,
    nodes: Vec<(i64, Grid)>,
    obstacle: Option<i64>,
}

impl CrossLane {
    fn height(&self) -> f64 {
        HEIGHT + self.rows.saturating_sub(1) as f64 * CROSS_ROW
    }
}

pub fn arrange(
    nodes: &[Node<'_>],
    sources: &HashMap<i64, Vec<i64>>,
    expanded: &HashSet<i64>,
) -> Layout {
    let mut layout = Layout::default();
    let Some(root) = nodes
        .iter()
        .find(|node| node.depth == 0 && node.cross.is_none())
    else {
        return layout;
    };
    let root = root.question.id;
    let mut children = HashMap::<i64, Vec<(i64, bool)>>::new();
    let mut cross_order = Vec::new();
    for node in nodes {
        let id = node.question.id;
        if let Some(owner) = node.cross {
            layout.owners.insert(id, owner);
            if id == owner {
                cross_order.push(id);
                continue;
            }
        }
        if let Some(parent) = node.question.parent {
            children
                .entry(parent)
                .or_default()
                .push((id, node.question.is_answer));
        }
    }
    for branches in children.values_mut() {
        branches.sort_by_key(|(_, is_answer)| *is_answer);
    }
    let mut spans = HashMap::<i64, usize>::new();
    for node in nodes.iter().rev() {
        let id = node.question.id;
        let rows = children
            .get(&id)
            .into_iter()
            .flatten()
            .map(|(child, _)| spans[child])
            .sum::<usize>();
        spans.insert(id, rows.max(1));
    }

    let branches = children.get(&root).map_or(&[][..], Vec::as_slice);
    let band = branches.iter().map(|(id, _)| spans[id]).max().unwrap_or(1);
    let root_row = branches.len().saturating_sub(1) * band;
    let mut ordinary = HashMap::from([(
        root,
        Grid {
            column: 0,
            row: root_row as f64 / 2.0,
        },
    )]);
    for (index, (id, _)) in branches.iter().enumerate() {
        ordinary.extend(branch_grid(*id, 1, index * band, &children, &spans));
    }
    let mut rows: Vec<_> = ordinary
        .iter()
        .filter(|(id, _)| **id != root)
        .map(|(_, point)| point.row as usize)
        .collect();
    rows.sort_unstable();
    rows.dedup();
    if rows.is_empty() {
        rows.push(0);
    }

    let mut anchors = HashMap::<i64, Grid>::new();
    let mut lanes = BTreeMap::<usize, Vec<CrossLane>>::new();
    for id in dependency_order(&cross_order, sources, &layout.owners) {
        let points = sources.get(&id).map_or(&[][..], Vec::as_slice);
        let at = |id: &i64| layout.owners.get(id).copied().unwrap_or(*id);
        let locations: Vec<_> = points
            .iter()
            .filter_map(|id| {
                ordinary
                    .get(&at(id))
                    .or_else(|| anchors.get(&at(id)))
                    .copied()
            })
            .collect();
        let row = locations.iter().map(|p| p.row).sum::<f64>() / locations.len().max(1) as f64;
        let column = locations.iter().map(|p| p.column).max().unwrap_or(1);
        let obstacle = if points.len() == locations.len()
            && points
                .iter()
                .all(|id| ordinary.get(&at(id)).is_some_and(|p| p.column == column))
        {
            ordinary.iter().find_map(|(&id, p)| {
                (id != root && p.column == column && (p.row - row).abs() < 0.01).then_some(id)
            })
        } else {
            None
        };
        let column = column + usize::from(obstacle.is_some());
        anchors.insert(id, Grid { column, row });
        let slot = rows
            .iter()
            .copied()
            .min_by(|a, b| {
                (*a as f64 + 0.5 - row)
                    .abs()
                    .total_cmp(&(*b as f64 + 0.5 - row).abs())
            })
            .unwrap_or(0);
        lanes.entry(slot).or_default().push(CrossLane {
            id,
            column,
            rows: spans[&id],
            nodes: branch_grid(id, 0, 0, &children, &spans),
            obstacle,
        });
    }
    let height = |slot| {
        let group = lanes.get(&slot).map_or(&[][..], Vec::as_slice);
        let (count, opened) = group
            .iter()
            .filter(|lane| expanded.contains(&lane.id))
            .fold((0, 0.0), |(count, sum), lane| {
                (count + 1, sum + lane.height())
            });
        let folded = group.len() > count;
        opened
            + if folded { 30.0 } else { 0.0 }
            + (count + usize::from(folded)).saturating_sub(1) as f64 * 24.0
    };
    let step = |slot| ROW.max(HEIGHT + 24.0 + height(slot));
    let mut actual_rows = Vec::with_capacity(rows.last().copied().unwrap_or(0) + 2);
    let mut y = MARGIN;
    for row in 0..=*rows.last().unwrap() {
        actual_rows.push(y);
        y += step(row);
    }
    let left = |column| MARGIN + column as f64 * COLUMN;
    for (&id, point) in &ordinary {
        let row = if id == root {
            (actual_rows[0] + actual_rows[root_row]) / 2.0
        } else {
            actual_rows[point.row as usize]
        };
        layout.frames.insert(id, card(left(point.column), row));
    }

    let mut obstacles = Vec::new();
    for (&slot, group) in &lanes {
        let mut y = actual_rows[slot] + HEIGHT + (step(slot) - HEIGHT - height(slot)) / 2.0;
        let mut cursor: f64 = 0.0;
        for lane in group.iter().filter(|lane| !expanded.contains(&lane.id)) {
            let x = (left(lane.column) + (CARD - 198.0) / 2.0).max(cursor);
            cursor = x + 198.0 + 24.0;
            layout.badges.push(Badge {
                id: lane.id,
                frame: rectangle(x, y, 198.0, 30.0),
                vertical: false,
            });
            if let Some(near) = lane.obstacle {
                obstacles.push((lane.id, near));
            }
        }
        if cursor > 0.0 {
            y += 30.0 + 24.0;
        }
        for lane in group.iter().filter(|lane| expanded.contains(&lane.id)) {
            let x = left(lane.column);
            for &(id, point) in &lane.nodes {
                layout.frames.insert(
                    id,
                    card(x + point.column as f64 * COLUMN, y + point.row * CROSS_ROW),
                );
            }
            let full_width =
                lane.nodes.iter().map(|(_, p)| p.column).max().unwrap_or(0) as f64 * COLUMN + CARD;
            layout.bands.push(rectangle(
                x - 12.0,
                y - 12.0,
                full_width + 24.0,
                lane.height() + 24.0,
            ));
            y += lane.height() + 24.0;
        }
    }
    for (id, near) in obstacles {
        let anchor = layout.frames[&near];
        let candidate = rectangle(
            right(anchor) + 8.0,
            (mid_y(anchor) - 86.0).max(0.0),
            32.0,
            76.0,
        );
        let clear = layout
            .frames
            .values()
            .all(|&frame| !overlaps(candidate, frame, 3.0))
            && layout
                .badges
                .iter()
                .all(|badge| badge.id == id || !overlaps(candidate, badge.frame, 3.0));
        if clear && let Some(badge) = layout.badges.iter_mut().find(|badge| badge.id == id) {
            badge.frame = candidate;
            badge.vertical = true;
        }
    }
    let badges: HashMap<_, _> = layout
        .badges
        .iter()
        .map(|badge| (badge.id, badge.frame))
        .collect();
    let obstacles = layout
        .frames
        .iter()
        .chain(badges.iter())
        .map(|(&id, &frame)| (id, frame))
        .collect::<Vec<_>>();
    for node in nodes {
        let id = node.question.id;
        if let Some(frame) = layout.frames.get(&id)
            && let Some(parent) = node
                .question
                .parent
                .and_then(|parent| layout.frames.get(&parent))
            && node.cross != Some(id)
        {
            layout.edges.push(Edge {
                from: NSPoint::new(right(*parent), mid_y(*parent)),
                to: NSPoint::new(frame.origin.x, mid_y(*frame)),
                cross: node.cross,
                dashed: false,
                gutter: node.cross.map(|_| frame.origin.x - 36.0),
            });
        }
        if node.cross != Some(id) {
            continue;
        }
        let Some(target) = layout.frames.get(&id).or_else(|| badges.get(&id)).copied() else {
            continue;
        };
        let links = sources
            .get(&id)
            .into_iter()
            .flatten()
            .filter_map(|source| {
                let visible = if layout.frames.contains_key(source) {
                    *source
                } else {
                    *layout.owners.get(source)?
                };
                let anchor = layout
                    .frames
                    .get(&visible)
                    .or_else(|| badges.get(&visible))?;
                Some((visible, *anchor, children.contains_key(source)))
            })
            .collect::<Vec<_>>();
        let (segments, junction) = crate::cross_routes::network((id, target), &links, &obstacles);
        layout
            .edges
            .extend(segments.into_iter().map(|(from, to)| Edge {
                from,
                to,
                cross: Some(id),
                dashed: true,
                gutter: None,
            }));
        if let Some(junction) = junction {
            layout.junctions.push((id, junction));
        }
    }
    layout
}

fn branch_grid(
    root: i64,
    column: usize,
    row: usize,
    children: &HashMap<i64, Vec<(i64, bool)>>,
    spans: &HashMap<i64, usize>,
) -> Vec<(i64, Grid)> {
    let mut result = Vec::new();
    let mut pending = vec![(root, column, row)];
    while let Some((id, column, row)) = pending.pop() {
        result.push((
            id,
            Grid {
                column,
                row: row as f64,
            },
        ));
        let mut next = row;
        for &(child, _) in children.get(&id).into_iter().flatten() {
            pending.push((child, column + 1, next));
            next += spans[&child];
        }
    }
    result
}

fn dependency_order(
    order: &[i64],
    sources: &HashMap<i64, Vec<i64>>,
    owners: &HashMap<i64, i64>,
) -> Vec<i64> {
    let indices: HashMap<_, _> = order.iter().enumerate().map(|(i, &id)| (id, i)).collect();
    let mut dependency_count = vec![0; order.len()];
    let mut used_by = vec![Vec::new(); order.len()];
    for (index, id) in order.iter().enumerate() {
        let dependencies: HashSet<_> = sources
            .get(id)
            .into_iter()
            .flatten()
            .filter_map(|source| {
                owners
                    .get(source)
                    .and_then(|owner| indices.get(owner))
                    .copied()
            })
            .collect();
        dependency_count[index] = dependencies.len();
        for dep in dependencies {
            used_by[dep].push(index);
        }
    }
    let mut ready: BTreeSet<_> = dependency_count
        .iter()
        .enumerate()
        .filter_map(|(index, &count)| (count == 0).then_some(index))
        .collect();
    let mut arranged = Vec::with_capacity(order.len());
    while let Some(index) = ready.pop_first() {
        arranged.push(order[index]);
        for &dependent in &used_by[index] {
            dependency_count[dependent] -= 1;
            if dependency_count[dependent] == 0 {
                ready.insert(dependent);
            }
        }
    }
    // Imported or externally edited data can still be rendered if edges are cyclic.
    arranged.extend(
        order
            .iter()
            .enumerate()
            .filter_map(|(index, &id)| (dependency_count[index] > 0).then_some(id)),
    );
    arranged
}

fn rectangle(x: f64, y: f64, width: f64, height: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(width, height))
}
fn card(x: f64, y: f64) -> NSRect {
    rectangle(x, y, CARD, HEIGHT)
}
fn mid_y(rect: NSRect) -> f64 {
    rect.origin.y + rect.size.height / 2.0
}
fn right(rect: NSRect) -> f64 {
    rect.origin.x + rect.size.width
}
fn bottom(rect: NSRect) -> f64 {
    rect.origin.y + rect.size.height
}
fn overlaps(a: NSRect, b: NSRect, gap: f64) -> bool {
    a.origin.x < right(b) + gap
        && right(a) + gap > b.origin.x
        && a.origin.y < bottom(b) + gap
        && bottom(a) + gap > b.origin.y
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::questions::{Question, tree};

    fn question(
        id: i64,
        parent: Option<i64>,
        ordinal: usize,
        cross_number: Option<usize>,
    ) -> Question {
        Question {
            id,
            parent,
            ordinal,
            cross_number,
            is_answer: false,
            title: id.to_string(),
        }
    }

    #[test]
    fn crosses_reserve_space_only_in_their_own_gap() {
        let sample = [
            question(1, None, 1, None),
            question(2, Some(1), 1, None),
            question(3, Some(1), 2, None),
            question(4, Some(1), 3, None),
            question(5, Some(1), 4, Some(1)),
            question(6, Some(1), 5, Some(2)),
            question(7, Some(5), 1, None),
            question(8, Some(3), 1, None),
        ];
        let nodes = tree(&sample);
        let sources = HashMap::from([(5, vec![2, 3]), (6, vec![2, 3, 4])]);
        let closed = arrange(&nodes, &sources, &HashSet::new());
        let open = arrange(&nodes, &sources, &HashSet::from([5, 6]));
        let even = closed.badges.iter().find(|badge| badge.id == 5).unwrap();
        let odd = closed.badges.iter().find(|badge| badge.id == 6).unwrap();
        assert!(!even.vertical);
        assert!(even.frame.origin.y > bottom(closed.frames[&2]));
        assert!(bottom(even.frame) < closed.frames[&3].origin.y);
        assert!(odd.vertical && odd.frame.size.height > odd.frame.size.width);
        assert!(odd.frame.origin.x > right(closed.frames[&3]));
        for id in [1, 2, 3, 4, 8] {
            assert_eq!(closed.frames[&id].origin.x, open.frames[&id].origin.x);
            for cross_id in [5, 6, 7] {
                assert!(!overlaps(open.frames[&id], open.frames[&cross_id], 0.0));
            }
        }
        assert!(open.frames[&7].origin.x > open.frames[&5].origin.x);
        assert_eq!(open.frames[&7].origin.y, open.frames[&5].origin.y);
        assert_eq!(closed.frames[&8].origin.y, closed.frames[&3].origin.y);
        assert!(open.frames[&3].origin.y > closed.frames[&3].origin.y);
    }
}
