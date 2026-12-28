//! Unit poses and the boundary boxes they give the scene storage.
//!
//! A unit's area in the main storage (`World::unit_area`) is its zones'
//! boundary box through its matrix. The box is the model-space box of the
//! posed volumes' boundary points that `eZones::ConstructBoundary`
//! (scene.dll 0x100978f0) leaves; `eZones::Quant` (0x10097d70) rebuilds it
//! when its 0.15 s timer fires and a volume's bone version changed, and
//! `UpdateArea` (0x10096af0) puts it through the entity's matrix [O]. The
//! storage box is that box's corners through the matrix: exact for every
//! standing unit of run probe13-24868 ('bn' box against its 'su' rows) [R].
//!
//! The pose is the animation system's (scene.dll `xBone`, REA decompile):
//! - a state animator (`eStateAnimator`, vt 0x1011bde8) plays a binary
//!   clip at `fps = 50 * speed` (`eStateAnimation` load 0x1001fe30, its
//!   `speed` times 50) times the start's speed; each quant (0x1001f190)
//!   applies the current frame, keys slerped (0x1001ed00), then advances
//!   it by `delta * fps`; past the last frame it stops and a looped one
//!   starts again at frame 0 (shown at once: Start 0x1001f920 applies and
//!   advances in the same call) [O];
//! - a blend (`eBlendAnimator`, vt 0x1011bc44) captures the bones' local
//!   matrices (0x1001c020) and goes to its target clip's first or last
//!   frame (`{blend "pose_to_walk" {pose "walk" begin}}`, 0x1001c5e0):
//!   `t += delta`, weight `clamp(t / duration)`, rotations slerped and
//!   positions lerped (0x1001bd30), stopped once `t >= duration`
//!   (0x1001bed0). Its start runs its first quant at once; a capture within
//!   0.5 of the target's positions and 0.1 of its rotations (acos of the
//!   quaternion dot) gets duration 0.001 [O].
//! - A bone whose bind matrix is mirrored (determinant below 0) has its
//!   third row negated around the quaternion (the animation's per-bone
//!   flag, 0x1001ed00 and 0x1001c020) [O; I: the flag is the bind's
//!   mirroring].

use std::collections::HashMap;

use m2_def::EntityDef;
use m2_sdl::Value;
use m2_vfs::Vfs;
use m2_world::{Matrix34, Skeleton};

/// Per-bone local rotation (quaternion x, y, z, w) and position.
pub type Pose = Vec<([f32; 4], [f32; 3])>;

/// One binary clip on the model's skeleton.
pub struct PoseClip {
    pub name: String,
    pub clip: m2_anim::Clip,
    /// The clip track of each skeleton bone.
    pub track: Vec<Option<usize>>,
    /// Frames per second: 50 times the skeleton's `binary` speed.
    pub fps: f32,
    /// The last frame (the frame count less one).
    pub last: f32,
}

/// A blend's target: the clip and whether its first frame (`begin`).
#[derive(Clone, Copy)]
pub struct BlendTo {
    pub clip: usize,
    pub begin: bool,
    /// The FSM state's duration (its `AnimName` speed), seconds.
    pub dur: f32,
}

/// What a unit's model needs to pose it.
pub struct PoseModel {
    pub sk: Skeleton,
    mirror: Vec<bool>,
    scale: f32,
    /// Each volume: its bone, its own frame, its boundary points.
    volumes: Vec<(Option<usize>, Matrix34, Vec<[f32; 3]>)>,
    pub clips: Vec<PoseClip>,
    /// `move_default`: the walk clip and its speed.
    pub walk: Option<(usize, f32)>,
    /// `pose_to_move_default` and `pose_to_idle_default`.
    pub to_walk: Option<BlendTo>,
    pub to_idle: Option<BlendTo>,
    /// The FSM's way to the corpse (`to_death`, `death_anim`, `death`).
    pub death: Option<DeathModel>,
}

