//! Cross-platform determinism: one hash over what the synced simulation
//! code computes from fixed inputs, the same on every system m2native runs
//! on (docs/net.md "Same results on every system").
//!
//! It replays the recorded curves (m2-sim oracle_curve.json) through the
//! whole curve builder and samples the resulting paths, builds the recorded
//! path networks and runs every recorded query on them (oracle_path.json.gz),
//! and runs the trigonometric primitives of m2-sim and m2-game over a sweep
//! of inputs. Every result goes into the hash by its exact bits.
//!
//! CI runs this on Windows, macOS and Linux, and a last job checks the three
//! hashes are equal (`.github/workflows/ci.yml`, `det-hash`): a platform
//! dependent function in synced code (std's `sin`, `atan2`, `powf`, ... come
//! from each system's own math library) shows up as different hashes. With
//! `M2_DET_HASH_OUT=file` the hash is also written to that file.

#[path = "../../m2-sim/tests/common/mod.rs"]
mod common;

use std::io::Read;

use m2_sim::curve::{build, create, CurveBuilder, Traj};
use m2_sim::loco::{FootMover, Seg as LSeg, SpeedMode, V2};
use m2_sim::num::Lcg;
use m2_sim::pquery::Query;
use serde_json::Value;

/// FNV-1a over the bits fed in.
struct H(u64);

impl H {
    fn bytes(&mut self, b: &[u8]) {
        for x in b {
            self.0 ^= *x as u64;
            self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
        }
    }
    fn f(&mut self, v: f32) {
        self.bytes(&v.to_bits().to_le_bytes());
    }
    fn u(&mut self, v: u64) {
        self.bytes(&v.to_le_bytes());
    }
    fn v(&mut self, p: V2) {
        self.f(p.x);
        self.f(p.y);
    }
}

fn jf(v: &Value) -> f32 {
    v.as_f64().unwrap() as f32
}

fn curves(h: &mut H) -> usize {
    let d: Value = serde_json::from_str(include_str!("../../m2-sim/tests/oracle_curve.json")).unwrap();
    let mut n = 0;
    for c in d["curves"].as_array().unwrap() {
        let pts = c["pts"].as_array().unwrap().iter().map(|p| V2::new(jf(&p[0]), jf(&p[1]))).collect();
        let mut b = CurveBuilder::new(pts, jf(&c["rmin"]), jf(&c["R"]));
        if !c["start"].is_null() {
            b.start_dir = Some(V2::new(jf(&c["start"][0]), jf(&c["start"][1])));
        }
        if !c["end"].is_null() {
            b.end_dir = Some(V2::new(jf(&c["end"][0]), jf(&c["end"][1])));
        }
        b.build_rotors();
        b.build_tangents();
        b.clean_rotors();
        for r in &b.rotors {
            h.v(r.pos);
            h.f(r.r);
            h.v(r.base);
            h.v(r.dir);
            h.v(r.tin);
            h.v(r.tout);
            h.u(r.level as u64);
        }
        let mut segs = create(&b);
        build(&mut segs);
        for s in &segs {
            match s.traj {
                Traj::Line(l) => {
                    h.f(l.len);
                    h.v(l.a);
                    h.v(l.d);
                    for k in 0..=4 {
                        h.v(l.position(k as f32 * 0.25 * l.len));
                    }
                }
                Traj::Arc(a) => {
                    h.f(a.len);
                    h.f(a.a0);
                    h.f(a.sweep);
                    h.v(a.c);
                    for k in 0..=4 {
                        let t = k as f32 * 0.25 * a.len;
                        h.v(a.position(t));
                        h.v(a.tangent(t));
                    }
                }
            }
            h.u(s.flags as u64);
            h.f(s.to_stop);
            n += 1;
        }
    }
    n
}

