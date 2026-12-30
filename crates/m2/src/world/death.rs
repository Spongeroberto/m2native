//! UnitDeath (Game::UnitDeath, ctor 0x552af0) [O]: a dead unit's phases.
//!
//! The phase (+0x1c) is 1 while the unit lives. Death sets 0 (0x553090:
//! notify 0x36, the FSM plays the death clip); the FSM's FINAL_DEATH
//! notify (0x37, handler 0x553950) sets 2. Every phase but 0, 1 and 7
//! arms the timer +0x40 at `now + round(seconds * 1000)` (0x420760, the
//! def's `long_phases`, [`super::defs::UnitDeath`]); the quant 0x553e90
//! moves on at its first quant at or past the deadline (0x4207a0), so a
//! phase ends up to a quant late and the next one starts from that
//! quant: 2 → 7 without a grave, else 2 → 6 (0x553730 spawns the
//! tombstone) → 4 → 5 → 7; 3 (resurrection) → 1. Phase 7 is the soul
//! (the entity goes to (1000, 0, 0), a dead hero to its kingdom's list).
//! [R r60-40840, record_death.js: every logged deadline is the quant
//! time of the change plus the phase's milliseconds; hero_warrior phase 2
//! at 475,576 → deadline 477,076, phase 6 armed at the quant past it
//! (479,620 = 477,120 + 2,500).]
//!
//! Phase 0 ends on FINAL_DEATH, which the port sends where its death
//! animation starts `pose_from_death` ([`World::final_death`]); [I] a unit
//! without a death animation waits the def's
//! [`super::defs::UnitDeath::clip_ms`]. The opacity floats (+0x48, +0x4c)
//! and the tombstone entity are not kept.

use serde::{Deserialize, Serialize};

use super::{Id, World};

/// A dead unit's UnitDeath phase and its timer's deadline (game ms).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Death {
    pub phase: u8,
    pub until: i64,
}

/// m2UnitDeath_ResurrectHealth / m2UnitDeath_ResurrectMana (0xacb480,
/// 0xacb450, both 80 from 0x88e968) [O]: the percent a resurrection adds.
pub const RESURRECT_PERCENT: f64 = 80.0;

impl World {
    /// A unit's UnitDeath phase: 1 alive, 0 to 6 dead, 7 gone (0x552c80);
    /// None for what is not a unit.
    pub fn death_phase(&self, id: Id) -> Option<u8> {
        let e = self.ents.get(&id)?;
        if !e.is_unit() {
            return None;
        }
        if let Some(d) = self.deaths.get(&id) {
            return Some(d.phase);
        }
        Some(if e.alive { 1 } else { 7 })
    }

    /// The unit died: phase 0 (0x553090 → notify 0x36). A unit with a
    /// death animation waits for its FINAL_DEATH ([`World::final_death`]);
    /// one without waits the def's clip time [I].
    pub(super) fn death_start(&mut self, id: Id, now: i64) {
        let Some(e) = self.ents.get(&id).filter(|e| e.is_unit()) else { return };
        let animated = e.def.pose.as_ref().is_some_and(|m| m.death.is_some());
        self.deaths.insert(id, Death { phase: 0, until: if animated { i64::MAX } else { now + e.def.death.clip_ms } });
    }

    /// The FSM's FINAL_DEATH notify (0x37, handler 0x553950: a FINAL_DEATH
    /// request in game mode sets phase 2) [O]: sent as the `death` state
    /// starts `pose_from_death`, once the death clip has passed its last
    /// frame ([`super::pose::animate_death`]). [R av2d-28544: phase 0 → 2
    /// after 3,143 ms for hero_warriors, 3,833 ms for an undead_skeleton.]
    pub(super) fn final_death(&mut self, id: Id, now: i64) {
        let Some(t) = self.ents.get(&id).map(|e| e.def.death.timer(2)) else { return };
        if let Some(d) = self.deaths.get_mut(&id).filter(|d| d.phase == 0) {
            *d = Death { phase: 2, until: now + t };
        }
    }

