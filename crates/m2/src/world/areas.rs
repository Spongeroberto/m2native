//! The entities' own areas in the scene's main storage (`xSpatial`
//! MainStorage, m2_sim::storage), which the avoidance query reads.
//!
//! [O] An entity with a `zones` extender keeps one area whose box is the
//! bounds of its model volumes' boundary points through its world matrix
//! (eZones::ConstructBoundary 0x100978f0 → `xEntity::GetBoundaryPoints`
//! 0x10091ce0, `xGeometry::Xform` and `CalculateBox3`). With no points the
//! box keeps its zero size at the entity's position [R storage13-22816].
//! A building piece's matrix is its owner's bone frame (render `Placement`,
//! eLinker::UpdatePosition 0x1008b9f0).
//!
//! [I] The map's entities other than units are taken as they load and kept
//! for the whole game (a destroyed or a new building does not change them);
//! a unit's box is its bind-pose points through its current place and
//! facing, where the game's follow its animation.

use std::collections::HashMap;

use m2_world::{Instances, Matrix34};

use super::defs::{DefData, Defs};

/// The scale the loader gives a map entity's matrix: the map's `scale`
/// relative to the def's (the def's own is in the model-space points).
fn relative(e: &m2_world::Entity, d: &DefData) -> m2_world::Entity {
    let mut e = e.clone();
    e.scale = if e.scale_given { e.scale / d.scale.max(1e-6) } else { 1.0 };
    e
}

/// The bounds (min x, min y, max x, max y) of `pts` through `m`, or the
/// matrix's position with no points.
pub fn bounds(pts: &[[f32; 3]], m: &Matrix34) -> [f32; 4] {
    if pts.is_empty() {
        return [m.pos[0], m.pos[1], m.pos[0], m.pos[1]];
    }
    let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for p in pts {
        let w = m.transform(*p);
        b = [b[0].min(w[0]), b[1].min(w[1]), b[2].max(w[0]), b[3].max(w[1])];
    }
    b
}

/// The areas of the map's entities that are not units.
pub fn static_areas(all: &Instances, defs: &mut Defs, vfs: &m2_vfs::Vfs, ground: &dyn Fn(f32, f32, Option<&str>) -> f32) -> Vec<[f32; 4]> {
    let by_id: HashMap<i64, usize> = all.entities.iter().enumerate().filter_map(|(i, e)| e.id.map(|id| (id, i))).collect();
    let link_of: HashMap<i64, &m2_world::Link> = all.links.iter().map(|l| (l.child, l)).collect();
    let mut world: Vec<Option<Option<Matrix34>>> = vec![None; all.entities.len()];
    // The model-space world matrix (def scale outside it) of entity i.
    fn resolve(
        i: usize,
        depth: u32,
        all: &Instances,
        defs: &mut Defs,
        vfs: &m2_vfs::Vfs,
        by_id: &HashMap<i64, usize>,
        link_of: &HashMap<i64, &m2_world::Link>,
        world: &mut Vec<Option<Option<Matrix34>>>,
        ground: &dyn Fn(f32, f32, Option<&str>) -> f32,
    ) -> Option<Matrix34> {
        if let Some(w) = world[i] {
            return w;
        }
        let e = &all.entities[i];
        let d = defs.get(vfs, &e.def)?;
        let er = relative(e, &d);
        let link = e.id.and_then(|id| link_of.get(&id)).copied();
        let w = match (link, e.xy) {
            (Some(l), _) if depth < 16 => {
                let p = *by_id.get(&l.parent)?;
                let pw = resolve(p, depth + 1, all, defs, vfs, by_id, link_of, world, ground)?;
                let pd = defs.get(vfs, &all.entities[p].def)?;
                let bone = pd.bones.get(&l.bone.to_ascii_lowercase()).copied().unwrap_or(Matrix34::IDENTITY);
                let k = pd.scale;
                let ks = Matrix34 { rows: [[k, 0.0, 0.0], [0.0, k, 0.0], [0.0, 0.0, k]], pos: [0.0; 3] };
                const MIRROR: Matrix34 = Matrix34 { rows: [[1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0]], pos: [0.0; 3] };
                Some(er.matrix(0.0).then(&MIRROR).then(&bone).then(&ks).then(&pw))
            }
            (_, Some([x, y])) => Some(er.matrix(ground(x, y, e.constrain.as_deref()))),
            _ => None,
        };
        world[i] = Some(w);
        w
    }
    let mut out = Vec::new();
    for i in 0..all.entities.len() {
        let Some(d) = defs.get(vfs, &all.entities[i].def) else { continue };
        if !d.has_zones || d.is_unit() {
            continue;
        }
        if let Some(m) = resolve(i, 0, all, defs, vfs, &by_id, &link_of, &mut world, ground) {
            out.push(bounds(&d.boundary, &m));
        }
    }
    out
}