fn paths(h: &mut H) -> usize {
    let mut s = String::new();
    flate2::read::GzDecoder::new(&include_bytes!("../../m2-sim/tests/oracle_path.json.gz")[..]).read_to_string(&mut s).unwrap();
    let lines: Vec<Value> = s.lines().filter(|l| !l.trim().is_empty()).map(|l| serde_json::from_str(l).unwrap()).collect();
    let mut nets = std::collections::HashMap::new();
    let mut n = 0;
    for v in &lines {
        let key = v["net"].as_str().unwrap_or_default().to_string();
        if v["kind"] == "in" {
            let (mut net, mut rng) = common::network(v);
            net.build(&mut rng);
            // The whole built network, by its exact printed values.
            h.bytes(format!("{:?}{:?}", net.nodes, net.portals).as_bytes());
            nets.insert(key, net);
            continue;
        }
        if v.get("from").is_none() || v.get("rect").is_none() || v.get("radius").is_none() {
            continue;
        }
        let Some(net) = nets.get(&key) else { continue };
        let f = common::f;
        let r = &v["rect"];
        let q = Query {
            from: V2::new(f(&v["from"][0]), f(&v["from"][1])),
            to: V2::new(f(&v["to"][0]), f(&v["to"][1])),
            rect: [f(&r[0]), f(&r[1]), f(&r[2]), f(&r[3])],
            slot: v["slot"].as_i64().unwrap() as usize,
            radius: f(&v["radius"]),
            partial: common::u(&v["partial"]) != 0,
            smooth: common::u(&v["smooth"]) != 0 && common::u(&v["taskFlag"]) != 0,
            max_cost: f(&v["maxCost"]),
        };
        let got = net.get_path(&q);
        h.v(got.from);
        h.v(got.to);
        h.u(got.found.map_or(u64::MAX, |x| x as u64));
        h.f(got.best);
        for g in got.gates.iter().flatten() {
            h.u(g.node as u64);
            h.v(g.p);
            h.v(g.d);
            h.f(g.t);
            h.f(g.cost);
        }
        n += 1;
    }
    n
}

fn primitives(h: &mut H) {
    // m2-sim
    for i in 0..200 {
        let x = i as f32 * 0.37 - 30.0;
        h.f(m2_sim::combat::missile_z(1.5, x * 0.1, x * x + 1.0, 20.0 + x));
        h.u(m2_sim::pather::slope_level((i as f32 / 200.0).min(1.0)) as u64);
        for p in m2_sim::pather::inflate_circle(V2::new(x, -x * 0.5), 1.0 + (i % 7) as f32 * 0.4, 0.5 + (i % 3) as f32) {
            h.v(p);
        }
        let mut m = FootMover::new([2.0 + x.abs() * 0.01, 4.0, 1.0], 90.0 + i as f32, 0.8, false);
        m.set_speed_mode(if i % 2 == 0 { SpeedMode::Walk } else { SpeedMode::Run });
        h.f(m.r);
        h.f(m.r_min);
        h.f(m.cur_speed);
        let arc = LSeg::Arc { c: V2::new(x, 2.0), r: 3.0 + (i % 5) as f32, a0: x * 0.05, sweep: 1.0 - (i % 11) as f32 * 0.2 };
        let line = LSeg::Line { a: V2::new(x, 1.0), b: V2::new(-x, 7.5) };
        for s in [arc, line] {
            h.f(s.len());
            h.v(s.pos(0.3));
            h.v(s.tangent(0.7));
        }
        h.bytes(&m2_sim::loco::build_flags(&[arc, line, arc]));
    }
    // m2-game
    use m2_game::buildings::spawn::{effects, finder};
    for c in finder::SpiralTable::build().cells {
        h.u(c.0 as u64);
        h.u(c.1 as u64);
    }
    let mut rng = Lcg::new(12345);
    for i in 0..200 {
        let a = i as f32 * 3.7;
        for v in finder::rotate_dir([1.0, 0.25, 0.0], a) {
            h.f(v);
        }
        h.f(effects::fall_angle(i as f32 * 0.05, 0.3, 4.0));
        let p = m2_game::tasks::geom::disc_point(&mut rng, (a, -a), 5.0 + (i % 9) as f32);
        h.f(p.0);
        h.f(p.1);
    }
    let mut ring = m2_game::tasks::quests::ProtectRing::start(&mut rng);
    for i in 0..100 {
        let p = ring.next_point(&mut rng, (10.0, -20.0), 20.0 + (i % 4) as f32);
        h.f(p.0);
        h.f(p.1);
    }
    h.u(rng.state as u64);
}

#[test]
fn same_results_on_every_system() {
    let mut h = H(0xcbf2_9ce4_8422_2325);
    let segs = curves(&mut h);
    let queries = paths(&mut h);
    primitives(&mut h);
    assert!(segs > 500 && queries > 10, "{segs} segments, {queries} queries");
    let hex = format!("{:016x}", h.0);
    println!("det-hash {hex} ({segs} curve segments, {queries} path queries)");
    if let Ok(p) = std::env::var("M2_DET_HASH_OUT") {
        std::fs::write(p, format!("{hex}\n")).unwrap();
    }
}
