//! The scene's spatial storage as the avoidance query reads it
//! (`xSpatial::eStorage`, scene.dll; see docs/simulation.md §2.7).
//!
//! [O] `MainStorage` is created on scene message 0x3304 over
//! `xScene::ClipperCommon()` (the world clipper, FUN_10109510 →
//! `eStorage::Create` 0x1010de10), which builds a point quadtree of depth 7
//! (`FUN_1010a8e0(this+4, 7, min, max)` → `FUN_1010b060`): levels 0..6, so
//! the leaves are a 64 × 64 grid over the clipper. An area sits in the leaf
//! of its box's centre (`FUN_10109f80`, `GetLeafIndex` 0x100131d0: truncated
//! and clamped to the grid). Every leaf keeps the union of its areas'
//! boxes and every node the union of its children's (`FUN_1010a5d0`, run
//! after each insert and move: the boxes are recomputed, not only grown).
//!
//! A query that is not itself stored (`eStorage::Intersect` 0x1010dad0 with
//! area +0x1c < 0) walks the tree (0x1010aa20) and keeps a node when the
//! query's box overlaps the node's box. At a leaf each area is then tested
//! with `Intersecting(query, area)`, but no intersector is registered for a
//! 2D circle against the areas' `eBox3Special` boundary, so the dispatcher
//! (0x10104080) returns true and every area of a kept leaf is returned. The
//! circle's box is `centre ± r` in x and y and ±1e38 in z
//! (`eConstructBox3xB<eSphereGeneric<Vec2>>`, geometry.dll 0x10001d70).
//!
//! [R avareas13-47088] On the 166 recorded queries the game did not cut at
//! 32 areas, this rule with the recorded area boxes gives 6,897 of 6,911
//! returned/not-returned answers, 106 of 109 for units against moving units
//! (the rest are boxes sampled at the wrong moment of the quant).

/// Leaf grid side (depth 7: 2^6 leaves a side) [O].
pub const LEAVES: i32 = 64;

/// The leaf of an area whose box centre is (x, y) in a storage over
/// `clip` (min x, min y, max x, max y): `GetLeafIndex` truncates toward
/// zero and clamps to the grid [O].
pub fn leaf(clip: [f32; 4], x: f32, y: f32) -> (i32, i32) {
    let n = LEAVES as f32;
    let f = |c: f32, lo: f32, size: f32| (((n * (c - lo)) / size) as i32).clamp(0, LEAVES - 1);
    (f(x, clip[0], clip[2] - clip[0]), f(y, clip[1], clip[3] - clip[1]))
}

/// Leaf boxes (min x, min y, max x, max y) from the stored areas' boxes.
#[derive(Default, Debug, Clone)]
pub struct Leaves {
    clip: [f32; 4],
    boxes: std::collections::HashMap<(i32, i32), [f32; 4]>,
}

impl Leaves {
    pub fn new(clip: [f32; 4]) -> Leaves {
        Leaves { clip, boxes: Default::default() }
    }

    /// Store an area with this box (min x, min y, max x, max y).
    pub fn add(&mut self, b: [f32; 4]) {
        let l = leaf(self.clip, (b[0] + b[2]) * 0.5, (b[1] + b[3]) * 0.5);
        let u = self.boxes.entry(l).or_insert(b);
        *u = [u[0].min(b[0]), u[1].min(b[1]), u[2].max(b[2]), u[3].max(b[3])];
    }

    /// Whether a query circle (centre, radius) returns the area with box
    /// `b`: its leaf's box overlaps the circle's square (bounds inclusive).
    pub fn returns(&self, centre: (f32, f32), r: f32, b: [f32; 4]) -> bool {
        let l = leaf(self.clip, (b[0] + b[2]) * 0.5, (b[1] + b[3]) * 0.5);
        let u = self.boxes.get(&l).copied().unwrap_or(b);
        centre.0 - r <= u[2] && u[0] <= centre.0 + r && centre.1 - r <= u[3] && u[1] <= centre.1 + r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaves_cover_the_clipper_in_64ths() {
        let c = [-200.0, -200.0, 200.0, 200.0];
        assert_eq!(leaf(c, -19.18, -35.05), (28, 26));
        assert_eq!(leaf(c, -500.0, 500.0), (0, 63));
    }

    #[test]
    fn a_far_area_is_returned_through_its_leaf() {
        let mut l = Leaves::new([-200.0, -200.0, 200.0, 200.0]);
        let far = [-19.6, -32.2, -18.9, -31.3];
        l.add(far);
        l.add([-25.0, -35.75, -22.0, -33.53]);
        // The leaf box reaches x -25, so a query around (-26.5, -30) meets it.
        assert!(l.returns((-26.5, -30.0), 2.0, far));
        assert!(!l.returns((-28.0, -30.0), 2.0, far));
    }
}