/// A unit's death in its AnimationsFSM: `to_death`'s blend if its state
/// has one (the guards' `pose_to_ag_idle` 0.07 s, the skeletons' none),
/// `death_anim`'s clip at its speed, then the `death` state's blend
/// (`pose_from_death`, 0.5 s, to the death clip's last frame).
#[derive(Clone, Copy)]
pub struct DeathModel {
    pub to_death: Option<BlendTo>,
    pub clip: usize,
    /// Frames a second: the clip's fps times the state's speed.
    pub rate: f32,
    pub from_death: Option<BlendTo>,
}

/// Where a dead unit's death animation is (saved).
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq)]
pub enum DeathAnim {
    /// `to_death`'s blend: its time and duration.
    ToDeath { t: f32, dur: f32 },
    /// The death clip and its next frame.
    Clip { frame: f32 },
    /// `pose_from_death`: its time and duration (FINAL_DEATH sent).
    From { t: f32, dur: f32 },
}

fn quat_of(m: &Matrix34) -> [f32; 4] {
    let r = &m.rows;
    let tr = r[0][0] + r[1][1] + r[2][2];
    let q = if tr > 0.0 {
        let w = (tr + 1.0).sqrt() * 0.5;
        let k = 0.25 / w;
        [(r[1][2] - r[2][1]) * k, (r[2][0] - r[0][2]) * k, (r[0][1] - r[1][0]) * k, w]
    } else if r[0][0] >= r[1][1] && r[0][0] >= r[2][2] {
        let x = (1.0 + r[0][0] - r[1][1] - r[2][2]).sqrt() * 0.5;
        let k = 0.25 / x;
        [x, (r[0][1] + r[1][0]) * k, (r[2][0] + r[0][2]) * k, (r[1][2] - r[2][1]) * k]
    } else if r[1][1] >= r[2][2] {
        let y = (1.0 - r[0][0] + r[1][1] - r[2][2]).sqrt() * 0.5;
        let k = 0.25 / y;
        [(r[0][1] + r[1][0]) * k, y, (r[1][2] + r[2][1]) * k, (r[2][0] - r[0][2]) * k]
    } else {
        let z = (1.0 - r[0][0] - r[1][1] + r[2][2]).sqrt() * 0.5;
        let k = 0.25 / z;
        [(r[2][0] + r[0][2]) * k, (r[1][2] + r[2][1]) * k, z, (r[0][1] - r[1][0]) * k]
    };
    if q[3] < 0.0 { q.map(|v| -v) } else { q }
}

fn det(r: &[[f32; 3]; 3]) -> f32 {
    r[0][0] * (r[1][1] * r[2][2] - r[1][2] * r[2][1]) - r[0][1] * (r[1][0] * r[2][2] - r[1][2] * r[2][0]) + r[0][2] * (r[1][0] * r[2][1] - r[1][1] * r[2][0])
}

fn sdl_f(n: &m2_sdl::Node, k: &str) -> Option<f32> {
    n.child(k).and_then(|c| c.value(0)).and_then(Value::as_f64).map(|v| v as f32)
}

