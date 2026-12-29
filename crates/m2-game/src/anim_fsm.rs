//! A unit's AnimationsFSM as a graph: its states, their tags and links,
//! the subsets that enable and disable them, and the path search that
//! takes the FSM from its state to one carrying a request's tag (eFsm,
//! scene.dll, docs/simulation.md 4.8a).
//!
//! What the engine does [O, scene.dll]:
//! - `SwitchSubset` (0x100846e0) only sets each state's enabled bit (+8):
//!   1, then for each `{enable}`/`{disable}` rule of the subset whose tag
//!   the state carries, that rule's value (the last such rule wins). The
//!   state the FSM is in stays; the switch shows at its next path search.
//! - `Search` (0x10084e30) is a breadth-first walk from the current state:
//!   a state taken from the queue that carries the tag ends it (the
//!   current state itself gives an empty path, enabled or not); otherwise
//!   its links are queued from the last to the first, each when enabled
//!   and not reached in fewer steps. The path runs from the first state
//!   after the current one to the tagged one (StartPath 0x100853a0 pops it
//!   from the back).
//! - The legs (FootAnimFoot) call a state "move" when it carries the tag
//!   and is enabled (0x531020, 0x420180): a disabled move state is left
//!   at the next 'move' request (notify 0x36, 0x5315f0: the AnimationsFSM's
//!   own search 0x531350, then StartPath and Quant at once). That search is
//!   eFsm's but for one test: a state taken from the queue ends it only
//!   when it is enabled too (0x531433), so a disabled current state is
//!   searched past [O, Majesty2.exe assembly].

use m2_def::EntityDef;
use m2_sdl::{Node, Value};

/// A state's work (`StateWork`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Work {
    /// `{pose}`: a blend into its first clip's pose, the entry's speed the
    /// seconds.
    pub pose: bool,
    pub looped: bool,
    pub random: bool,
    /// The `AnimName` entries: clip (lower case), speed, count.
    pub anims: Vec<(String, f32, f32)>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct State {
    pub name: String,
    pub tags: Vec<String>,
    /// The states with a `{from "<this>"}`, in the order the file has them.
    pub next: Vec<u16>,
    pub work: Work,
}

/// One `{subset NAME {enable TAG} {disable TAG} ...}`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Subset {
    pub name: String,
    pub rules: Vec<(String, bool)>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Fsm {
    pub states: Vec<State>,
    pub subsets: Vec<Subset>,
    /// `{Start NAME}`.
    pub start: Option<u16>,
    /// `{WorkSubset NAME}`: the subset the FSM starts in.
    pub work_subset: Option<u8>,
}

fn name_of(n: &Node) -> Option<String> {
    n.value(0).and_then(Value::as_str).map(str::to_ascii_lowercase)
}

fn named<'a>(n: &'a Node, k: &'a str) -> impl Iterator<Item = &'a Node> + 'a {
    n.children().filter(move |c| c.name.eq_ignore_ascii_case(k))
}

impl Fsm {
    pub fn load(def: &EntityDef) -> Option<Fsm> {
        let fsm = def.component("FSM.AnimationsFSM")?;
        let mut f = Fsm::default();
        let mut froms: Vec<Vec<String>> = Vec::new();
        for s in named(fsm, "State") {
            let Some(name) = name_of(s) else { continue };
            if f.state(&name).is_some() {
                continue;
            }
            f.states.push(State { name, tags: named(s, "tag").filter_map(name_of).collect(), ..State::default() });
            froms.push(named(s, "from").filter_map(name_of).collect());
        }
        for (to, fr) in froms.iter().enumerate() {
            for n in fr {
                if let Some(i) = f.state(n) {
                    f.states[i as usize].next.push(to as u16);
                }
            }
        }
        for w in named(fsm, "StateWork") {
            let Some(i) = name_of(w).and_then(|n| f.state(&n)) else { continue };
            let has = |k: &str| named(w, k).next().is_some();
            let num = |e: &Node, k: &str| e.child(k).and_then(|c| c.value(0)).and_then(Value::as_f64).map(|v| v as f32);
            let anims = named(w, "AnimName").filter_map(|e| Some((name_of(e)?, num(e, "speed").unwrap_or(1.0), num(e, "count").unwrap_or(1.0)))).collect();
            f.states[i as usize].work = Work { pose: has("pose"), looped: has("looped"), random: has("random"), anims };
        }
        for s in named(fsm, "subset") {
            let Some(name) = name_of(s) else { continue };
            let rules = s
                .children()
                .filter_map(|r| {
                    let on = if r.name.eq_ignore_ascii_case("enable") {
                        true
                    } else if r.name.eq_ignore_ascii_case("disable") {
                        false
                    } else {
                        return None;
                    };
                    Some((name_of(r)?, on))
                })
                .collect();
            f.subsets.push(Subset { name, rules });
        }
        f.start = named(fsm, "Start").next().and_then(name_of).and_then(|n| f.state(&n));
        f.work_subset = named(fsm, "WorkSubset").next().and_then(name_of).and_then(|n| f.subset(&n));
        (!f.states.is_empty()).then_some(f)
    }

