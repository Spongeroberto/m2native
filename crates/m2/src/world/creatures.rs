//! `creatures_anim` (Game::Animation::CreaturesAnim, Majesty2.exe
//! 0x52e0b0): the frogs', rabbits' and chickens' idle loops and hops [O,
//! REA instructions and decompile of 0x52e0b0, 0x52de70, 0x52dfb0,
//! 0x52e010, 0x52da00, 0x52dcb0].
//!
//! The extender's quant first runs its fade (+0x34 towards +0x3c over the
//! timer +0x40, which the quant's delta counts down), then its state
//! (+0x44):
//! - 4 (its first quant, and after a hop): state 0, the idle time drawn
//!   (0x52de70: `min + (max - min) * ((s >> 8) % 10) * 0.1`, the def's
//!   `min` / `max`) and the `idle` clip started at speed 1, not looped, its
//!   end notified (named id 0xacab60);
//! - 2 (that end notified, 0x52dcb0): with time left, state 0 and `idle`
//!   again; else the hop: with `{rand}` a turn of the traectory entity
//!   (0x52e010: `(s >> 8) % 100` × 0.0314 rad), one of the def's `anims`
//!   picked (0x52dfb0: `(s >> 8) % n`) and started on the traectory entity
//!   at the def's `speed`, its end notified (0xacab64); `walk` looped on
//!   the creature; state 1. If the clip does not start, state 4 at once;
//! - 1: the creature rides the traectory's `traectory_point` bone (on the
//!   land, plus the def's `offset`); leaving the clipper, or water with
//!   `{hydrophobia}`, makes it 3 [O];
//! - 3 (the hop's end notified): the animations stopped, then state 4 at
//!   once.
//!
//! A clip plays at 50 × its skeleton `speed` frames a second times the
//! start's speed, its frame advanced at the start and then each quant; the
//! quant it is past its last frame it ends and notifies (eStateAnimator,
//! scene.dll 0x1001f190 / 0x1001f920) [O]. The animation system quants
//! before the extenders, so an end is handled in its own quant [R
//! anim13-13568: the chicken's hop at 5490 ms; probe13-24868: a rabbit's
//! at 6250 ms].
//!
//! The port keeps no entity for a creature: its state and matrix are
//! [`Creature`], keyed by its map id, and its storage area is its def's
//! boundary through that matrix (`World::static_area`).

use m2_sdl::Value;
use m2_world::Matrix34;
use m2_vfs::Vfs;
use serde::{Deserialize, Serialize};

/// A clip's last frame and frames per second at speed 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClipTime {
    pub last: f32,
    pub fps: f32,
}

/// The traectory entity's model and the `traectory_point` bone a hopping
/// creature rides.
pub struct Traectory {
    pub model: super::pose::PoseModel,
    pub point: usize,
}

/// The def's `creatures_anim` block and the clips it plays.
pub struct CreatureDef {
    pub min: f32,
    pub max: f32,
    /// The hop's speed (+0x48).
    pub speed: f32,
    /// `{rand}` (+0x4c): the hop turns the traectory first.
    pub rand: bool,
    /// The creature's `idle` clip (None: it does not start, and the
    /// creature idles for good).
    pub idle: Option<ClipTime>,
    /// The `anims` on the traectory entity, in the def's order, with their
    /// clip in `traj`.
    pub hops: Vec<Option<(ClipTime, usize)>>,
    /// `{offset}` (+0x28): the height above the land while hopping.
    pub offset: f32,
    /// `{hydrophobia}` (+0x4d): water ends a hop.
    pub hydrophobia: bool,
    pub traj: Option<std::rc::Rc<Traectory>>,
}

fn sdl_f(n: &m2_sdl::Node, k: &str) -> Option<f32> {
    n.child(k).and_then(|c| c.value(0)).and_then(Value::as_f64).map(|v| v as f32)
}