impl PoseModel {
    pub fn load(vfs: &Vfs, def: &EntityDef, dir: &str, doc: &m2_sdl::Document, scale: f32) -> Option<PoseModel> {
        let sk = Skeleton::parse(doc);
        if sk.bones.is_empty() {
            return None;
        }
        let mirror = sk.bones.iter().map(|b| det(&b.local.rows) < 0.0).collect();
        let mut volumes = Vec::new();
        for v in doc.nodes().filter(|n| n.name.eq_ignore_ascii_case("volumes")).flat_map(|z| z.children()) {
            let bone = v.child("bone").and_then(|c| c.value(0)).and_then(Value::as_str).and_then(|b| sk.find(b));
            let pts = super::defs::boundary_points_of(v);
            volumes.push((bone, super::defs::volume_frame(v), pts));
        }
        let mut clips: Vec<PoseClip> = Vec::new();
        let mut blends: HashMap<String, (String, bool)> = HashMap::new();
        for skn in def.components("Skeleton") {
            for an in skn.children().filter(|c| c.name.eq_ignore_ascii_case("animation")) {
                for b in an.children() {
                    let Some(n) = b.value(0).and_then(Value::as_str).map(str::to_ascii_lowercase) else { continue };
                    if b.name.eq_ignore_ascii_case("blend") {
                        if let Some(p) = b.child("pose") {
                            let to = p.value(0).and_then(Value::as_str).unwrap_or("").to_ascii_lowercase();
                            let begin = p.values().any(|v| v.as_str().is_some_and(|s| s.eq_ignore_ascii_case("begin")));
                            blends.insert(n, (to, begin));
                        }
                    } else if b.name.eq_ignore_ascii_case("binary") && !clips.iter().any(|c| c.name == n) {
                        let Ok(d) = vfs.read(&format!("{dir}/{n}.anm")) else { continue };
                        let Ok(a) = m2_anim::parse(&d) else { continue };
                        let clip = m2_anim::Clip::new(&a);
                        let track = sk.bones.iter().map(|bn| clip.bones.iter().position(|x| x.eq_ignore_ascii_case(&bn.name))).collect();
                        let last = a.frame_count.saturating_sub(1) as f32;
                        clips.push(PoseClip { name: n, clip, track, fps: 50.0 * sdl_f(b, "speed").unwrap_or(1.0), last });
                    }
                }
            }
        }
        let fsm = def.component("FSM.AnimationsFSM");
        let first = |state: &str| {
            let w = fsm?.children().find(|c| c.name.eq_ignore_ascii_case("StateWork") && c.value(0).and_then(Value::as_str).is_some_and(|n| n.eq_ignore_ascii_case(state)))?;
            let e = w.children().find(|c| c.name.eq_ignore_ascii_case("AnimName"))?;
            Some((e.value(0).and_then(Value::as_str)?.to_ascii_lowercase(), sdl_f(e, "speed").unwrap_or(1.0)))
        };
        let index = |n: &str| clips.iter().position(|c| c.name == n);
        let blend = |state: &str| {
            let (b, dur) = first(state)?;
            let (to, begin) = blends.get(&b)?;
            Some(BlendTo { clip: index(to)?, begin: *begin, dur })
        };
        let walk = first("move_default").and_then(|(n, sp)| Some((index(&n)?, sp)));
        let to_walk = blend("pose_to_move_default");
        let to_idle = blend("pose_to_idle_default");
        let death = first("death_anim").and_then(|(n, sp)| {
            let clip = index(&n)?;
            Some(DeathModel { to_death: blend("to_death"), clip, rate: clips[clip].fps * sp, from_death: blend("death") })
        });
        Some(PoseModel { sk, mirror, scale, volumes, clips, walk, to_walk, to_idle, death })
    }

    pub fn clip_index(&self, name: &str) -> Option<usize> {
        self.clips.iter().position(|c| c.name.eq_ignore_ascii_case(name))
    }

    pub fn bind(&self) -> Pose {
        self.sk.bones.iter().zip(&self.mirror).map(|(b, &m)| (self.quat(&b.local, m), b.local.pos)).collect()
    }

    fn quat(&self, l: &Matrix34, mirror: bool) -> [f32; 4] {
        let mut l = *l;
        if mirror {
            l.rows[2] = l.rows[2].map(|v| -v);
        }
        quat_of(&l)
    }

    /// The bind pose with `clip`'s tracks at `frame`.
    pub fn clip(&self, clip: usize, frame: f32) -> Pose {
        let mut p = self.bind();
        let Some(c) = self.clips.get(clip) else { return p };
        for (slot, tr) in p.iter_mut().zip(&c.track) {
            let Some(ti) = *tr else { continue };
            let (t, r) = c.clip.sample(ti, frame);
            if let Some(q) = r {
                slot.0 = q;
            }
            if let Some(t) = t {
                slot.1 = t;
            }
        }
        p
    }

