//! The path networks in a save: what changed since the map load.
//!
//! The seven networks are built at the map load from the map and the seed
//! alone (the BSP draws from the synced generator in name order), and a
//! restore loads the map with the save's seed first, so it has the same
//! seven at hand. A save stores only the obstacles, blocks, nodes and
//! portals that play changed against that build (with the free lists and
//! the pending rebuilds whole; a live portal's costs are worked out again),
//! instead of the whole networks: on 12_trade_posts the seven are 13 MB,
//! their changes after the kingdom bot built for five minutes 2.4 MB. (The
//! port's own format, STATE_VERSION 35.)

use std::collections::BTreeMap;

use anyhow::{anyhow, Result};
use m2_sim::loco::V2;
use m2_sim::pnet::Network;
use serde::{Deserialize, Serialize};

use super::nav::{Nav, Shadow};

/// The networks and areas as the map load left them.
pub struct NavBase {
    /// "medium", then the shadows in their order.
    nets: Vec<Network>,
    links: Vec<BTreeMap<u32, u32>>,
    areas: BTreeMap<u32, Vec<V2>>,
}

impl NavBase {
    pub fn of(nav: &Nav) -> Option<NavBase> {
        let net = nav.net.as_ref()?;
        Some(NavBase {
            nets: std::iter::once(net).chain(nav.shadow.iter().map(|s| &s.net)).cloned().collect(),
            links: nav.shadow.iter().map(|s| s.links.clone()).collect(),
            areas: nav.areas.clone(),
        })
    }

    /// The sizes a delta was made against, to refuse one of another build.
    fn fingerprint(&self) -> Vec<[u32; 4]> {
        self.nets
            .iter()
            .map(|n| [n.obstacles.len() as u32, n.blocks.iter().map(|b| b.tree.len() as u32).sum(), n.nodes.len() as u32, n.portals.len() as u32])
            .collect()
    }
}

/// A vector as its length and the entries that differ from the base's.
/// `X` is `&T` when saving and `T` when loading (the same bytes).
#[derive(Serialize, Deserialize)]
struct VecDelta<X> {
    len: u32,
    changed: Vec<(u32, X)>,
}

fn vec_delta<'a, T: PartialEq>(base: &[T], now: &'a [T]) -> VecDelta<&'a T> {
    VecDelta {
        len: now.len() as u32,
        changed: now.iter().enumerate().filter(|&(i, v)| base.get(i) != Some(v)).map(|(i, v)| (i as u32, v)).collect(),
    }
}

impl<T: Clone> VecDelta<T> {
    fn apply(self, base: &[T]) -> Result<Vec<T>> {
        let len = self.len as usize;
        let mut v = base[..len.min(base.len())].to_vec();
        for (i, x) in self.changed {
            let i = i as usize;
            if i < v.len() {
                v[i] = x;
            } else if i == v.len() {
                v.push(x);
            } else {
                return Err(anyhow!("saved network entry {i} past {}", v.len()));
            }
        }
        if v.len() != len {
            return Err(anyhow!("saved network has {} entries, not {len}", v.len()));
        }
        Ok(v)
    }
}

/// A map as the keys whose value changed (None: removed).
#[derive(Serialize, Deserialize)]
struct MapDelta<X> {
    changed: Vec<(u32, Option<X>)>,
}

fn map_delta<'a, T: PartialEq>(base: &BTreeMap<u32, T>, now: &'a BTreeMap<u32, T>) -> MapDelta<&'a T> {
    let mut changed: Vec<(u32, Option<&T>)> = now.iter().filter(|&(k, v)| base.get(k) != Some(v)).map(|(&k, v)| (k, Some(v))).collect();
    changed.extend(base.keys().filter(|k| !now.contains_key(k)).map(|&k| (k, None)));
    changed.sort_by_key(|c| c.0);
    MapDelta { changed }
}

impl<T: Clone> MapDelta<T> {
    fn apply(self, base: &BTreeMap<u32, T>) -> BTreeMap<u32, T> {
        let mut m = base.clone();
        for (k, v) in self.changed {
            match v {
                Some(v) => m.insert(k, v),
                None => m.remove(&k),
            };
        }
        m
    }
}

/// A network's changes; the entries are references when saving.
#[derive(Serialize, Deserialize)]
struct NetD<O, B, N, P> {
    size: f32,
    origin: V2,
    nx: usize,
    ny: usize,
    slots: usize,
    margin: f32,
    inflate: f32,
    obstacles: VecDelta<O>,
    blocks: VecDelta<B>,
    nodes: VecDelta<N>,
    portals: VecDelta<P>,
    obstacle_free: Vec<u32>,
    node_free: Vec<u32>,
    portal_free: Vec<u32>,
    pending: Vec<[i64; 4]>,
}
use m2_sim::pnet::{Block, Node, Obstacle, Portal};
type NetOut<'a> = NetD<&'a Obstacle, &'a Block, &'a Node, Gate<&'a m2_sim::pnet::Seg, &'a Vec<f32>>>;
type NetIn = NetD<Obstacle, Block, Node, Gate<m2_sim::pnet::Seg, Vec<f32>>>;

/// A portal; a live one without its costs, which follow from its nodes and
/// gate ([`Network::recost_portal`]), a freed one with the costs it had.
#[derive(Serialize, Deserialize)]
struct Gate<S, C> {
    a: u32,
    b: u32,
    seg: S,
    freed_costs: Option<C>,
}