    /// The phases of dead units that have none (a save below
    /// STATE_VERSION 48 kept only the death time): the timers laid end to
    /// end from the death, without the quants' lateness [I].
    pub(super) fn derive_deaths(&mut self) {
        let now = self.now();
        let mut add = Vec::new();
        for e in self.ents.values() {
            let Some(t) = e.unit.as_ref().and_then(|u| u.died) else { continue };
            if e.alive || self.deaths.contains_key(&e.id) {
                continue;
            }
            let d = e.def.death;
            let (mut p, mut start) = (0u8, t);
            while p != 7 && now >= start + d.timer(p) {
                start += d.timer(p);
                p = d.next(p);
            }
            add.push((e.id, Death { phase: p, until: start + d.timer(p) }));
        }
        self.deaths.extend(add);
    }

    /// UnitDeath's quant (0x553e90) for every dead unit: a phase whose
    /// deadline came moves on, its successor timed from `now`. Returns the
    /// units that reached phase 7 (taken off the map by the caller).
    pub(super) fn death_quant(&mut self, now: i64) -> Vec<Id> {
        self.derive_deaths();
        let mut gone = Vec::new();
        let mut alive = Vec::new();
        let ids: Vec<Id> = self.deaths.keys().copied().collect();
        for id in ids {
            let Some(def) = self.ents.get(&id).map(|e| e.def.death) else {
                self.deaths.remove(&id);
                continue;
            };
            let d = self.deaths.get_mut(&id).unwrap();
            if d.phase != 7 && now < d.until {
                continue;
            }
            let p = if d.phase == 7 { 7 } else { def.next(d.phase) };
            *d = Death { phase: p, until: now + def.timer(p) };
            match p {
                7 => gone.push(id),
                1 => alive.push(id),
                // The tombstone's spawn (0x553730) adds the grave volume
                // (0x552d10): its bone version is not the volume's yet, so
                // the next zone timer remakes the box [O; R fight13-38644].
                6 => {
                    self.graves.insert(id);
                    if let Some(st) = self.poses.get_mut(&id) {
                        st.dirty = true;
                    }
                }
                _ => {}
            }
        }
        for id in alive {
            // Phase 1 (0x553090): the tombstone goes (0x552ef0), opacity 1,
            // notify 0x4e (the behaviour updates at once).
            self.deaths.remove(&id);
            if let Some(b) = self.ents.get_mut(&id).and_then(|e| e.unit.as_mut()).and_then(|u| u.behaviour.as_mut()) {
                b.is_force = true;
            }
        }
        for id in &gone {
            self.deaths.remove(id);
        }
        gone
    }

    /// A perk's `Resurrect` block (0x48ac10) [O]: a dead unit whose
    /// UnitDeath names a grave and stands in phase 4, 5 or 6 (the
    /// tombstone) rises where it lies: 0x553920(1) → phase 3, timed by
    /// `unit_resurrection` (+0x2c), which first adds
    /// [`RESURRECT_PERCENT`] of the maximum to the mana (0x554a80, a unit
    /// with a Mana extender) and, under 1 % health, to the health
    /// (0x554ab0): `((v / max) * 100 + 80) * max * 0.01`. The unit lives
    /// again from there (its health is above 0); phase 3 ends in phase 1.
    /// Returns whether it rose.
    pub(super) fn resurrect_in_place(&mut self, id: Id) -> bool {
        let now = self.now();
        let Some(e) = self.ents.get_mut(&id) else { return false };
        let def = e.def.death;
        let Some(d) = self.deaths.get_mut(&id) else { return false };
        if !def.grave || !matches!(d.phase, 4..=6) {
            return false;
        }
        *d = Death { phase: 3, until: now + def.timer(3) };
        let add = |v: f32, max: f32| m2_sim::num::st(((v as f64 / max as f64) * 100.0 + RESURRECT_PERCENT) * max as f64 * 0.01);
        if e.fighter.has_mana && e.fighter.max_mana > 0.0 {
            e.fighter.mana = add(e.fighter.mana, e.fighter.max_mana).min(e.fighter.max_mana);
        }
        if e.max_hp > 0.0 && (e.hp as f64 / e.max_hp as f64) * 100.0 < 1.0 {
            e.hp = add(e.hp, e.max_hp).min(e.max_hp);
        }
        e.alive = e.hp > 0.0;
        if let Some(u) = e.unit.as_mut() {
            u.died = None;
            u.task = None;
            u.pending = None;
            u.motion.cur = None;
            u.anim_ms = 0;
        }
        self.death_poses.remove(&id);
        if self.ents.get(&id).is_some_and(|e| e.def.hero) {
            self.party_revived(id);
        }
        true
    }
}