    /// The blend target's pose.
    pub fn target(&self, to: BlendTo) -> Pose {
        let last = self.clips.get(to.clip).map_or(0.0, |c| c.last);
        self.clip(to.clip, if to.begin { 0.0 } else { last })
    }

    /// The blend's duration from `from`: 0.001 when every bone the target
    /// animates is within 0.5 and 0.1 rad of it (0x1001c020) [O; I: the
    /// dot taken in the same hemisphere].
    pub fn blend_dur(&self, from: &Pose, to: BlendTo) -> f32 {
        let target = self.target(to);
        let Some(c) = self.clips.get(to.clip) else { return to.dur };
        let (mut dp, mut da) = (0f32, 0f32);
        for (bi, tr) in c.track.iter().enumerate() {
            if tr.is_none() {
                continue;
            }
            let (a, b) = (&from[bi], &target[bi]);
            dp = dp.max(((a.1[0] - b.1[0]).powi(2) + (a.1[1] - b.1[1]).powi(2) + (a.1[2] - b.1[2]).powi(2)).sqrt());
            let d: f32 = (0..4).map(|k| a.0[k] * b.0[k]).sum();
            da = da.max(d.abs().min(1.0).acos());
        }
        if dp < 0.5 && da < 0.1 { 0.001 } else { to.dur }
    }

    pub fn world(&self, p: &Pose) -> Vec<Matrix34> {
        let locals: Vec<Matrix34> = p
            .iter()
            .zip(&self.mirror)
            .map(|((q, t), &m)| {
                let mut l = Matrix34::from_quat(*q, *t);
                if m {
                    l.rows[2] = l.rows[2].map(|v| -v);
                }
                l
            })
            .collect();
        self.sk.world_with(&locals)
    }

    /// The model-space box (min x, y, z, max x, y, z) of the posed volumes'
    /// boundary points, the def scale applied (ConstructBoundary).
    pub fn local_box(&self, p: &Pose) -> [f32; 6] {
        let world = self.world(p);
        let k = Matrix34 { rows: [[self.scale, 0.0, 0.0], [0.0, self.scale, 0.0], [0.0, 0.0, self.scale]], pos: [0.0; 3] };
        let mut b = [f32::MAX, f32::MAX, f32::MAX, f32::MIN, f32::MIN, f32::MIN];
        for (bone, local, pts) in &self.volumes {
            let bw = bone.and_then(|i| world.get(i).copied()).unwrap_or(Matrix34::IDENTITY);
            let frame = local.then(&bw).then(&k);
            for &q in pts {
                let w = frame.transform(q);
                for i in 0..3 {
                    b[i] = b[i].min(w[i]);
                    b[i + 3] = b[i + 3].max(w[i]);
                }
            }
        }
        b
    }
}

/// Blend two poses (0x1001bd30).
pub fn blend(a: &Pose, b: &Pose, w: f32) -> Pose {
    a.iter().zip(b).map(|(x, y)| (m2_anim::slerp(x.0, y.0, w), std::array::from_fn(|k| x.1[k] + (y.1[k] - x.1[k]) * w))).collect()
}

/// What a unit's legs animation plays outside its idle state (the idle
/// state is `Unit::idle`).
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq)]
pub enum Moving {
    /// The blend into the walk (`pose_to_move_default`): seconds so far
    /// and the duration.
    Blend { t: f32, dur: f32 },
    /// The walk clip's next frame.
    Walk { frame: f32 },
}