/// `name`'s clip among a def's skeleton binaries, or its `.anm` beside the
/// def at speed 1 when the def lists none (the frogs and chickens idle at
/// 50 frames a second [R anim13-13568: their hops at 5490 and 6315 ms
/// follow their third and second idle ends]).
fn clip(vfs: &Vfs, def: &m2_def::EntityDef, name: &str) -> Option<ClipTime> {
    let dir = def.path.rsplit_once('/').map_or("", |p| p.0);
    let listed = def.components("Skeleton").any(|sk| sk.children().any(|c| c.name.eq_ignore_ascii_case("animation")));
    if !listed {
        let a = vfs.read(&format!("{dir}/{}.anm", name.to_ascii_lowercase())).ok().and_then(|d| m2_anim::parse(&d).ok())?;
        return Some(ClipTime { last: a.frame_count.saturating_sub(1) as f32, fps: 50.0 });
    }
    for sk in def.components("Skeleton") {
        for an in sk.children().filter(|c| c.name.eq_ignore_ascii_case("animation")) {
            for b in an.children().filter(|c| c.name.eq_ignore_ascii_case("binary")) {
                if b.value(0).and_then(Value::as_str).is_some_and(|n| n.eq_ignore_ascii_case(name)) {
                    let a = vfs.read(&format!("{dir}/{}.anm", name.to_ascii_lowercase())).ok().and_then(|d| m2_anim::parse(&d).ok())?;
                    return Some(ClipTime { last: a.frame_count.saturating_sub(1) as f32, fps: 50.0 * sdl_f(b, "speed").unwrap_or(1.0) });
                }
            }
        }
    }
    None
}

impl CreatureDef {
    pub fn load(vfs: &Vfs, def: &m2_def::EntityDef, rpg: Option<&m2_def::RpgTable>) -> Option<CreatureDef> {
        let n = def.component("creatures_anim")?;
        let tdef = m2_def::EntityDef::load(vfs, "entity/utilities/traectory/traectory.def", rpg).ok();
        let traj = tdef.as_ref().and_then(|t| {
            let doc = vfs.read("entity/utilities/traectory/traectory.mdl").ok().and_then(|d| m2_sdl::parse(&d).ok())?;
            let model = super::pose::PoseModel::load(vfs, t, "entity/utilities/traectory", &doc, 1.0)?;
            let point = model.sk.find("traectory_point")?;
            Some(std::rc::Rc::new(Traectory { model, point }))
        });
        let hops = n
            .child("anims")
            .map(|a| {
                a.values()
                    .filter_map(Value::as_str)
                    .map(|h| Some((clip(vfs, tdef.as_ref()?, h)?, traj.as_ref()?.model.clip_index(h)?)))
                    .collect()
            })
            .unwrap_or_default();
        Some(CreatureDef {
            min: sdl_f(n, "min").unwrap_or(0.0),
            max: sdl_f(n, "max").unwrap_or(0.0),
            speed: sdl_f(n, "speed").unwrap_or(1.0),
            rand: n.child("rand").is_some(),
            idle: clip(vfs, def, "idle"),
            hops,
            offset: sdl_f(n, "offset").unwrap_or(0.0),
            hydrophobia: n.child("hydrophobia").is_some(),
            traj,
        })
    }
}

/// A creature's state (saved, STATE_VERSION 42).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Creature {
    /// The def's name.
    pub def: String,
    /// +0x44.
    pub state: u8,
    /// The idle time left (+0x40).
    pub timer: f32,
    /// The playing clip's next frame, its rate (frames a second) and its
    /// last frame: the idle on the creature, or the hop on its traectory.
    pub clip: Option<(f32, f32, f32)>,
    /// The creature's matrix (rows, then position), as it hops.
    pub m: [f32; 12],
    /// The hop: its clip in the traectory model and the traectory's matrix.
    pub hop: Option<(usize, [f32; 12])>,
}

pub fn to12(m: &Matrix34) -> [f32; 12] {
    let r = &m.rows;
    [r[0][0], r[0][1], r[0][2], r[1][0], r[1][1], r[1][2], r[2][0], r[2][1], r[2][2], m.pos[0], m.pos[1], m.pos[2]]
}

pub fn of12(a: &[f32; 12]) -> Matrix34 {
    Matrix34 { rows: [[a[0], a[1], a[2]], [a[3], a[4], a[5]], [a[6], a[7], a[8]]], pos: [a[9], a[10], a[11]] }
}

/// What a hop asks of the world.
pub trait Ground {
    /// LandAltitude at (x, y).
    fn altitude(&self, x: f32, y: f32) -> f32;
    /// Outside the world clipper, or water where the creature fears it.
    fn ends_hop(&self, p: [f32; 3], hydrophobia: bool) -> bool;
}