#[derive(Serialize)]
pub struct NavOut<'a> {
    fingerprint: Vec<[u32; 4]>,
    nets: Vec<NetOut<'a>>,
    links: Vec<MapDelta<&'a u32>>,
    areas: MapDelta<&'a Vec<V2>>,
}

#[derive(Deserialize)]
pub struct NavIn {
    fingerprint: Vec<[u32; 4]>,
    nets: Vec<NetIn>,
    links: Vec<MapDelta<u32>>,
    areas: MapDelta<Vec<V2>>,
}

fn net_out<'a>(b: &Network, n: &'a Network) -> NetOut<'a> {
    NetOut {
        size: n.size,
        origin: n.origin,
        nx: n.nx,
        ny: n.ny,
        slots: n.slots,
        margin: n.margin,
        inflate: n.inflate,
        obstacles: vec_delta(&b.obstacles, &n.obstacles),
        blocks: vec_delta(&b.blocks, &n.blocks),
        nodes: vec_delta(&b.nodes, &n.nodes),
        portals: {
            let d = vec_delta(&b.portals, &n.portals);
            VecDelta { len: d.len, changed: d.changed.into_iter().map(|(i, p)| (i, Gate { a: p.a, b: p.b, seg: &p.seg, freed_costs: (p.a == u32::MAX).then_some(&p.costs) })).collect() }
        },
        obstacle_free: n.obstacle_free.clone(),
        node_free: n.node_free.clone(),
        portal_free: n.portal_free.clone(),
        pending: n.pending.clone(),
    }
}

fn net_in(b: &Network, d: NetIn) -> Result<Network> {
    let gates: Vec<usize> = d.portals.changed.iter().filter(|c| c.1.freed_costs.is_none()).map(|c| c.0 as usize).collect();
    let empty = Portal { a: 0, b: 0, costs: Vec::new(), seg: m2_sim::pnet::Seg::new(V2::new(0.0, 0.0), V2::new(0.0, 0.0), 0) };
    let portals = VecDelta { len: d.portals.len, changed: d.portals.changed.into_iter().map(|(i, g)| (i, Portal { a: g.a, b: g.b, seg: g.seg, costs: g.freed_costs.unwrap_or_default(), ..empty.clone() })).collect() };
    let mut n = Network {
        size: d.size,
        origin: d.origin,
        nx: d.nx,
        ny: d.ny,
        slots: d.slots,
        margin: d.margin,
        inflate: d.inflate,
        obstacles: d.obstacles.apply(&b.obstacles)?,
        blocks: d.blocks.apply(&b.blocks)?,
        nodes: d.nodes.apply(&b.nodes)?,
        portals: portals.apply(&b.portals)?,
        obstacle_free: d.obstacle_free,
        node_free: d.node_free,
        portal_free: d.portal_free,
        pending: d.pending,
    };
    for pi in gates {
        let p = &n.portals[pi];
        if (p.a as usize) >= n.nodes.len() || (p.b as usize) >= n.nodes.len() || n.nodes[p.a as usize].factors.len() < n.slots || n.nodes[p.b as usize].factors.len() < n.slots {
            return Err(anyhow!("saved portal {pi} between missing nodes"));
        }
        n.recost_portal(pi);
    }
    Ok(n)
}

impl Nav {
    /// The changes since the map load, None while there are none.
    pub fn delta(&self) -> Option<NavOut<'_>> {
        if !self.edited {
            return None;
        }
        let base = self.base.as_deref()?;
        let net = self.net.as_ref()?;
        let nets: Vec<&Network> = std::iter::once(net).chain(self.shadow.iter().map(|s| &s.net)).collect();
        Some(NavOut {
            fingerprint: base.fingerprint(),
            nets: base.nets.iter().zip(nets).map(|(b, n)| net_out(b, n)).collect(),
            links: base.links.iter().zip(&self.shadow).map(|(b, s)| map_delta(b, &s.links)).collect(),
            areas: map_delta(&base.areas, &self.areas),
        })
    }

    /// Put saved changes back on the map load's networks.
    pub fn apply_delta(&mut self, d: NavIn) -> Result<()> {
        let base = self.base.clone().ok_or_else(|| anyhow!("the save has path network changes but the map has no network"))?;
        if d.fingerprint != base.fingerprint() || d.nets.len() != base.nets.len() || d.links.len() != base.links.len() {
            return Err(anyhow!("the save's path networks were changed from another build of the map"));
        }
        let mut nets = Vec::with_capacity(d.nets.len());
        for (b, n) in base.nets.iter().zip(d.nets) {
            nets.push(net_in(b, n)?);
        }
        let mut nets = nets.into_iter();
        let net = nets.next().expect("medium network");
        self.obstacles = net.obstacles.iter().filter(|o| !o.verts.is_empty()).count();
        self.net = Some(net);
        self.shadow = nets.zip(d.links).zip(&base.links).map(|((net, l), b)| Shadow { net, links: l.apply(b) }).collect();
        self.areas = d.areas.apply(&base.areas);
        self.edited = true;
        Ok(())
    }

    /// Keep the networks as they are now as the base a save is made against
    /// (at the end of the map load).
    pub fn keep_base(&mut self) {
        self.base = NavBase::of(self).map(std::rc::Rc::new);
    }
}