/// A unit's pose state (saved, STATE_VERSION 42).
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Default)]
pub struct PoseState {
    /// eZones::Quant's 0.15 s timer (0x10097d88).
    pub zone: m2_sim::timers::Periodic,
    /// The box ConstructBoundary last made (`PoseModel::local_box`).
    pub local: Option<[f32; 6]>,
    /// The bones as the animation last left them.
    pub pose: Option<Pose>,
    /// A blend's captured start pose.
    pub from: Option<Pose>,
    pub moving: Option<Moving>,
    /// The idle clip playing (the model's clip) and its next frame.
    pub idle_next: Option<(u16, f32)>,
    /// The bones changed since the box was made (the bone versions).
    pub dirty: bool,
    /// This quant's pose before the FSM's requests: what a zones extender
    /// quanted ahead of the AnimationsFSM sees (not saved: made and used in
    /// the same entity quant).
    #[serde(skip)]
    pub pre: Option<Pose>,
}

/// One quant of a unit's animation: `idle` its idle state after this
/// quant's `idle_anims`, `delta` seconds. The FSM's requests as run
/// anim13-13568 logs them ('an': eAnimationSystem::Operation) [R]:
/// - an AnimationsFSM's first quant starts its idle state whatever the
///   unit does (every unit of the run, the castle's walkers too); a walk
///   requested then starts at the next quant;
/// - leaving the idle state stops its clip and starts `pose_to_walk`
///   (START|TIME, 0.25 s), whose start quant shows it at `delta / 0.25`;
///   the next quant stops it and starts the walk clip (START, the FSM's
///   speed) at frame 0, which restarts at frame 0 at each end inside the
///   animator's own quant (0x1001f190: past the clip's last frame it stops,
///   and a looping animator starts again at once, ANM_START|ANM_LOOP) [O],
///   so a box made in that quant is frame 0's, not the last frame's
///   [R anim13-13568: the heroes' and peasants' wrap quants, 'bn'/'su'];
/// - a walk that ends stops and starts `pose_to_idle` when the port's idle
///   blend has its first time (`IdleAnim::pose` above 0, a quant after its
///   START), and the idle clip follows when it ends, as `idle_anims` has it.
pub fn animate(m: &PoseModel, st: &mut PoseState, idle: Option<&super::IdleAnim>, was: Option<&super::IdleAnim>, idles: Option<&m2_game::combat::IdleAnims>, delta: f32) {
    let first = st.pose.is_none();
    let cur = st.pose.clone().unwrap_or_else(|| m.bind());
    let idle_clip = |anims: &m2_game::combat::IdleAnims| anims.clips.iter().position(|c| c.name.eq_ignore_ascii_case("idle")).or((!anims.clips.is_empty()).then_some(0)).and_then(|k| m.clip_index(&anims.clips[k].name));
    // What the animators playing apply first this quant (the animation
    // system quants before the FSM changes them [R anim13-13568: 'aq'
    // before 'an' in each quant]): a request captures that pose.
    let applied = |st: &PoseState| -> Pose {
        if let Some((c, f)) = st.idle_next {
            let c = c as usize;
            return m.clip(c, f.min(m.clips.get(c).map_or(0.0, |x| x.last)));
        }
        // `pose_to_idle` playing, a quant on from where the last quant
        // left it [R anim13-13568: the boss ogre's 'aq' at 4925 ms, the
        // blend at 0.123 before the FSM's move request].
        if let (None, Some(from), Some(t), Some(anims)) = (&st.moving, &st.from, was.and_then(|i| i.pose).filter(|t| *t > 0.0), idles) {
            let to = m.to_idle.unwrap_or(BlendTo { clip: idle_clip(anims).unwrap_or(0), begin: true, dur: anims.pose });
            let w = if anims.pose > 0.0 { ((t + delta) / anims.pose).clamp(0.0, 1.0) } else { 1.0 };
            return blend(from, &m.target(to), w);
        }
        match (&st.moving, m.walk) {
            (Some(Moving::Walk { frame }), Some((wc, _))) => m.clip(wc, frame.min(m.clips[wc].last)),
            (Some(Moving::Blend { t, dur }), _) => match (&st.from, m.to_walk) {
                (Some(from), Some(to)) => blend(from, &m.target(to), ((t + delta) / dur).min(1.0)),
                _ => cur.clone(),
            },
            _ => cur.clone(),
        }
    };
    // The pose before the FSM's requests: the playing animators' (at a
    // request), else this quant's own.
    let mut pre: Option<Pose> = None;
    let walking = match (idle, idles) {
        (Some(i), Some(_)) => i.pose.is_some_and(|t| t <= 0.0) && st.moving.is_some(),
        _ => true,
    };
    let next = if first && idle.is_none() {
        // The first quant's idle start, frame 0 shown.
        pre = Some(cur.clone());
        match idles.and_then(idle_clip) {
            Some(ci) => {
                st.idle_next = Some((ci as u16, m2_sim::num::st(m.clips[ci].fps as f64 * delta as f64)));
                m.clip(ci, 0.0)
            }
            None => cur.clone(),
        }
    } else if !walking {
        let (i, anims) = (idle.unwrap(), idles.unwrap());
        match i.pose {
            Some(t) if t > 0.0 => {
                if st.moving.is_some() || st.idle_next.is_some() {
                    st.from = Some(applied(st));
                    pre = st.from.clone();
                    st.moving = None;
                    st.idle_next = None;
                }
                let to = m.to_idle.unwrap_or(BlendTo { clip: idle_clip(anims).unwrap_or(0), begin: true, dur: anims.pose });
                let w = if anims.pose > 0.0 { (t / anims.pose).clamp(0.0, 1.0) } else { 1.0 };
                blend(st.from.as_ref().unwrap_or(&cur), &m.target(to), w)
            }
            Some(_) => cur.clone(),
            None => {
                st.from = None;
                st.moving = None;
                match i.clip.and_then(|k| anims.clips.get(k as usize)) {
                    // The frame shown is the one before this quant's
                    // advance (apply, then advance).
                    Some(c) => match m.clip_index(&c.name) {
                        Some(ci) => {
                            if st.idle_next.is_some_and(|(c, f)| c as usize != ci || f > m.clips[ci].last) {
                                pre = Some(applied(st));
                            }
                            st.idle_next = Some((ci as u16, i.frame));
                            m.clip(ci, (i.frame - c.fps * c.speed * delta).max(0.0))
                        }
                        None => cur.clone(),
                    },
                    None => cur.clone(),
                }
            }
        }
    } else {
        match m.walk {
            Some((wc, speed)) => {
                let rate = m.clips[wc].fps * speed;
                let last = m.clips[wc].last;
                let mv = if st.idle_next.is_some() { None } else { st.moving.clone() };
                let (pose, mv) = match mv {
                    None => {
                        let from = applied(st);
                        pre = Some(from.clone());
                        st.idle_next = None;
                        let pose = match m.to_walk {
                            Some(to) => {
                                let dur = m.blend_dur(&from, to);
                                blend(&from, &m.target(to), (delta / dur).min(1.0))
                            }
                            None => from.clone(),
                        };
                        st.from = Some(from);
                        (pose, Moving::Blend { t: delta, dur: m.to_walk.map_or(0.001, |to| to.dur) })
                    }
                    Some(Moving::Blend { .. }) => {
                        pre = Some(applied(st));
                        st.from = None;
                        (m.clip(wc, 0.0), Moving::Walk { frame: m2_sim::num::st(rate as f64 * delta as f64) })
                    }
                    Some(Moving::Walk { frame }) => {
                        // At the end the animator restarts itself, no FSM
                        // request: what the zones see is frame 0 (0x1001f190) [O].
                        let f = if frame < 0.0 || frame > last { 0.0 } else { frame };
                        (m.clip(wc, f), Moving::Walk { frame: m2_sim::num::st(f as f64 + rate as f64 * delta as f64) })
                    }
                };
                st.moving = Some(mv);
                pose
            }
            None => cur.clone(),
        }
    };
    if next != cur || first {
        st.dirty = true;
    }
    st.pre = Some(pre.unwrap_or_else(|| next.clone()));
    st.pose = Some(next);
}