impl Creature {
    pub fn new(def: &str, m: [f32; 12]) -> Creature {
        Creature { def: def.to_owned(), state: 4, timer: 0.0, clip: None, m, hop: None }
    }
}

/// Start a clip: frame 0 applied, then advanced (Start's own quant).
fn start(c: Option<ClipTime>, speed: f32, delta: f32) -> Option<(f32, f32, f32)> {
    let c = c?;
    let rate = c.fps * speed;
    Some((m2_sim::num::st(rate as f64 * delta as f64), rate, c.last))
}

/// One quant of the extender (`first`: its first, from state 4).
pub fn quant(d: &CreatureDef, c: &mut Creature, g: &dyn Ground, rng: &mut m2_sim::num::Lcg, delta: f32) {
    // The frame the animation system applies this quant.
    let shown = c.clip.map(|x| x.0);
    if c.timer > 0.0 {
        c.timer = if delta < c.timer { c.timer - delta } else { 0.0 };
    }
    // The animation system's quant: a clip past its last frame ends, else
    // it advances; the extender then handles the end in the same quant [R
    // anim13-13568: the chicken's hop at 5490 ms, the rabbits' at 6805].
    if let Some((f, rate, last)) = c.clip {
        if f > last {
            c.clip = None;
            c.state = if c.state == 1 { 3 } else { 2 };
        } else {
            c.clip = Some((m2_sim::num::st(f as f64 + rate as f64 * delta as f64), rate, last));
        }
    }
    loop {
        match c.state {
            4 => {
                c.state = 0;
                let k = ((rng.next_raw() >> 8) % 10) as f64;
                c.timer = (k * (d.max as f64 - d.min as f64) * 0.1f32 as f64 + d.min as f64) as f32;
                c.clip = start(d.idle, 1.0, delta);
            }
            2 if c.timer > 0.0 => {
                c.state = 0;
                c.clip = start(d.idle, 1.0, delta);
            }
            2 => {
                // The traectory takes the creature's matrix, turned about z
                // by `(s >> 8) % 100` × 0.03141593 rad with `{rand}`
                // (0x52e010: the rotation's rows times the matrix's).
                let mut tm = of12(&c.m);
                if d.rand && d.traj.is_some() {
                    let a = ((rng.next_raw() >> 8) % 100) as f32 * 0.03141593;
                    let (sn, cs) = (libm::sin(a as f64) as f32, libm::cos(a as f64) as f32);
                    let r = Matrix34 { rows: [[cs, -sn, 0.0], [sn, cs, 0.0], [0.0, 0.0, 1.0]], pos: [0.0; 3] };
                    let o = Matrix34 { rows: tm.rows, pos: [0.0; 3] };
                    tm = Matrix34 { rows: r.then(&o).rows, pos: tm.pos };
                }
                let hop = if d.hops.is_empty() { None } else { d.hops[((rng.next_raw() >> 8) % d.hops.len() as u32) as usize] };
                match start(hop.map(|h| h.0), d.speed, delta) {
                    Some(h) => {
                        c.clip = Some(h);
                        c.hop = hop.map(|h| (h.1, to12(&tm)));
                        c.state = 1;
                    }
                    None => {
                        c.state = 4;
                        continue;
                    }
                }
            }
            1 => {
                // Ride the traectory's bone at the frame shown, its second
                // row negated, on the land plus `offset`; out of the
                // clipper or into feared water ends the hop (state 3, at
                // the next quant) [O 0x52e0b0 state 1, REA decompile; the
                // game asks the land type for water, the port the water
                // level [I]].
                if let (Some((ci, tm)), Some(t), Some(f)) = (c.hop, d.traj.as_ref(), shown) {
                    let w = t.model.world(&t.model.clip(ci, f));
                    let mut m = w[t.point].then(&of12(&tm));
                    m.rows[1] = m.rows[1].map(|v| -v);
                    m.pos[2] = g.altitude(m.pos[0], m.pos[1]) + d.offset;
                    if g.ends_hop(m.pos, d.hydrophobia) {
                        c.state = 3;
                    } else {
                        c.m = to12(&m);
                    }
                } else {
                    c.state = 4;
                }
            }
            3 => {
                c.hop = None;
                c.clip = None;
                c.state = 4;
                continue;
            }
            _ => {}
        }
        break;
    }
}