    pub fn state(&self, name: &str) -> Option<u16> {
        self.states.iter().position(|s| s.name.eq_ignore_ascii_case(name)).map(|i| i as u16)
    }

    pub fn subset(&self, name: &str) -> Option<u8> {
        self.subsets.iter().position(|s| s.name.eq_ignore_ascii_case(name)).map(|i| i as u8)
    }

    pub fn tagged(&self, s: u16, tag: &str) -> bool {
        self.states.get(s as usize).is_some_and(|st| st.tags.iter().any(|t| t.eq_ignore_ascii_case(tag)))
    }

    /// The state's enabled bit under `subset` (SwitchSubset 0x100846e0).
    pub fn enabled(&self, s: u16, subset: Option<u8>) -> bool {
        let Some(sub) = subset.and_then(|k| self.subsets.get(k as usize)) else { return true };
        let mut on = true;
        for (tag, v) in &sub.rules {
            if self.tagged(s, tag) {
                on = *v;
            }
        }
        on
    }

    /// Search (0x10084e30): the path from `from` to the nearest state
    /// carrying `tag`, `from` left out; empty when `from` carries it.
    pub fn search(&self, from: u16, tag: &str, subset: Option<u8>) -> Option<Vec<u16>> {
        self.walk(from, tag, subset, false)
    }

    /// The legs' search (AnimationsFSM 0x531350): as `search`, a tagged
    /// state ending it only when enabled.
    pub fn legs_search(&self, from: u16, tag: &str, subset: Option<u8>) -> Option<Vec<u16>> {
        self.walk(from, tag, subset, true)
    }

    fn walk(&self, from: u16, tag: &str, subset: Option<u8>, enabled_only: bool) -> Option<Vec<u16>> {
        let n = self.states.len();
        let mut dist = vec![-1i32; n];
        let mut back = vec![-1i32; n];
        let mut queue = std::collections::VecDeque::new();
        dist[from as usize] = 0;
        queue.push_back(from);
        while let Some(s) = queue.pop_front() {
            if self.tagged(s, tag) && (!enabled_only || self.enabled(s, subset)) {
                let mut path = Vec::new();
                let mut k = s as i32;
                while k != from as i32 && k >= 0 {
                    path.push(k as u16);
                    k = back[k as usize];
                }
                path.reverse();
                return Some(path);
            }
            let d = dist[s as usize];
            for &nx in self.states[s as usize].next.iter().rev() {
                if !self.enabled(nx, subset) {
                    continue;
                }
                let dn = dist[nx as usize];
                if dn < 0 || d + 1 < dn {
                    dist[nx as usize] = d + 1;
                    back[nx as usize] = s as i32;
                    queue.push_back(nx);
                }
            }
        }
        None
    }

    /// The looped state tagged `tag` that `subset` enables (the family's
    /// work state: `move_fight`, `idle_default`...).
    pub fn work_state(&self, tag: &str, subset: Option<u8>) -> Option<u16> {
        let sub = subset.and_then(|k| self.subsets.get(k as usize))?;
        (0..self.states.len() as u16).find(|&s| self.tagged(s, tag) && self.tagged(s, &sub.name) && self.enabled(s, subset) && self.states[s as usize].work.looped)
    }

    /// The `{pose}` state the path from `from` to `tag` enters the tagged
    /// state by (`pose_to_move_fight` from `idle_fight`).
    pub fn entry(&self, from: u16, tag: &str, subset: Option<u8>) -> Option<u16> {
        let p = self.legs_search(from, tag, subset)?;
        let k = p.len().checked_sub(2)?;
        self.states[p[k] as usize].work.pose.then_some(p[k])
    }
}