/// One quant of a dead unit's animation (`World::death_poses`); `None` at
/// its death quant. The FSM's death requests as run fight13-38644 logs
/// them [R, 'an'/'aq' of three skeletons and a guard]:
/// - at the death quant `to_death`'s blend starts (START|TIME, its speed
///   the time, so the guard's `pose_to_ag_idle` shows `delta` of 0.07 s),
///   or, with no blend in the state (the skeletons), the death clip starts
///   at once (START), its frame already a quant on (`rate · delta`);
/// - a blend whose time passes its duration in the animation system's
///   quant ends there, and the FSM starts the death clip in the same quant;
/// - the death clip applies its frame and advances; a frame to apply past
///   its last stops it inside the animator's quant (0x1001f190: the clip
///   past its last frame at 116.70 stays a quant, then stops), and the `death`
///   state's `pose_from_death` starts (START|TIME 0.5, the 0.001 of a
///   target the bones are already near, 0x1001c020) with FINAL_DEATH: the
///   skeletons' 3.82 to 3.89 s and the guard's 2.66 s after death.
pub fn animate_death(m: &PoseModel, st: &mut PoseState, death: Option<DeathAnim>, delta: f32) -> Option<DeathAnim> {
    let dm = m.death?;
    let cur = st.pose.clone().unwrap_or_else(|| m.bind());
    let last = m.clips[dm.clip].last;
    let start_clip = |st: &mut PoseState| {
        st.pose = Some(m.clip(dm.clip, 0.0));
        DeathAnim::Clip { frame: m2_sim::num::st(dm.rate as f64 * delta as f64) }
    };
    let next = match death {
        None => {
            st.moving = None;
            st.idle_next = None;
            match dm.to_death {
                Some(to) => {
                    let dur = m.blend_dur(&cur, to);
                    st.pose = Some(blend(&cur, &m.target(to), (delta / dur).min(1.0)));
                    st.from = Some(cur);
                    DeathAnim::ToDeath { t: delta, dur }
                }
                None => start_clip(st),
            }
        }
        Some(DeathAnim::ToDeath { t, dur }) => {
            let t = m2_sim::num::st(t as f64 + delta as f64);
            match dm.to_death {
                Some(to) if t < dur => {
                    st.pose = Some(blend(st.from.as_ref().unwrap_or(&cur), &m.target(to), t / dur));
                    DeathAnim::ToDeath { t, dur }
                }
                _ => start_clip(st),
            }
        }
        Some(DeathAnim::Clip { frame }) => {
            let nf = m2_sim::num::st(frame as f64 + dm.rate as f64 * delta as f64);
            let shown = m.clip(dm.clip, frame.min(last));
            if frame > last {
                let to = dm.from_death.unwrap_or(BlendTo { clip: dm.clip, begin: false, dur: 0.5 });
                let dur = m.blend_dur(&shown, to);
                st.pose = Some(blend(&shown, &m.target(to), (delta / dur).min(1.0)));
                st.from = Some(shown);
                DeathAnim::From { t: delta, dur }
            } else {
                st.pose = Some(shown);
                DeathAnim::Clip { frame: nf }
            }
        }
        Some(DeathAnim::From { t, dur }) => {
            let t = m2_sim::num::st(t as f64 + delta as f64);
            if let Some(to) = dm.from_death {
                st.pose = Some(blend(st.from.as_ref().unwrap_or(&cur), &m.target(to), (t / dur).min(1.0)));
            }
            DeathAnim::From { t, dur }
        }
    };
    st.dirty = true;
    Some(next)
}
