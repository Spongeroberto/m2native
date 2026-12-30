//! The mission's triggers and quests (`m2_game::mission`), run against the
//! world: [`MissionWorld`] for the terms and actions the world can answer.
//!
//! Terms: Arrival (player units, tagged entities, entity models, any unit in
//! a zone), Annihilation (tagged, all tagged), Building exist, Building
//! upgrade, Tags count, Check health, Check player gold, Counter (days in
//! m2-game, raw here). Every term and action of the install's missions is
//! carried out (docs/missions.md §4-5): orders through `orders`, the script
//! state (locks, links, autofog, cut-scenes) in `mstate`. Anything else is
//! reported once as unsupported (`Event::Unsupported`).

use m2_game::mission::run::{Mission, MissionEvent, MissionWorld};
use m2_game::mission::{compare, Action, Props, QuestState, Term};
use m2_game::tasks::geom::disc_point;
use m2_sdl::Node;
use m2_sim::loco::V2;
use m2_sim::num::Lcg;

use super::mstate::ScriptFx;
use super::{ai, Event, Id, Kind, World, LONG_DAY};

/// Run the mission script for this quant and turn what it reports into
/// world events.
pub fn run(w: &mut World, now: i64) {
    let mut m = std::mem::replace(&mut w.mission, Mission::new(Default::default()));
    m.quant(&mut Adapter { w }, now);
    for ev in std::mem::take(&mut m.events) {
        let title = |name: &str| m.script.quest(name).map(|i| m.script.quests[i].data.title.clone()).unwrap_or_default();
        match ev {
            MissionEvent::QuestLaunched(q) => {
                let title = title(&q);
                w.events.push(Event::Quest { name: q, title, state: None });
            }
            MissionEvent::QuestDone { name, state } => {
                let title = title(&name);
                w.events.push(Event::Quest { name, title, state: Some(state == QuestState::Victory) });
            }
            MissionEvent::End { victory } => {
                w.outcome = Some(victory);
                w.events.push(Event::MissionEnd { victory });
            }
            MissionEvent::Unsupported(what) => w.events.push(Event::Unsupported(what)),
            MissionEvent::TriggerOn(_) | MissionEvent::Console(_) => {}
        }
    }
    w.mission = m;
}

/// A uniform pick in `0..n` from the synced generator.
fn draw(rng: &mut Lcg, n: usize) -> usize {
    ((rng.unit() * n as f64) as usize).min(n.saturating_sub(1))
}

struct Adapter<'a> {
    w: &'a mut World,
}

/// Whether `Building exist` counts a building (0x6eea00, REA
/// procedure_assembly ev_9c29a7d2...): one that is not `in_build` always
/// counts, and so does one being upgraded (upgrade count +0x208 > 0,
/// 0x544400). A building under its first construction (0x544290) counts
/// only when `completely_built` is off.
fn counts_as_built(in_build: bool, upgrades: i64, completely_built: bool) -> bool {
    !in_build || upgrades > 0 || !completely_built
}

/// SC_Pocket's per-target work (see the `pocket` action).
pub(crate) fn pocket(w: &mut World, targets: &[Id], inn: &str, out: &str) {
    let a = Adapter { w };
    let live = |t: &str| -> Vec<Id> { a.tagged(t).into_iter().filter(|l| a.w.ents.get(l).is_some_and(|e| e.alive)).collect() };
    let ins = live(inn);
    let outs: Vec<Id> = live(out).into_iter().filter(|l| a.w.ents.get(l).is_some_and(|e| e.door.is_some())).collect();
    let w = a.w;
    for &id in targets {
        let Some(at) = w.ents.get(&id).filter(|e| e.alive && e.unit.is_some()).map(|e| e.pos) else { continue };
        let d = |l: &Id| w.ents.get(l).map_or(f32::MAX, |e| libm::hypotf(e.pos.x - at.x, e.pos.y - at.y));
        let near = ins.iter().copied().min_by(|a, b| d(a).total_cmp(&d(b)));
        if outs.is_empty() {
            continue;
        }
        let o = outs[draw(&mut w.rng, outs.len())];
        let Some(exit) = w.ents.get(&o).and_then(|e| e.door) else { continue };
        if let Some(b) = near {
            super::orders::give(w, id, super::orders::Order::GoHome { building: b, out: exit });
        }
    }
}

pub(crate) fn has_tag(e: &super::Ent, tag: &str) -> bool {
    e.tags.iter().any(|t| t.eq_ignore_ascii_case(tag))
}

fn in_zone(p: V2, z: super::Zone) -> bool {
    let (dx, dy) = (p.x - z.center.x, p.y - z.center.y);
    dx * dx + dy * dy <= z.radius * z.radius
}

/// `eZone::Inside` (scene.dll 0x100dc450) [O]: the entity's circle (its
/// position and `xEntity::Radius`, `Def::zone_radius`) meets the zone's
/// area: it reads `xEntity::Radius(GetSuitableLinked(e))` and the entity's
/// +0x54/+0x58 before the 0x100dc5f0 test [O, REA scene.dll]. The Arrival
/// atoms test it (tagged 0x6faea0, named 0x6fab70; the raw-id ones 0x6fea50,
/// 0x6fed50, 0x6fee90 and 0x6f8eb0 call it too) [O, REA Majesty2.exe]. The
/// circle-circle test is taken as an overlap [I: the eCircle2 intersector
/// behind 0x100dc5f0 is not read; runB2-13-31660's boss_ogre fired
/// `ogre_is_near` at 25.6 s, 28.7 m from small_village's centre (r 20),
/// where its radius is 9.23 m] [R].
fn ent_in_zone(e: &super::Ent, z: super::Zone) -> bool {
    let (dx, dy) = (e.pos.x - z.center.x, e.pos.y - z.center.y);
    let r = z.radius + e.def.zone_radius;
    dx * dx + dy * dy <= r * r
}

impl Adapter<'_> {
    fn kingdom(&self, name: &str) -> Option<usize> {
        let name = name.trim();
        if name.eq_ignore_ascii_case("player") {
            return self.w.script_player().or_else(|| self.w.kingdoms.find("player"));
        }
        self.w.kingdoms.find(name)
    }

    fn zone(&self, p: &Props, key: &str) -> Option<super::Zone> {
        p.str(key).and_then(|z| self.w.zones.get(z.trim()).copied())
    }

    /// In the order of the scene's tagged-entity list (`World::tag_rank`).
    fn tagged(&self, tag: &str) -> Vec<Id> {
        let mut v: Vec<Id> = self.w.ents.values().filter(|e| has_tag(e, tag)).map(|e| e.id).collect();
        v.sort_by_key(|id| (self.w.tag_rank.get(id).copied().unwrap_or(u32::MAX), *id));
        v
    }

    /// The entities an action's `type` names: tag, zone, raw (def), script
    /// (the `entity.for_each` subject). A raw name matches the def exactly:
    /// every raw filter of the atoms compares xRaw::eId (RawId ==, e.g.
    /// 0x699770, 0x6d4be0, 0x6d73a0, 0x6db390, 0x6bd520, 0x6eea00), none
    /// reads EntityClasses, though the `_class` atoms are named so [O]. Dead ones too: the atoms' walks
    /// (GetEntitiesByTag, the unit_observer 0xb41cfc, the building_observer
    /// 0xacad98) never ask the health extender; of the action atoms only
    /// Fog of war (0x6910c0, 0x690eb0, 0x6921b0) and Cast spell (0x6de8d0)
    /// do (the only atom-range callers of IsAlive 0x43b6e0 or the health
    /// index 0x43a5d0 besides the counters) [O, REA callers].
    fn targets(&self, p: &Props, subject: Option<u32>) -> Vec<Id> {
        let ty = p.str("type").unwrap_or_else(|| "tag".into()).to_ascii_lowercase();
        let kingdom = p.str("kingdom").and_then(|k| self.kingdom(&k));
        let ok_k = |e: &super::Ent| kingdom.is_none() || e.kingdom == kingdom;
        match ty.as_str() {
            "script" => subject.into_iter().collect(),
            // The `_zone` atoms test eZone::Inside, the entity's circle
            // (`ent_in_zone`) [O, REA Majesty2.exe: health_lock_zone
            // 0x6ca1a0 -> 0x6c69c0, experience_zone 0x6d5a70 -> .. 0x6d4be0,
            // unit_action_zone 0x6b2b20 -> 0x6b0280 -> 0x6b1c20,
            // unit_perk_zone 0x6a6bc0 -> 0x6a3eb0 -> 0x6a5840,
            // unit_artefact_zone 0x6aece0 -> 0x6ac250 -> 0x6adaf0,
            // pocket_zone 0x6c4320 -> .. 0x6c1a20, go_safety_building_zone
            // 0x6d29a0 -> .. 0x6d1a50; the other zone actions taken alike: I].
            "zone" | "zones" => {
                let Some(z) = self.zone(p, "zone") else { return Vec::new() };
                let raws: Vec<String> = p.list("units").into_iter().chain(p.list("unit")).collect();
                self.w
                    .ents
                    .values()
                    .filter(|e| ok_k(e) && ent_in_zone(e, z) && (raws.is_empty() || raws.iter().any(|r| e.def.name.eq_ignore_ascii_case(r))))
                    .map(|e| e.id)
                    .collect()
            }
            "raw" | "class" | "name" => {
                let raws: Vec<String> = p.list("raw").into_iter().chain(p.list("entities")).chain(p.list("units")).chain(p.list("unit")).collect();
                self.w.ents.values().filter(|e| ok_k(e) && raws.iter().any(|r| e.def.name.eq_ignore_ascii_case(r))).map(|e| e.id).collect()
            }
            _ => match p.str("tag") {
                Some(t) if !t.is_empty() => self.tagged(&t),
                _ => Vec::new(),
            },
        }
    }

    /// `targets` for the atoms whose tag and raw (class) variants also
    /// take an optional `Zone`: an entity counts when the zone is not found
    /// or eZone::Inside holds (`ent_in_zone`) [O, REA Majesty2.exe: Delete
    /// entity tag 0x6d7710 -> 0x6d61e0 -> 0x6d66c0, class 0x6d81a0 -> ..
    /// 0x6d70a0; Waypoint tag 0x69d890 -> 0x69c0e0 -> 0x69c810 (and the
    /// order's collector 0x4c81c0); Change fraction 0x697e20; Update
    /// behaviour 0x6a1920 / 0x6a1a00; Update spawner 0x69e5b0 / 0x69e810].
    /// The script variants read no zone (Delete entity script 0x6d64a0).
    fn targets_zoned(&self, p: &Props, subject: Option<u32>) -> Vec<Id> {
        let mut v = self.targets(p, subject);
        let ty = p.str("type").unwrap_or_else(|| "tag".into()).to_ascii_lowercase();
        if !matches!(ty.as_str(), "script" | "zone" | "zones") {
            if let Some(z) = self.zone(p, "zone") {
                v.retain(|id| self.w.ents.get(id).is_some_and(|e| ent_in_zone(e, z)));
            }
        }
        v
    }

    fn spawn(&mut self, p: &Props) -> bool {
        let ty = p.str("spawn type").unwrap_or_default().to_ascii_lowercase();
        let zone = match ty.as_str() {
            "zone spawn" => self.zone(p, "zone"),
            "random zone" => {
                let zs: Vec<_> = p.list("zones").iter().filter_map(|z| self.w.zones.get(z.as_str()).copied()).collect();
                if zs.is_empty() {
                    None
                } else {
                    Some(zs[draw(&mut self.w.rng, zs.len())])
                }
            }
            // Effects only (no gameplay).
            "fx spawn" => return true,
            _ => return false,
        };
        let Some(zone) = zone else { return true };
        let count = p.num("count").unwrap_or(1.0).max(0.0) as usize;
        let Some(raw) = p.str("entities") else { return true };
        let kingdom = p.str("nationality").and_then(|k| self.kingdom(&k));
        let tag = p.str("tag").filter(|t| !t.is_empty());
        for _ in 0..count {
            // SpawnInZone 0x6b5690 [O]: eSpawn at the zone's centre (the
            // creation draws: name 0x568240, random stats 0x66c840), then,
            // for a `unit`-class entity (0x572040), the zone's
            // RandomInsidePoint (a circle: geometry.dll 0x10007940, one disc
            // point, no retry), the land height there and the placement
            // 0x421ca0 = 0x421ac0(e, p, p), whose origin is the point
            // itself, so it always draws the facing (2 draws). Order
            // checked against run H [R loadsteps13h-22716: 0x5687fc,
            // 0x568829, 0x66c841.., 0x100077d4 x2, 0x421b93, 0x421bb3 per
            // spawned hero]. The placement's push-out (0x421a40) is not
            // ported [I].
            let at = zone.center;
            // A building def goes down as a building (a lair, a spawner),
            // anything else as a unit [I: eSpawn makes whatever the def is].
            let vfs = self.w.vfs.clone();
            let building = self.w.defs.get(&vfs, &raw).is_some_and(|d| d.is_building());
            let id = if building { self.w.spawn_building_at(&raw, at, V2::new(1.0, 0.0), kingdom) } else { self.w.spawn_unit_at(&raw, at, kingdom, None) };
            if let Some(id) = id.filter(|id| self.w.ents.get(id).is_some_and(|e| e.has_class("unit"))) {
                let q = disc_point(&mut self.w.rng, (zone.center.x, zone.center.y), zone.radius);
                let q = V2::new(q.0, q.1);
                let d = m2_game::buildings::hire::production::spawn_direction([q.x, q.y, 0.0], [q.x, q.y, 0.0], &mut self.w.rng);
                let z = self.w.ground(q);
                if let Some(e) = self.w.ents.get_mut(&id) {
                    e.pos = q;
                    e.z = z;
                    let l = (d[0] * d[0] + d[1] * d[1]).sqrt();
                    if l > 0.0 {
                        e.fwd = V2::new(d[0] / l, d[1] / l);
                    }
                }
            }
            if let Some(id) = id {
                if let Some(e) = self.w.ents.get_mut(&id) {
                    if let Some(t) = &tag {
                        e.tags.push(t.clone());
                    }
                    // A spawned def with a spawner extender (08_exp_03's
                    // `null_spawner`, then given programs by "Set spawn
                    // prog") runs it like a map building's [I].
                    if let Some((l, g)) = e.def.spawner.clone() {
                        e.spawner = Some(m2_game::buildings::spawn::exec::SpawnerExtender::new(&l, &g));
                        e.spawner_on = true;
                    }
                }
            }
        }
        true
    }

    /// The cut-scene mode for `secs` (StartCSS 0x5516f0; one at a time).
    /// StartCSS (0x5516f0; nothing while one plays, state 1 or 2):
    /// `{m2SetGameSpeed 1}{m2ClipCam 0}{m2GlobalHealthLock 1}{m2FadeOut
    /// <m2CSSFadeTime>}` and the GUI hidden, shuttered and locked (0x551630).
    /// Returns false when a cinematic is already on.
    fn cinematic(&mut self, name: &str, secs: f32) -> bool {
        if self.w.script.cinematic.is_some() {
            return false;
        }
        let start = self.w.now();
        let until = start + (secs.max(0.0) as f64 * 1000.0) as i64;
        self.w.script.cinematic = Some(super::mstate::Cinematic { name: name.to_owned(), until, start, skipping: false });
        // `{m2GlobalHealthLock 1}` locks every health again.
        self.w.script.global_unlocked.clear();
        self.w.clock.stack.clear();
        self.w.clock.speed = 1.0;
        // Hiding the GUI (StartCSS's 0x551630) refreshes the entity card
        // (0x5d9540 from 0x623aad), whose tax counters' first sync pushes
        // their captions into the local kingdom (`Kingdom::sync_hud_caps`)
        // [R caps-tp-42012: 0x551630 -> 0x5d9540 -> batch 0x7b4250 ->
        // SetIndex 0x7b41a0 -> 0x7b3d40 -> 0x7b3820 -> listener 0x5d9430
        // "25$" / "10$" in the first StartCSS's quant; FinishCSS and later
        // castle-card openings fire nothing. caps-s3-44428 (single_03, no
        // cut-scene): no fire in 100 s with the castle card opened twice].
        self.w.sync_hud_caps();
        true
    }

    /// Entities with `tag_key`'s tag, filtered by `raw_key`'s defs when given.
    fn tagged_raw(&self, p: &Props, tag_key: &str, raw_key: &str) -> Vec<Id> {
        let raws = p.list(raw_key);
        let Some(tag) = p.str(tag_key).filter(|t| !t.is_empty()) else { return Vec::new() };
        self.w
            .ents
            .values()
            .filter(|e| e.alive && has_tag(e, &tag) && (raws.is_empty() || raws.iter().any(|r| e.def.name.eq_ignore_ascii_case(r))))
            .map(|e| e.id)
            .collect()
    }

    /// `Attack entity`: by zone, AttackEntityInZone on the zone circle with
    /// r and 1.25 r (0x4c7d10 / 0x4c7e30); by raw or tag, attacker i takes
    /// target i mod n (0x682ae0) [O; the target order: I, nearest first].
    fn attack(&mut self, p: &Props) {
        use super::orders::{give, Order};
        let attackers = self.tagged_raw(p, "attacker_tag", "attacker_raw");
        let ty = p.str("type").unwrap_or_default().to_ascii_lowercase();
        let zone = self.zone(p, "attacking_zone");
        if ty == "zone" {
            let Some(z) = zone else { return };
            for id in attackers {
                give(self.w, id, Order::AttackZone { center: z.center, internal: z.radius, external: z.radius * 1.25 });
            }
            return;
        }
        let mut targets: Vec<Id> = if ty == "raw" {
            let k = p.str("attacking_kingdom").and_then(|k| self.kingdom(&k));
            let raws = p.list("attacking_raw");
            self.w.ents.values().filter(|e| ai::attackable(e) && (k.is_none() || e.kingdom == k) && raws.iter().any(|r| e.def.name.eq_ignore_ascii_case(r))).map(|e| e.id).collect()
        } else {
            self.tagged_raw(p, "attacking_tag", "attacking_raw").into_iter().filter(|t| self.w.ents.get(t).is_some_and(ai::attackable)).collect()
        };
        // The raw variant (0x6d90d0 -> 0x6db390) keeps the targets for
        // which eZone::Inside holds [O]; the tag variants (0x6d8a30,
        // 0x682ff0) never read a zone (no eZones::Find or eZone call) [O],
        // so a tag attack takes its targets wherever they stand.
        if let Some(z) = zone.filter(|_| ty == "raw") {
            targets.retain(|t| self.w.ents.get(t).is_some_and(|e| ent_in_zone(e, z)));
        }
        if targets.is_empty() || attackers.is_empty() {
            return;
        }
        let from = self.w.ents[&attackers[0]].pos;
        targets.sort_by(|a, b| {
            let (pa, pb) = (self.w.ents[a].pos, self.w.ents[b].pos);
            super::nav::dist(pa, from).total_cmp(&super::nav::dist(pb, from)).then(a.cmp(b))
        });
        for (i, id) in attackers.into_iter().enumerate() {
            give(self.w, id, Order::Attack { target: targets[i % targets.len()] });
        }
    }

    /// `Protect entity`: by raw, each protector protects the nearest
    /// protected entity (0x6815.. loop above 0x4c7f20) with the radius [O];
    /// by tag, the shuffled list below.
    fn protect(&mut self, p: &Props) {
        use super::orders::{give, Order};
        let radius = p.num("protect_radius").unwrap_or(20.0) as f32;
        let ty = p.str("type").unwrap_or_default().to_ascii_lowercase();
        let protected: Vec<Id> = if ty == "raw" {
            let k = p.str("protected_kingdom").and_then(|k| self.kingdom(&k));
            let raws = p.list("protected_raw");
            self.w.ents.values().filter(|e| e.alive && (k.is_none() || e.kingdom == k) && raws.iter().any(|r| e.def.name.eq_ignore_ascii_case(r))).map(|e| e.id).collect()
        } else {
            self.tagged(&p.str("protected_tag").unwrap_or_default()).into_iter().filter(|t| self.w.ents.get(t).is_some_and(|e| e.alive)).collect()
        };
        // Neither protect atom (tag 0x6bd000, raw 0x6bd520, nor 0x6be600,
        // 0x6bf7e0, 0x6bfab0, 0x6bff40, 0x4c7f20 below them) calls
        // eZones::Find or eZone [O]: `protected_zone` is not read.
        let mut protected = protected;
        if ty != "raw" {
            // The tag variant (0x6be600) [O]: the protected entities of the
            // kingdom, then std::random_shuffle (0x5b6fe0) with the synced
            // generator 0x4e26d0 (`(r >> 8) % n`, no draw for n = 0):
            // element i (from 1) swaps with element `gen(i + 1)`. Protector
            // k then protects shuffled entity k mod n (0x4c7f20 each) [O].
            // Two draws for 13's three elf_guild entities [R
            // loadsteps13h-22716, site 0x4e26d0]. Both lists in the tagged
            // list's order (`World::tag_rank`); run J's state gives the
            // game's pairs with it [R loadsteps13j-44792].
            if let Some(k) = p.str("protected_kingdom").and_then(|k| self.kingdom(&k)) {
                protected.retain(|t| self.w.ents.get(t).is_some_and(|e| e.kingdom == Some(k)));
            }
            if protected.is_empty() {
                return;
            }
            protected.sort_by_key(|id| (self.w.tag_rank.get(id).copied().unwrap_or(u32::MAX), *id));
            for i in 1..protected.len() {
                let n = i as u32 + 1;
                let j = ((self.w.rng.next_raw() >> 8) % n) as usize;
                protected.swap(i, j);
            }
            let mut protectors = self.tagged_raw(p, "protector_tag", "protector_raw");
            protectors.sort_by_key(|id| (self.w.tag_rank.get(id).copied().unwrap_or(u32::MAX), *id));
            for (k, id) in protectors.into_iter().enumerate() {
                give(self.w, id, Order::Protect { target: protected[k % protected.len()], radius });
            }
            return;
        }
        for id in self.tagged_raw(p, "protector_tag", "protector_raw") {
            let from = self.w.ents[&id].pos;
            let target = protected
                .iter()
                .filter(|t| **t != id)
                .min_by(|a, b| super::nav::dist(self.w.ents[a].pos, from).total_cmp(&super::nav::dist(self.w.ents[b].pos, from)).then(a.cmp(b)))
                .copied();
            if let Some(target) = target {
                give(self.w, id, Order::Protect { target, radius });
            }
        }
    }

    /// SC_SetSpawnProg / SC_SetRndSpawnProg (0x6b9aa0 script subject,
    /// 0x6b9b70 tag, 0x6ba6a0 raw) [O]: the targets, only those inside `Zone`
    /// when it names a zone. Each gets a `spawner_extender` if it has none
    /// (0x6b9a50). Then both lists are set (0x689dd0 local, 0x68a340
    /// global), even to an empty name when the property is missing; each set
    /// drops the old executors (timers, spawned units, first wave). The random
    /// variant (0x6bbc40) draws per entity, `(r >> 8) % n` on the synced
    /// randomizer, local first, and leaves a side with an empty list as it was.
    fn set_spawn_prog(&mut self, p: &Props, subject: Option<u32>, random: bool) {
        let local = p.str("spawn_prog").unwrap_or_default();
        let global = p.str("global_prog").unwrap_or_default();
        // The random raw variant (0x6b9490 -> 0x6bc350, any kingdom) walks
        // the building_observer (0xacad98 +0x38): raw match, then the zone
        // (null or eZone::Inside), then 0x6bbc40, which adds the
        // spawner_extender (0x6b9a50) and draws [O, REA assembly: the
        // decompiler drops the call at 0x6bc603 as unreachable].
        let zone = self.zone(p, "zone");
        let mut ids = self.targets(p, subject);
        // eZone::Inside in 0x6b9aa0, 0x6b9b70, 0x6ba6a0 and the random
        // 0x6bc040 / 0x6bc0f0 [O].
        if let Some(z) = zone {
            ids.retain(|id| self.w.ents.get(id).is_some_and(|e| ent_in_zone(e, z)));
        }
        for id in ids {
            let mut pick = |s: &str| -> Option<String> {
                if !random {
                    return Some(s.to_owned());
                }
                let v: Vec<&str> = s.split_whitespace().collect();
                if v.is_empty() {
                    return None;
                }
                let r = (self.w.rng.next_raw() >> 8) as usize % v.len();
                Some(v[r].to_owned())
            };
            let (l, g) = (pick(&local), pick(&global));
            if let Some(e) = self.w.ents.get_mut(&id) {
                let sp = e.spawner.get_or_insert_with(|| m2_game::buildings::spawn::exec::SpawnerExtender::new("", ""));
                if let Some(l) = l {
                    sp.local_names = l;
                    sp.locals.clear();
                }
                if let Some(g) = g {
                    sp.global_names = g;
                    sp.globals.clear();
                }
            }
        }
    }
}

impl MissionWorld for Adapter<'_> {
    fn randomization(&self) -> bool {
        self.w.randomization
    }

    fn term(&mut self, t: &Term, _subject: Option<u32>) -> Option<bool> {
        let p = &t.props;
        let w = &*self.w;
        let op = p.str("operation").unwrap_or_else(|| ">=".into());
        Some(match t.name.as_str() {
            "arrival" => {
                let observe = p.str("observe type").unwrap_or_default().to_ascii_lowercase();
                let Some(zone) = self.zone(p, "zone") else {
                    // 0x6fab70 packs true when eZones::Find finds no zone,
                    // but in the game single_01's visit_mage (an `or` with a
                    // zone-less, name-less Named entity arrival) stays
                    // unlaunched for 400 s (oracle record_quests.js) [O]; why
                    // the empty zone id is not "not found" there is [U].
                    return Some(false);
                };
                let kingdom = p.str("kingdom").and_then(|k| self.kingdom(&k));
                let inside = |e: &&super::Ent| e.alive && e.visible() && ent_in_zone(e, zone);
                let n = match observe.as_str() {
                    "player unit" => {
                        let k = kingdom.or(w.script_player());
                        w.ents.values().filter(inside).filter(|e| e.is_unit() && e.kingdom.is_some() && e.kingdom == k).count()
                    }
                    "tagged entity" => {
                        let tag = p.str("tag").unwrap_or_default();
                        w.ents.values().filter(inside).filter(|e| has_tag(e, &tag)).count()
                    }
                    "entity model" => {
                        let raws: Vec<String> = p.list("raw").into_iter().chain(p.list("entities")).collect();
                        w.ents.values().filter(inside).filter(|e| raws.iter().any(|r| e.def.name.eq_ignore_ascii_case(r))).count()
                    }
                    _ => w.ents.values().filter(inside).filter(|e| e.is_unit()).count(),
                };
                n as f64 >= p.num("count").unwrap_or(1.0).max(1.0)
            }
            // eAtom_SC_AllTagAnnihilation 0x6fd320: true unless a tagged
            // entity is alive; eAtom_SC_TagAnnihilation 0x6fd120: true when a
            // tagged entity is dead.
            "annihilation" => {
                let tag = p.str("tag").unwrap_or_default();
                let all = p.str("entity type").is_some_and(|s| s.eq_ignore_ascii_case("all tagged"));
                let mut tagged = w.ents.values().filter(|e| has_tag(e, &tag));
                if all {
                    !tagged.any(|e| e.alive)
                } else {
                    tagged.any(|e| !e.alive)
                }
            }
            "building exist" | "building upgrade" => {
                let kingdom = p.str("kingdom").and_then(|k| self.kingdom(&k));
                let b = p.str("building").unwrap_or_default();
                let zone = self.zone(p, "zone");
                // 0x6eea00: a named zone that is not found logs an error and
                // leaves the result false.
                if zone.is_none() && p.str("zone").is_some_and(|z| !z.is_empty()) {
                    return Some(false);
                }
                let completely = t.name == "building exist" && p.flag("completely_built");
                let level = p.num("upgrade");
                let n = w
                    .ents
                    .values()
                    .filter(|e| e.kind == Kind::Building && e.alive && e.kingdom.is_some() && (kingdom.is_none() || e.kingdom == kingdom))
                    .filter(|e| b.is_empty() || e.def.name.eq_ignore_ascii_case(&b))
                    // Building exist (0x6eea00) intersects the zone's area
                    // with the building's position (Vec2) [O]; Building
                    // upgrade (sc_building_upgrade_tag 0x6ed7d0 -> 0x6ec790,
                    // _class 0x6edb90 -> 0x6ecca0) tests eZone::Inside [O].
                    .filter(|e| zone.is_none_or(|z| if t.name == "building upgrade" { ent_in_zone(e, z) } else { in_zone(e.pos, z) }))
                    .filter(|e| counts_as_built(e.in_build, e.upgrade.unwrap_or(0), completely))
                    .filter(|e| level.is_none_or(|l| e.upgrade.unwrap_or(0) as f64 + 1.0 >= l))
                    .count();
                let want = p.num("count").unwrap_or(1.0);
                if t.name == "building upgrade" {
                    n as f64 >= want
                } else {
                    compare(&op, n as f64, want)
                }
            }
            // st_tags_count (0x6b3880 -> 0x6b35d0) [O]: the tagged entities
            // that are not units (0x572040), or units whose health extender
            // is alive (+0x18), compared by 0x687660; a ruin still counts.
            "tags count" => {
                let tag = p.str("tag").unwrap_or_default();
                let n = w.ents.values().filter(|e| has_tag(e, &tag) && (!e.is_unit() || e.alive)).count();
                compare(&op, n as f64, p.num("value").unwrap_or(0.0))
            }
            "check health" => {
                let tag = p.str("tag").unwrap_or_default();
                let want = p.num("health").unwrap_or(0.0);
                // SC_CheckHealth (0x6f7bb0): the percent rounded; == and !=
                // with a 0.05 tolerance; every tagged entity re-packs the
                // result, so the last one decides [O].
                let mut r = false;
                for e in w.ents.values().filter(|e| has_tag(e, &tag)) {
                    let pct = (e.hp as f64 / (e.max_hp as f64).max(1e-6) * 100.0).round();
                    r = match op.trim() {
                        "==" => (pct - want).abs() < 0.05,
                        "!=" => (pct - want).abs() >= 0.05,
                        _ => compare(&op, pct, want.round()),
                    };
                }
                r
            }
            "check player gold" => {
                let k = p.str("kingdom").and_then(|k| self.kingdom(&k)).or(w.script_player());
                compare(&op, w.treasury(k) as f64, p.num("value").unwrap_or(0.0))
            }
            // raw_counter (0x7071f0 / 0x706bf0): the kingdom's built
            // buildings and its units (corpses too) of the defs equal
            // `count`; tags_counter (0x7064c0, 0x705e00): the entities with
            // the tag (units only while alive) equal `count` [O].
            "counter" => {
                let ty = p.str("type").unwrap_or_default().to_ascii_lowercase();
                let want = p.num("count").unwrap_or(0.0);
                if ty == "tags" || ty == "tag" {
                    let tag = p.str("tag").unwrap_or_default();
                    let n = w.ents.values().filter(|e| has_tag(e, &tag) && (!e.is_unit() || e.alive)).count();
                    return Some(n as f64 == want);
                }
                let raws = p.list("raw");
                if raws.is_empty() {
                    return None;
                }
                let k = p.str("kingdom").and_then(|k| self.kingdom(&k));
                let is = |r: &str| raws.iter().any(|x| x.eq_ignore_ascii_case(r));
                // Buildings: the building_observer walk 0x538110 (called
                // with 1) takes those with a building extender, which a
                // ruin no longer has (0x544c30 deletes it), and leaves out
                // one under its first construction (in_build, no upgrade,
                // 0x544400) [O, REA assembly 0x53825c..0x53828a]. Units:
                // the kingdom's unit_observer list (0x711330 -> 0x711b70,
                // raw match, no health test), which UnitDeath leaves only
                // at phase 7, when the corpse goes (0x553090 sends
                // 0x6ad12d; handler 0x711500), so a corpse still counts.
                // Orders queued at a guild are TradeOrders, not entities
                // (the hero is made at progress 1, 0x5862a0), and do not
                // count [O].
                let n = w
                    .ents
                    .values()
                    .filter(|e| (k.is_none() || e.kingdom == k) && is(&e.def.name))
                    .filter(|e| match e.kind {
                        Kind::Building => e.alive && counts_as_built(e.in_build, e.upgrade.unwrap_or(0), true),
                        _ if e.is_unit() => w.death_phase(e.id) != Some(7),
                        _ => false,
                    })
                    .count();
                n as f64 == want
            }
            // SC_CheckUnitLevel (tag 0x6f5e10, name 0x6f5fd0, raw 0x6f6070):
            // some matching entity has at least `level` [O].
            "check level" => {
                let want = p.num("level").unwrap_or(1.0);
                self.targets(p, _subject).iter().filter_map(|id| w.ents.get(id)).any(|e| e.level as f64 >= want)
            }
            // SC_CheckAITaskType{All,Any}Tag (0x6f8a30 / 0x6f8b00, count
            // 0x6f8eb0): the tagged entities (in the zone) running the task;
            // all: every one of them (and at least one), any: one [O].
            "ai task active" => {
                let tag = p.str("tag").unwrap_or_default();
                let zone = self.zone(p, "zone");
                let task = p.str("task").unwrap_or_default().to_ascii_lowercase();
                // 0x6f8eb0 tests eZone::Inside [O].
                let list: Vec<&super::Ent> = w.ents.values().filter(|e| has_tag(e, &tag) && zone.is_none_or(|z| ent_in_zone(e, z))).collect();
                let pass = list.iter().filter(|e| ai_task_is(e, &task)).count();
                let all = p.str("type").is_some_and(|s| s.to_ascii_lowercase().starts_with("all"));
                !list.is_empty() && if all { pass == list.len() } else { pass > 0 }
            }
            // SC_FlagExist{Raw,Tag,Zone} (raw 0x700060; entity walk 0x700ad0, prize
            // functor 0x700a50): a
            // flag of the kingdom, of the type, worth at least `cost`, on a
            // matching entity (or in the zone) [O].
            "flag exist" => {
                let Some(k) = p.str("kingdom").and_then(|k| self.kingdom(&k)) else { return Some(false) };
                let kind = p.str("flag_type").unwrap_or_default().to_ascii_lowercase();
                let cost = p.num("cost").unwrap_or(0.0);
                let ty = p.str("type").unwrap_or_default().to_ascii_lowercase();
                let zone = self.zone(p, "zone");
                let tag = p.str("tag").unwrap_or_default();
                let raws = p.list("raw");
                w.flags.iter().filter(|f| f.kingdom == k && flag_kind_is(f.kind, &kind) && f.reward as f64 >= cost).any(|f| {
                    let t = f.target.and_then(|t| w.ents.get(&t));
                    match ty.as_str() {
                        // sc_flag_exist_zone (0x702b20 -> 0x700140 ->
                        // 0x700f50) asks eZone::Inside of each entity of
                        // three scene lists, then the prize functor 0x700a50
                        // [O]: the flag's target's circle; a flag without a
                        // target by its position [I].
                        "zone" => zone.is_some_and(|z| t.map_or(in_zone(f.pos, z), |t| ent_in_zone(t, z))),
                        // The raw walk 0x700060 -> 0x700ad0 visits every entity whose
                        // raw matches, all of them when no raw is given (the eId is
                        // then invalid and the test skipped), and the functor
                        // 0x700a50 asks each for the kingdom's prize of that flag
                        // type (orders 0x429440 for attack / protect, the flag
                        // entity's own extender 0x4d0ee0 / 0x4d0ea0 for explore and
                        // fear) [O]: so with no raw any such flag counts
                        // (11_tutorial's quest "flag").
                        "raw" => raws.is_empty() || t.is_some_and(|t| raws.iter().any(|r| t.def.name.eq_ignore_ascii_case(r))),
                        _ => t.is_some_and(|t| has_tag(t, &tag)),
                    }
                })
            }
            // SC_InventionExist{Raw,Tag} (0x6f17e0 / 0x6f18c0, functor
            // 0x6f1bd0): some matching building of the kingdom has the
            // invention in its own lab [O].
            "invention exist" => {
                let Some(k) = p.str("kingdom").and_then(|k| self.kingdom(&k)) else { return Some(false) };
                let inv = p.str("invention").unwrap_or_default();
                let inv = inv.trim();
                self.targets(p, _subject)
                    .iter()
                    .filter_map(|id| w.ents.get(id))
                    .any(|e| e.kind == Kind::Building && e.kingdom == Some(k) && (w.invented_at(e.id, inv) || w.invented_at(e.id, &inv.replace(' ', "_"))))
            }
            // SC_PalyerSpellCasted (0x703f00..0x704180): the last spell cast
            // (event 0x6ddd29) is this one; never reset [O].
            "player spell casted" => {
                let s = p.str("spell").unwrap_or_default();
                w.script.last_spell.as_deref().is_some_and(|l| l.eq_ignore_ascii_case(&s))
            }
            _ => return None,
        })
    }

    fn action(&mut self, a: &Action, subject: Option<u32>) -> bool {
        let p = &a.props;
        match a.name.as_str() {
            "play ambient" => {
                if let Some(s) = p.str("ambient") {
                    self.w.script.ambient_now = Some(s.clone());
                    self.w.events.push(Event::Ambient(s));
                }
            }
            // type action: sc_play_action_music (0x6e8120); fallback or
            // none: sc_play_fallback_music (0x6e8490).
            "play music" if p.str("type").is_some_and(|t| t.eq_ignore_ascii_case("action")) => {
                if let Some(track) = p.list("music").into_iter().next() {
                    let fade_in = p.num("fade_in").unwrap_or(0.0) as f32;
                    let fade_out = p.num("fade_out").unwrap_or(0.0) as f32;
                    self.w.events.push(Event::MusicAction { track, fade_in, fade_out });
                }
            }
            "play music" => {
                let tracks = p.list("music");
                let pause_min = p.num("pause_min").unwrap_or(20.0) as f32;
                let pause_max = p.num("pause_max").unwrap_or(40.0) as f32;
                self.w.script.music_now = Some((tracks.clone(), pause_min, pause_max));
                self.w.events.push(Event::Music { tracks, pause_min, pause_max });
            }
            // SC_MessageBox (0x6ea810): GAME_MSG (M2MessageBox, queued by
            // 0x5de410) for the local player's kingdom with the title, the
            // text and the picture; closing it runs CloseM2MsgBox [O].
            "message box" => {
                let k = p.str("kingdom").and_then(|k| self.kingdom(&k));
                if k.is_some() && k == self.w.player {
                    let message = p.str("message").unwrap_or_default();
                    let title = p.str("title").unwrap_or_default();
                    // 0x6ea810: a `Video` takes the picture's place.
                    let picture = match p.str("video").filter(|v| !v.is_empty()) {
                        Some(v) => format!("{}{v}", super::VIDEO_PICTURE),
                        None => p.str("picture").unwrap_or_default(),
                    };
                    let waits = !self.w.script.multiplayer;
                    if waits {
                        self.w.script.boxes.push((title.clone(), message.clone(), picture.clone()));
                    }
                    self.w.events.push(Event::MessageBox { title, message, picture, waits });
                }
            }
            // eAtom_show_advisor 0x6e73c0 → 0x6e6da0: the same GAME_MSG box
            // as Message box (0x5de4d0 → queue 0x5de410), shown unless the
            // kingdom is found and is not the local player's; with
            // `pause_script` the script is suspended until the box's close
            // event 0x6ddd35 names it (0x6e7010 sets +0x2d) [O].
            "show advisor" => {
                let k = p.str("kingdom").and_then(|k| self.kingdom(&k));
                if k.is_none() || k == self.w.player {
                    let message = p.str("message").unwrap_or_default();
                    let title = p.str("title").unwrap_or_default();
                    let picture = p.str("picture").unwrap_or_default();
                    let waits = p.flag("pause_script") && !self.w.script.multiplayer;
                    if waits {
                        self.w.script.boxes.push((title.clone(), message.clone(), picture.clone()));
                    }
                    self.w.events.push(Event::MessageBox { title, message, picture, waits });
                }
            }
            "spawn" => return self.spawn(p),
            "set spawn prog" => self.set_spawn_prog(p, subject, false),
            "set rnd spawn prog" => self.set_spawn_prog(p, subject, true),
            "update spawner" => {
                let on = !p.str("state").is_some_and(|s| s.eq_ignore_ascii_case("off"));
                for id in self.targets_zoned(p, subject) {
                    if let Some(e) = self.w.ents.get_mut(&id) {
                        e.spawner_on = on;
                    }
                }
            }
            "go safety building" => {
                let Some(lair) = p.str("logovo_tag") else { return true };
                let Some(home) = self.tagged(&lair).into_iter().next() else { return true };
                // 0x4c7c30: a golem GoSafetyBuildingTask order into the
                // lair (the game's ogre walks in and waits there until its
                // waypoint order, record_ogre.js) [O][R].
                for id in self.targets(p, subject) {
                    if let Some(e) = self.w.ents.get_mut(&id) {
                        e.home = Some(home);
                    }
                    super::orders::give(self.w, id, super::orders::Order::GoSafety { building: home });
                }
            }
            "change player gold" | "player.change_gold" | "add gold" => {
                let gold = p.num("gold").or_else(|| p.num("value")).unwrap_or(0.0) as f32;
                let k = p.str("kingdom").and_then(|k| self.kingdom(&k)).or(self.w.script_player());
                if let Some((ki, k)) = k.and_then(|ki| self.w.kingdoms.list.get_mut(ki).map(|k| (ki, k))) {
                    let _ = m2_game::economy::treasure::Keeper::add(k, m2_game::economy::treasure::Kind::Money, gold);
                    self.w.events.push(super::Event::Gold { kingdom: ki, amount: gold });
                }
            }
            // SC_ChangeFraction (0x697e20 per entity) [O]: only an entity
            // with an EntityNationality extender (index 0x40fcf0, whose
            // getter 0x40fdf0 logs "with out nationality") is set
            // (0x65c980). The tag, raw and script variants (0x697fa0,
            // 0x698140, 0x698300) first look New_kingdom up in the
            // kingdoms list (0x654bb0): a name no kingdom has, or an empty
            // one, logs "can not find kingdom" and changes nothing.
            "change fraction" => {
                let Some(k) = p.str("new_kingdom").and_then(|k| self.kingdom(&k)) else { return true };
                for id in self.targets_zoned(p, subject) {
                    if let Some(e) = self.w.ents.get_mut(&id).filter(|e| e.def.nationality) {
                        e.kingdom = Some(k);
                        self.w.events.push(super::Event::KingdomChanged { id, kingdom: k });
                    }
                }
            }
            // SC_DeleteEntity (tag 0x6d7710 -> 0x6d66c0, script 0x6d64a0):
            // xEntity::Delete, not a death [O].
            "delete entity" => {
                for id in self.targets_zoned(p, subject) {
                    self.w.delete_entity(id);
                }
            }
            "diplomacy" => {
                let (Some(a), Some(b)) = (p.str("first").and_then(|k| self.kingdom(&k)), p.str("second").and_then(|k| self.kingdom(&k))) else { return true };
                let war = p.str("relation").is_some_and(|r| r.eq_ignore_ascii_case("enemy") || r.eq_ignore_ascii_case("war") || r == "1");
                if a != b && a < self.w.war.len() && b < self.w.war.len() {
                    self.w.war[a][b] = war;
                    self.w.war[b][a] = war;
                }
            }
            // Orders (golem strategy): AI/Tasks/Utils/Functional.cpp, `orders`.
            "waypoint" => {
                let Some(path) = p.str("path") else { return true };
                let mode = super::orders::waypoint_mode(&p.str("mode").unwrap_or_default());
                for id in self.targets_zoned(p, subject) {
                    super::orders::give(self.w, id, super::orders::Order::Waypoint { path: path.clone(), mode });
                }
            }
            "attack entity" => self.attack(p),
            "protect entity" => self.protect(p),
            // eAtom_sc_everyday_behaviour_* (0x6a1670 / 0x6a1920 / 0x6a1a00):
            // SetStrategy(1), back to the unit's own life [O].
            "update behaviour" => {
                for id in self.targets_zoned(p, subject) {
                    self.w.script.orders.remove(&id);
                    set_everyday(self.w, id);
                }
            }
            // SC_Eperience: LevelExt::AddXP(count) with its level-ups (0x56a460) [O].
            "experience" => {
                let xp = p.num("count").unwrap_or(0.0) as f32;
                for id in self.targets(p, subject) {
                    self.w.add_experience(id, xp);
                }
            }
            // SC_HealthLock (0x6c7680): lock sets Health +0x2d (0x674fd0);
            // unlock clears +0x2d and the cut-scene's global +0x2e
            // (0x675010, 0x675090); a locked health ignores every change [O].
            "health lock" => {
                let lock = !p.str("mode").is_some_and(|m| m.eq_ignore_ascii_case("unlock"));
                for id in self.targets(p, subject) {
                    if lock {
                        self.w.script.health_locked.insert(id);
                    } else {
                        self.w.script.health_locked.remove(&id);
                        if self.w.script.cinematic.is_some() {
                            self.w.script.global_unlocked.insert(id);
                        }
                    }
                }
            }
            // SC_UnitPerk (0x6a44d0): PerkExt::Add 0x66dfc0 / Remove 0x66d9f0 [O].
            "unit perk" => {
                let Some(perk) = p.str("perk") else { return true };
                let add = !p.str("mode").is_some_and(|m| m.eq_ignore_ascii_case("remove"));
                let now = self.w.now();
                let db = self.w.defs.perks.clone();
                for id in self.targets(p, subject) {
                    if add {
                        self.w.add_perk(id, &perk, now);
                    } else {
                        self.w.remove_perk(id, &perk);
                    }
                    if let Some(e) = self.w.ents.get_mut(&id) {
                        e.fighter.refresh_cache(&db);
                    }
                    self.w.perk_locks(id, now);
                }
            }
            // SC_UnitAction (0x6b0830): ActionManager add 0x70d110 / remove
            // 0x70c900 [O]. The port switches the def's action on or off;
            // an action the def does not list is kept aside.
            "unit action" => {
                let Some(act) = p.str("action") else { return true };
                let add = !p.str("mode").is_some_and(|m| m.eq_ignore_ascii_case("remove"));
                for id in self.targets(p, subject) {
                    let Some(e) = self.w.ents.get_mut(&id) else { continue };
                    match e.def.actions.iter().position(|a| a.name.eq_ignore_ascii_case(&act)) {
                        Some(i) if i < e.fighter.active.len() => e.fighter.active[i] = add,
                        _ => self.w.script.given.entry(id).or_default().push(format!("action {act}")),
                    }
                }
            }
            // SC_UnitArtefact (0x6ac4e0 / 0x6ab920): add = 0x47c530 (make
            // the artefact by name 0x47c3a0, AddItem 0x6483c0, Activate
            // vt+0x28 puts its perk on), remove = 0x47c5a0 (0x648930 by
            // name). SC_UnitElixir (0x6a9f80): mode 0 makes the elixir by
            // name (0x6a7950) and AddItem, mode 1 removes it by name
            // (0x6a7800). Only units with an M2Inventory take them [O].
            "unit artefact" | "unit elixir" => {
                let key = if a.name == "unit artefact" { "artefact" } else { "elixir" };
                let items = p.list(key);
                let add = !p.str("mode").is_some_and(|m| m.eq_ignore_ascii_case("remove"));
                let db = self.w.defs.perk_items.clone();
                for id in self.targets(p, subject) {
                    if self.w.ents.get(&id).is_none_or(|e| e.unit.is_none()) {
                        continue;
                    }
                    for it in &items {
                        if add {
                            match db.item(it) {
                                Some(item) => self.w.give_item(id, item),
                                None => self.w.script.given.entry(id).or_default().push(format!("{key} {it}")),
                            }
                        } else {
                            self.w.remove_item_named(id, it);
                        }
                    }
                }
            }
            // SC_Pocket (0x6c25f0) [O]: for each target, the nearest
            // living `in_logovo` lair (0x6c1a20 -> 0x6c1910, distance from
            // the unit) and a random `out_logovo` one with a Home extender
            // (0x6c20d0, one global draw; the In lair is not excluded; none:
            // the "Sewers have not Home extender" error), whose door bone
            // (0x5441b0) is the way out; then the order "GoHomeTask"
            // (0x4b6100(0), 0x4b8eb0, ExecuteOrder 0x4b4e40) on the unit's
            // behaviour. [I] the Home extender test is a door.
            "pocket" => {
                let tag = |k: &str| p.str(k).filter(|t| !t.eq_ignore_ascii_case("null"));
                let (Some(inn), Some(out)) = (tag("in_logovo_tag"), tag("out_logovo_tag")) else { return true };
                let targets = self.targets(p, subject);
                pocket(self.w, &targets, &inn, &out);
            }
            // SC_CastSpell (core 0x6ddf20): the spell's effects for the
            // current player at each tagged entity, a random zone of the
            // list, or the script entity; no mana or gold [O].
            "cast spell" => {
                let Some(s) = p.str("spell").and_then(|n| self.w.spells.get(&n).cloned()) else { return true };
                let Some(k) = self.w.script_player() else { return true };
                let ty = p.str("type").unwrap_or_default().to_ascii_lowercase();
                let at: Vec<(V2, Option<Id>)> = match ty.as_str() {
                    "zone" | "zones" => {
                        let zs: Vec<_> = p.list("zone").iter().filter_map(|z| self.w.zones.get(z.as_str()).copied()).collect();
                        if zs.is_empty() {
                            Vec::new()
                        } else {
                            vec![(zs[draw(&mut self.w.rng, zs.len())].center, None)]
                        }
                    }
                    _ => self.targets(p, subject).into_iter().filter_map(|id| self.w.ents.get(&id).filter(|e| e.alive).map(|e| (e.pos, Some(id)))).collect(),
                };
                for (pos, picked) in at {
                    let targets = self.w.spell_targets(k, &s, pos, picked);
                    self.w.cast_effects(k, &s, pos, &targets);
                }
            }
            // eAtom_SC_Regal_Artefact (0x6dd0c0): RegalList add (at most 50)
            // or remove [O].
            "player.regal_artefact" => {
                let (Some(k), Some(art)) = (p.str("kingdom").and_then(|k| self.kingdom(&k)), p.str("artefact")) else { return true };
                let add = !p.str("mode").is_some_and(|m| m.eq_ignore_ascii_case("remove"));
                let l = self.w.script.regal.entry(k).or_default();
                if add {
                    if !l.iter().any(|x| x.eq_ignore_ascii_case(&art)) && l.len() < 50 {
                        l.push(art);
                    }
                } else {
                    l.retain(|x| !x.eq_ignore_ascii_case(&art));
                }
            }
            // SC_LinkZone (0x6cae20): the zones move with the first tagged
            // entity (the "zone_linker" extender) [O; following: I].
            "link zone" => {
                let Some(e) = self.targets(p, subject).into_iter().next() else { return true };
                for z in p.list("zone") {
                    self.w.script.zone_links.insert(z, e);
                }
            }
            // SC_LinkFx (0x6cca00): an effect on a bone; presentation only.
            "link fx" => {
                let fx = p.str("fx").unwrap_or_default();
                let bone = p.str("bone").unwrap_or_else(|| "root".into());
                let add = !p.str("mode").is_some_and(|m| m.eq_ignore_ascii_case("remove"));
                for id in self.targets(p, subject) {
                    self.w.events.push(Event::Script(ScriptFx::LinkFx { entity: id, fx: fx.clone(), bone: bone.clone(), add }));
                }
            }
            // gui.lock_item (0x6dc330): interface buttons locked or unlocked.
            "gui.lock_item" => {
                let buttons = p.list("button");
                let lock = !p.str("mode").is_some_and(|m| m.eq_ignore_ascii_case("unlock"));
                for b in &buttons {
                    if lock {
                        self.w.script.gui_locked.insert(b.clone());
                    } else {
                        self.w.script.gui_locked.remove(b);
                    }
                }
                self.w.events.push(Event::Script(ScriptFx::GuiLock { buttons, lock }));
            }
            // entity.spawn "name": an effect entity at the script entity.
            "entity.spawn" => {
                let name = a.args.first().and_then(|v| v.as_str()).map(str::to_owned).or_else(|| p.str("name")).unwrap_or_default();
                let at = subject.and_then(|s| self.w.ents.get(&s)).map(|e| e.pos).or_else(|| self.w.script_player().map(|k| self.w.caster_point(k))).unwrap_or(V2::new(0.0, 0.0));
                self.w.events.push(Event::Script(ScriptFx::SpawnFx { name, at }));
            }
            // entity.delete: xEntity::Delete of the script entity [O].
            "entity.delete" => {
                for id in subject.into_iter().chain(self.targets(p, None).into_iter().filter(|_| p.str("type").is_some())) {
                    self.w.delete_entity(id);
                }
            }
            // SC_FogOfWar (zones 0x6915c0, tag 0x6910c0): open the zones (their
            // circle) or each tagged entity's visor disc for the kingdom and
            // its allies, for good (OpenZone 0x59c920); the tag walk skips an
            // entity whose health extender says dead (0x43b6e0) [O].
            "fog of war" => {
                let Some(k) = p.str("kingdom").and_then(|k| self.kingdom(&k)) else { return true };
                let ty = p.str("type").unwrap_or_default().to_ascii_lowercase();
                if ty == "tag" || ty == "name" {
                    let discs: Vec<(V2, f32)> = self
                        .tagged(&p.str("tag").unwrap_or_default())
                        .into_iter()
                        .filter_map(|id| self.w.ents.get(&id))
                        .filter(|e| e.alive)
                        .filter_map(|e| e.visor.filter(|v| !v.disabled).map(|v| (e.pos, v.radius)))
                        .collect();
                    for (at, r) in discs {
                        self.w.open_fog(k, at, r);
                    }
                } else {
                    for z in p.list("zone") {
                        if let Some(z) = self.w.zones.get(z.as_str()).copied() {
                            self.w.open_fog(k, z.center, z.radius);
                        }
                    }
                }
            }
            // SC_LinkedCameraTrajectory (0x6943e0): the first matching entity
            // carries the camera along the trajectory; the game goes into
            // the cut-scene mode (StartCSS 0x5516f0: HUD hidden, input locked,
            // speed 1, every health locked) until it ends [O].
            "camera.linked_trajectory" => {
                let trajectory = p.str("trajectory").unwrap_or_default();
                let ty = p.str("type").unwrap_or_default().to_ascii_lowercase();
                let entity = if ty == "raw" {
                    let raws = p.list("entities");
                    self.w.ents.values().find(|e| raws.iter().any(|r| e.def.name.eq_ignore_ascii_case(r))).map(|e| e.id)
                } else {
                    self.targets(p, subject).into_iter().next()
                };
                let keys = self.w.script.trajectories.get(&trajectory.to_ascii_lowercase()).cloned().unwrap_or_default();
                // LinkedCameraPlayer::Start (0x5506f0) restarts the camera
                // and calls StartCSS, which does nothing while one plays.
                self.cinematic(&format!("camera {trajectory}"), super::mstate::keys_len(&keys));
                self.w.events.push(Event::Script(ScriptFx::Camera { trajectory, entity, keys }));
            }
            // A cut-scene's camera keys (played by `css.play`).
            "css.play" | "camera.trajectory" | "branch" => {}
            _ => return false,
        }
        true
    }

    fn select(&mut self, selector: &Node) -> Vec<u32> {
        // `{selector {source step_select} {items {tag {tag X}} ...}}`.
        let mut out = Vec::new();
        if let Some(items) = selector.child("items") {
            for it in items.children() {
                if it.name.eq_ignore_ascii_case("tag") {
                    if let Some(tag) = it.child("tag").and_then(|t| t.value(0)).and_then(|v| v.as_str()) {
                        out.extend(self.tagged(tag).into_iter().filter(|id| self.w.ents.get(id).is_some_and(|e| e.alive)));
                    }
                }
            }
        }
        out
    }

    fn entity_exists(&self, id: u32) -> bool {
        self.w.ents.contains_key(&(id as super::Id))
    }

    fn random(&mut self, n: u32) -> u32 {
        draw(&mut self.w.rng, n.max(1) as usize) as u32
    }

    fn random_mod(&mut self, n: u32) -> u32 {
        (self.w.rng.next_raw() >> 8) % n.max(1)
    }

    fn day_seconds(&self) -> f64 {
        LONG_DAY as f64
    }

    /// The new-day events so far: SC_Counter `{type days}` (0x707a40 →
    /// 0x7079a0) is a DaysScriptCounter that adds one on each new-day event
    /// 0x6ad085 (0x707460) [O], so a day lasts the days counter's
    /// `trunc(L*1000)` plus the firing quant's overshoot and one quant, not a
    /// plain 45 s (08_exp_03's day-9 tavern at 408.42 s on the game's 250 ms
    /// quants at speed 4, r49c) [R].
    fn day(&self) -> i64 {
        self.w.days.day as i64
    }

    /// The days counter's deadline (0x677a90 sends 0x6ad085 there), or a
    /// day from now while it restarts.
    fn next_day_ms(&self, now: i64) -> i64 {
        match self.w.days.deadline {
            0 => now + (LONG_DAY as f64 * 1000.0) as i64,
            d => d.max(now),
        }
    }

    /// `entity/css/NAME.def`: `{css <commands>}`; its camera keys go to the
    /// screen and the cut-scene mode lasts as long as they do.
    fn css_commands(&mut self, name: &str) -> Option<Vec<m2_game::mission::Cmd>> {
        let path = format!("entity/css/{}.def", name.trim().to_ascii_lowercase());
        let doc = self.w.vfs.read(&path).ok().and_then(|b| m2_sdl::parse(&b).ok())?;
        let css = doc.nodes().find(|n| n.name.eq_ignore_ascii_case("css"))?;
        // Camera keys at the top or in a `branch` (the cut-scene's parallel
        // thread: in the install it only ever holds a camera.trajectory).
        let keys: Vec<_> = css
            .children()
            .flat_map(|c| if c.name.eq_ignore_ascii_case("branch") { c.children().collect::<Vec<_>>() } else { vec![c] })
            .filter(|c| c.name.eq_ignore_ascii_case("camera.trajectory"))
            .flat_map(super::mstate::camera_keys)
            .collect();
        let len = super::mstate::keys_len(&keys);
        self.cinematic(&format!("css {name}"), len);
        self.w.events.push(Event::Script(ScriptFx::CutScene { name: name.to_owned(), keys }));
        m2_game::mission::parse_commands(Some(css)).ok()
    }

    /// SC_MessageBox atom 0x6ea810: while a cut-scene plays the box waits
    /// (suspended, not shown) [O].
    fn holds(&mut self, a: &Action) -> bool {
        let fading = self.w.now() < self.w.script.fade_until;
        a.name == "message box" && (self.w.script.cinematic.is_some() || fading) && !self.w.script.multiplayer
    }

    /// 0x6ea810: a box for the local player suspends the script until the
    /// player closes it, outside multiplayer; a box for another kingdom
    /// shows nothing and goes on [O].
    fn waits_for_player(&mut self, a: &Action) -> bool {
        if self.w.script.multiplayer {
            return false;
        }
        if a.name == "show advisor" {
            let k = a.props.str("kingdom").and_then(|k| self.kingdom(&k));
            return a.props.flag("pause_script") && (k.is_none() || k == self.w.player);
        }
        if a.name != "message box" {
            return false;
        }
        // No kingdom: the box is not shown and nothing waits (0x654bb0
        // finds no player).
        let k = a.props.str("kingdom").and_then(|k| self.kingdom(&k));
        k.is_some() && k == self.w.player
    }

    fn is_player_kingdom(&self, name: &str) -> bool {
        let k = self.kingdom(name);
        k.is_some() && k == self.w.player
    }
}

/// AITaskType checkers (0x6f93e0): protect → ProtectEntityTask, sleep →
/// SleepTask, aggressive → the strategy's attack mode [O; names I].
fn ai_task_is(e: &super::Ent, task: &str) -> bool {
    use m2_game::behaviour::ids::TaskKind as K;
    let Some(u) = e.unit.as_ref() else { return false };
    let cur = u.task.as_ref().map(|t| t.kind);
    match task {
        "protect" | "protect_entity" => cur == Some(K::ProtectEntity),
        "sleep" => cur == Some(K::Sleep),
        _ => u.task.as_ref().is_some_and(|t| t.fight.is_some()) || cur == Some(K::AttackEntity) || cur == Some(K::AttackEntityInZone),
    }
}

/// SC_FlagType: `attack`, `protect`, `fear`, `explore`.
fn flag_kind_is(k: m2_game::targets::flags::FlagKind, s: &str) -> bool {
    use m2_game::targets::flags::FlagKind as F;
    matches!((k, s), (F::Attack, "attack") | (F::Protect, "protect") | (F::Fear, "fear") | (F::Explore, "explore"))
}

/// Terms the mission runner answers itself (`m2_game::mission::run`).
const RUNNER_TERMS: &[&str] = &["mission start", "autolaunch", "randomization", "trigger complete", "quest complete", "random"];
/// Actions the mission runner carries out itself.
const RUNNER_ACTIONS: &[&str] = &["update trigger", "update quest", "win mission", "lose mission"];

/// Every term and action of the mission's script, tried once against this
/// world: the names the world does not know (for the install test that
/// runs every mission).
pub fn coverage(w: &mut World) -> Vec<String> {
    use m2_game::mission::{Cmd, Cond};
    fn conds<'a>(c: &'a Cond, out: &mut Vec<&'a Term>) {
        match c {
            Cond::And(v) | Cond::Or(v) => v.iter().for_each(|c| conds(c, out)),
            Cond::Not(c) => conds(c, out),
            Cond::Term(t) => out.push(t),
            _ => {}
        }
    }
    fn cmds<'a>(l: &'a [Cmd], ts: &mut Vec<&'a Term>, acts: &mut Vec<&'a Action>) {
        for c in l {
            match c {
                Cmd::If { cond, body } | Cmd::While { cond, body } => {
                    conds(cond, ts);
                    cmds(body, ts, acts);
                }
                Cmd::ForEach { body, .. } | Cmd::Rnd(body) => cmds(body, ts, acts),
                Cmd::Action(a) => acts.push(a),
                _ => {}
            }
        }
    }
    let script = w.mission.script.clone();
    let (mut ts, mut acts) = (Vec::new(), Vec::new());
    for t in &script.triggers {
        conds(&t.cond, &mut ts);
        cmds(&t.actions, &mut ts, &mut acts);
    }
    for q in &script.quests {
        for c in [&q.launch, &q.victory, &q.defeat] {
            conds(c, &mut ts);
        }
        cmds(&q.on_victory, &mut ts, &mut acts);
        cmds(&q.on_defeat, &mut ts, &mut acts);
    }
    let mut missing = Vec::new();
    let mut ad = Adapter { w };
    for t in ts {
        let days = t.name == "counter" && t.props.str("type").is_some_and(|s| s.eq_ignore_ascii_case("days"));
        if !RUNNER_TERMS.contains(&t.name.as_str()) && !days && ad.term(t, None).is_none() {
            missing.push(format!("term {}", t.name));
        }
    }
    for a in acts {
        if !RUNNER_ACTIONS.contains(&a.name.as_str()) && !ad.action(a, None) {
            missing.push(format!("action {}", a.name));
        }
    }
    missing.sort();
    missing.dedup();
    missing
}
#[cfg(test)]
mod tests {
    use super::counts_as_built;

    /// A script's Spawn of a building def puts down a building, with its
    /// spawner (08_exp_03's `null_spawner`), not a unit.
    #[test]
    fn install_script_spawns_buildings() {
        let Some(vfs) = m2_game::install::vfs() else { return };
        let mut w = crate::world::World::load(std::sync::Arc::new(vfs), "map/single_missions/single_01", 0.0, 1).unwrap();
        let z = crate::world::Zone { center: m2_sim::loco::V2::new(40.0, 40.0), radius: 3.0 };
        w.zones.insert("probe_zone".into(), z);
        let before = w.ents.len();
        let s = |k: &str, v: &str| (k.to_owned(), Some(m2_sdl::Value::Str(v.to_owned())));
        let props = m2_game::mission::Props(vec![s("spawn type", "zone spawn"), s("zone", "probe_zone"), s("entities", "logovo_wolf")]);
        assert!(super::Adapter { w: &mut w }.spawn(&props));
        assert_eq!(w.ents.len(), before + 1);
        let e = w.ents.values().max_by_key(|e| e.id).unwrap();
        assert_eq!((e.def.name.as_str(), e.kind), ("logovo_wolf", crate::world::Kind::Building));
        assert!(e.spawner.is_some());
    }

    /// Set spawn prog (0x6b9b70 / 0x6ba6a0, 0x689dd0, 0x68a340): only the
    /// targets inside `Zone`, both lists set (a missing one emptied), old
    /// executors dropped; the random variant keeps a side with no list
    /// (by tag 0x6bc0f0, by raw 0x6bc350 -> 0x6bbc40).
    #[test]
    fn install_set_spawn_prog_sets_both_lists_in_the_zone() {
        let Some(vfs) = m2_game::install::vfs() else { return };
        let mut w = crate::world::World::load(std::sync::Arc::new(vfs), "map/single_missions/single_01", 0.0, 1).unwrap();
        let s = |k: &str, v: &str| (k.to_owned(), Some(m2_sdl::Value::Str(v.to_owned())));
        let mut lairs = Vec::new();
        for (name, x) in [("za", 40.0), ("zb", 60.0)] {
            w.zones.insert(name.into(), crate::world::Zone { center: m2_sim::loco::V2::new(x, 40.0), radius: 3.0 });
            let props = m2_game::mission::Props(vec![s("spawn type", "zone spawn"), s("zone", name), s("entities", "logovo_wolf")]);
            assert!(super::Adapter { w: &mut w }.spawn(&props));
            let id = w.ents.values().max_by_key(|e| e.id).unwrap().id;
            let sp = w.ents.get_mut(&id).unwrap().spawner.as_mut().unwrap();
            sp.local_names = "old_local".into();
            sp.global_names = "old_global".into();
            lairs.push(id);
        }
        let names = |w: &crate::world::World, id| {
            let sp = w.ents[&id].spawner.as_ref().unwrap();
            (sp.local_names.clone(), sp.global_names.clone())
        };
        let set = m2_game::mission::Props(vec![s("type", "raw"), s("raw", "logovo_wolf"), s("zone", "za"), s("spawn_prog", "wolves")]);
        super::Adapter { w: &mut w }.set_spawn_prog(&set, None, false);
        assert_eq!(names(&w, lairs[0]), ("wolves".into(), String::new()));
        assert_eq!(names(&w, lairs[1]), ("old_local".into(), "old_global".into()));
        let rnd = m2_game::mission::Props(vec![s("type", "raw"), s("raw", "logovo_wolf"), s("zone", "zb"), s("global_prog", "a b c")]);
        let draws = w.rng;
        super::Adapter { w: &mut w }.set_spawn_prog(&rnd, None, true);
        let (l, g) = names(&w, lairs[1]);
        assert_eq!(l, "old_local");
        assert!(["a", "b", "c"].contains(&g.as_str()), "{g}");
        assert_ne!(w.rng, draws, "the random raw variant draws");
        assert_eq!(names(&w, lairs[0]), ("wolves".into(), String::new()));
        w.ents.get_mut(&lairs[1]).unwrap().tags.push("probe_lair".into());
        let rnd = m2_game::mission::Props(vec![s("type", "tag"), s("tag", "probe_lair"), s("zone", "zb"), s("global_prog", "a b c")]);
        super::Adapter { w: &mut w }.set_spawn_prog(&rnd, None, true);
        let (l, g) = names(&w, lairs[1]);
        assert_eq!(l, "old_local");
        assert!(["a", "b", "c"].contains(&g.as_str()), "{g}");
    }

    /// The zone tests that go through eZone::Inside take the entity's
    /// circle (`ent_in_zone`, xEntity::Radius), the others its position:
    /// single_01's castle (radius 8.78, its farthest bone) against a 3 m
    /// zone 11 m off its centre. A `type zone` target and Building upgrade
    /// (0x6ec790 / 0x6ecca0) find it; Building exist (0x6eea00, a Vec2
    /// test) does not.
    #[test]
    fn install_zone_terms_take_the_entity_circle_where_the_game_does() {
        use m2_game::mission::run::MissionWorld;
        let Some(vfs) = m2_game::install::vfs() else { return };
        let mut w = crate::world::World::load(std::sync::Arc::new(vfs), "map/single_missions/single_01", 0.0, 1).unwrap();
        let castle = w.ents.values().find(|e| e.alive && e.kingdom == w.player && e.has_class("castle")).unwrap();
        let (cid, cpos, r) = (castle.id, castle.pos, castle.def.zone_radius);
        assert!((r - 8.784).abs() < 0.01, "{r}");
        let z = crate::world::Zone { center: m2_sim::loco::V2::new(cpos.x + 11.0, cpos.y), radius: 3.0 };
        assert!(!super::in_zone(cpos, z) && super::ent_in_zone(&w.ents[&cid], z));
        w.zones.insert("probe_zone".into(), z);
        let s = |k: &str, v: &str| (k.to_owned(), Some(m2_sdl::Value::Str(v.to_owned())));
        let targets = m2_game::mission::Props(vec![s("type", "zone"), s("zone", "probe_zone"), s("units", "castle")]);
        assert_eq!(super::Adapter { w: &mut w }.targets(&targets, None), vec![cid]);
        let term = |name: &str| m2_game::mission::Term {
            name: name.into(),
            props: m2_game::mission::Props(vec![s("kingdom", "player"), s("building", "castle"), s("zone", "probe_zone")]),
            inverse: false,
            uid: 0,
        };
        assert_eq!(super::Adapter { w: &mut w }.term(&term("building upgrade"), None), Some(true));
        assert_eq!(super::Adapter { w: &mut w }.term(&term("building exist"), None), Some(false));
    }

    /// A raw name matches the def only, not a def with that class:
    /// hero_mage_caravan has the class `caravan`, but `raw caravan` takes
    /// only the caravan (RawId ==, 0x6d73a0 / 0x699770).
    #[test]
    fn install_raw_names_match_the_def_not_its_class() {
        let Some(vfs) = m2_game::install::vfs() else { return };
        let vfs = std::sync::Arc::new(vfs);
        let mut w = crate::world::World::load(vfs.clone(), "map/single_missions/single_01", 0.0, 1).unwrap();
        assert!(w.defs.get(&vfs, "hero_mage_caravan").unwrap().has_class("caravan"));
        let cpos = w.ents.values().find(|e| e.alive && e.kingdom == w.player && e.has_class("castle")).unwrap().pos;
        let free: Vec<m2_sim::loco::V2> = (1..40).flat_map(|r| (0..16).map(move |a| (r, a))).map(|(r, a)| {
            let a = a as f32 * std::f32::consts::TAU / 16.0;
            m2_sim::loco::V2::new(cpos.x + 20.0 + libm::cosf(a) * r as f32, cpos.y + libm::sinf(a) * r as f32)
        }).filter(|q| w.walkable(*q)).take(2).collect();
        let caravan = w.spawn_unit_at("caravan", free[0], w.player, None).unwrap();
        let mage = w.spawn_unit_at("hero_mage_caravan", free[1], w.player, None).unwrap();
        let s = |k: &str, v: &str| (k.to_owned(), Some(m2_sdl::Value::Str(v.to_owned())));
        let props = m2_game::mission::Props(vec![s("type", "raw"), s("entities", "caravan")]);
        let got = super::Adapter { w: &mut w }.targets(&props, None);
        assert!(got.contains(&caravan) && !got.contains(&mage), "{got:?}");
    }

    /// The raw counter (0x706bf0 -> 0x538110 with 1) leaves out a building
    /// under its first construction.
    #[test]
    fn install_raw_counter_takes_built_buildings_and_corpses() {
        use m2_game::mission::run::MissionWorld;
        let Some(vfs) = m2_game::install::vfs() else { return };
        let mut w = crate::world::World::load(std::sync::Arc::new(vfs), "map/single_missions/single_01", 0.0, 1).unwrap();
        let cid = w.ents.values().find(|e| e.alive && e.kingdom == w.player && e.has_class("castle")).unwrap().id;
        let s = |k: &str, v: &str| (k.to_owned(), Some(m2_sdl::Value::Str(v.to_owned())));
        let term = m2_game::mission::Term {
            name: "counter".into(),
            props: m2_game::mission::Props(vec![s("type", "raw"), s("raw", "castle"), s("kingdom", "player"), s("count", "1")]),
            inverse: false,
            uid: 0,
        };
        assert_eq!(super::Adapter { w: &mut w }.term(&term, None), Some(true));
        let e = w.ents.get_mut(&cid).unwrap();
        e.in_build = true;
        e.upgrade = Some(0);
        assert_eq!(super::Adapter { w: &mut w }.term(&term, None), Some(false));
        w.ents.get_mut(&cid).unwrap().upgrade = Some(1);
        assert_eq!(super::Adapter { w: &mut w }.term(&term, None), Some(true));
        // A unit counts until its corpse goes (UnitDeath phase 7); a hire
        // queued at a guild is not an entity and does not count.
        let cpos = w.ents[&cid].pos;
        let p = (1..40).flat_map(|r| (0..16).map(move |a| (r, a))).map(|(r, a)| {
            let a = a as f32 * std::f32::consts::TAU / 16.0;
            m2_sim::loco::V2::new(cpos.x + 20.0 + libm::cosf(a) * r as f32, cpos.y + libm::sinf(a) * r as f32)
        }).find(|q| w.walkable(*q)).unwrap();
        let rat = w.spawn_unit_at("beast_rat", p, w.player, None).unwrap();
        let rats = |n: &str| m2_game::mission::Term {
            name: "counter".into(),
            props: m2_game::mission::Props(vec![s("type", "raw"), s("raw", "beast_rat"), s("kingdom", "player"), s("count", n)]),
            inverse: false,
            uid: 0,
        };
        assert_eq!(super::Adapter { w: &mut w }.term(&rats("1"), None), Some(true));
        w.kill(rat, None);
        assert_eq!(super::Adapter { w: &mut w }.term(&rats("1"), None), Some(true));
        w.deaths.get_mut(&rat).unwrap().phase = 7;
        assert_eq!(super::Adapter { w: &mut w }.term(&rats("0"), None), Some(true));
    }

    /// Attack entity by tag (0x6d8a30, 0x682ff0) and both Protect entity
    /// atoms (0x6bd000, 0x6bd520) read no zone: a target outside
    /// `attacking_zone` / `protected_zone` is still taken. Attack by raw
    /// (0x6d90d0 -> 0x6db390) keeps only targets inside its zone.
    #[test]
    fn install_attack_by_tag_and_protect_ignore_their_zone() {
        use crate::world::{ai, orders};
        let Some(vfs) = m2_game::install::vfs() else { return };
        let mut w = crate::world::World::load(std::sync::Arc::new(vfs), "map/single_missions/single_01", 0.0, 1).unwrap();
        let cpos = w.ents.values().find(|e| e.alive && e.kingdom == w.player && e.has_class("castle")).unwrap().pos;
        let walk = |w: &crate::world::World, p: m2_sim::loco::V2| {
            (1..40).flat_map(|r| (0..16).map(move |k| (r, k))).map(|(r, k)| {
                let a = k as f32 * std::f32::consts::TAU / 16.0;
                m2_sim::loco::V2::new(p.x + libm::cosf(a) * r as f32, p.y + libm::sinf(a) * r as f32)
            }).find(|q| w.walkable(*q)).unwrap()
        };
        let (pa, pr) = (walk(&w, m2_sim::loco::V2::new(cpos.x + 15.0, cpos.y)), walk(&w, m2_sim::loco::V2::new(cpos.x + 25.0, cpos.y)));
        let foe = w.kingdoms.find("monsters").or_else(|| (0..8).find(|k| Some(*k) != w.player));
        let hero = w.spawn_unit_at("hero_warrior", pa, w.player, None).unwrap();
        let rat = w.spawn_unit_at("beast_rat", pr, foe, None).unwrap();
        w.ents.get_mut(&hero).unwrap().tags.push("probe_atk".into());
        w.ents.get_mut(&rat).unwrap().tags.push("probe_tgt".into());
        w.zones.insert("far_zone".into(), crate::world::Zone { center: m2_sim::loco::V2::new(cpos.x - 150.0, cpos.y), radius: 3.0 });
        let s = |k: &str, v: &str| (k.to_owned(), Some(m2_sdl::Value::Str(v.to_owned())));
        let task = |w: &crate::world::World| w.ents[&hero].unit.as_ref().and_then(|u| u.task.as_ref()).map(|t| t.body.clone());
        let raw = m2_game::mission::Props(vec![s("type", "raw"), s("attacker_tag", "probe_atk"), s("attacking_raw", "beast_rat"), s("attacking_zone", "far_zone")]);
        super::Adapter { w: &mut w }.attack(&raw);
        assert!(!matches!(task(&w), Some(ai::Body::Scripted(orders::Run::Attack { .. }))), "by raw the far zone leaves no target");
        let tag = m2_game::mission::Props(vec![s("type", "tag"), s("attacker_tag", "probe_atk"), s("attacking_tag", "probe_tgt"), s("attacking_zone", "far_zone")]);
        super::Adapter { w: &mut w }.attack(&tag);
        assert!(matches!(task(&w), Some(ai::Body::Scripted(orders::Run::Attack { target })) if target == rat), "{:?}", task(&w));
        for ty in ["tag", "raw"] {
            let prot = m2_game::mission::Props(vec![s("type", ty), s("protector_tag", "probe_atk"), s("protected_tag", "probe_tgt"), s("protected_raw", "beast_rat"), s("protected_zone", "far_zone")]);
            super::Adapter { w: &mut w }.protect(&prot);
            assert!(matches!(task(&w), Some(ai::Body::Scripted(orders::Run::Protect { target, .. })) if target == rat), "{ty}: {:?}", task(&w));
        }
    }

    #[test]
    fn install_delete_entity_removes_without_a_death() {
        use m2_game::mission::run::MissionWorld;
        let Some(vfs) = m2_game::install::vfs() else { return };
        let mut w = crate::world::World::load(std::sync::Arc::new(vfs), "map/single_missions/single_01", 0.0, 1).unwrap();
        let k = w.player.unwrap();
        let cpos = w.ents.values().find(|e| e.alive && e.kingdom == w.player && e.has_class("castle")).unwrap().pos;
        let p = (1..40).flat_map(|r| (0..16).map(move |a| (r, a))).map(|(r, a)| {
            let a = a as f32 * std::f32::consts::TAU / 16.0;
            m2_sim::loco::V2::new(cpos.x + 15.0 + libm::cosf(a) * r as f32, cpos.y + libm::sinf(a) * r as f32)
        }).find(|q| w.walkable(*q)).unwrap();
        let foe = w.kingdoms.find("monsters").or_else(|| (0..8).find(|x| Some(*x) != w.player));
        let hero = w.spawn_unit_at("hero_warrior", p, Some(k), None).unwrap();
        let rat = w.spawn_unit_at("beast_rat", p, foe, None).unwrap();
        w.ents.get_mut(&rat).unwrap().gold = 100.0;
        w.ents.get_mut(&rat).unwrap().tags.push("probe_del".into());
        let held = |w: &crate::world::World| w.ents[&hero].gold + w.ents[&hero].tax_gold;
        let before = held(&w);
        w.events.clear();
        let s = |k: &str, v: &str| (k.to_owned(), Some(m2_sdl::Value::Str(v.to_owned())));
        let act = m2_game::mission::Action { name: "delete entity".into(), props: m2_game::mission::Props(vec![s("type", "tag"), s("tag", "probe_del")]), args: Vec::new() };
        assert!(super::Adapter { w: &mut w }.action(&act, None));
        // Gone at once: no corpse, no death prize for the hero beside it,
        // no kill.
        assert!(!w.ents.contains_key(&rat));
        assert_eq!(held(&w), before);
        assert!(!w.events.iter().any(|e| matches!(e, crate::world::Event::Killed { .. })));
        // A script-deleted hero does not go to the graveyard either.
        let act = m2_game::mission::Action { name: "delete entity".into(), props: m2_game::mission::Props(vec![s("type", "script")]), args: Vec::new() };
        assert!(super::Adapter { w: &mut w }.action(&act, Some(hero)));
        assert!(!w.ents.contains_key(&hero));
        w.quant(crate::world::TICK_MS);
        assert!(!w.ents.contains_key(&hero));
    }

    #[test]
    fn install_tag_actions_keep_only_the_zone_when_one_is_named() {
        use m2_game::mission::run::MissionWorld;
        let Some(vfs) = m2_game::install::vfs() else { return };
        let mut w = crate::world::World::load(std::sync::Arc::new(vfs), "map/single_missions/single_01", 0.0, 1).unwrap();
        let k = w.player.unwrap();
        let cpos = w.ents.values().find(|e| e.alive && e.kingdom == w.player && e.has_class("castle")).unwrap().pos;
        let walk = |w: &crate::world::World, x: f32| {
            (1..40).flat_map(|r| (0..16).map(move |a| (r, a))).map(|(r, a)| {
                let a = a as f32 * std::f32::consts::TAU / 16.0;
                m2_sim::loco::V2::new(cpos.x + x + libm::cosf(a) * r as f32, cpos.y + libm::sinf(a) * r as f32)
            }).find(|q| w.walkable(*q)).unwrap()
        };
        let foe = w.kingdoms.find("monsters").or_else(|| (0..8).find(|x| Some(*x) != w.player)).unwrap();
        let (pin, pout) = (walk(&w, 20.0), walk(&w, -40.0));
        let near = w.spawn_unit_at("beast_rat", pin, Some(foe), None).unwrap();
        let far = w.spawn_unit_at("beast_rat", pout, Some(foe), None).unwrap();
        for id in [near, far] {
            w.ents.get_mut(&id).unwrap().tags.push("probe_rats".into());
        }
        w.zones.insert("probe_zone".into(), crate::world::Zone { center: pin, radius: 4.0 });
        let s = |k: &str, v: &str| (k.to_owned(), Some(m2_sdl::Value::Str(v.to_owned())));
        let act = |name: &str, props: Vec<(String, Option<m2_sdl::Value>)>| m2_game::mission::Action { name: name.into(), props: m2_game::mission::Props(props), args: Vec::new() };
        let a = act("change fraction", vec![s("type", "tag"), s("tag", "probe_rats"), s("new_kingdom", "player"), s("zone", "probe_zone")]);
        assert!(super::Adapter { w: &mut w }.action(&a, None));
        assert_eq!(w.ents[&near].kingdom, Some(k));
        assert_eq!(w.ents[&far].kingdom, Some(foe));
        let a = act("delete entity", vec![s("type", "tag"), s("tag", "probe_rats"), s("zone", "probe_zone")]);
        assert!(super::Adapter { w: &mut w }.action(&a, None));
        assert!(!w.ents.contains_key(&near) && w.ents.contains_key(&far));
        // A zone the map lacks filters nothing (eZones::Find null).
        let a = act("delete entity", vec![s("type", "tag"), s("tag", "probe_rats"), s("zone", "no_such_zone")]);
        assert!(super::Adapter { w: &mut w }.action(&a, None));
        assert!(!w.ents.contains_key(&far));
    }

    #[test]
    fn install_tags_count_keeps_a_ruin_and_drops_a_dead_unit() {
        use m2_game::mission::run::MissionWorld;
        let Some(vfs) = m2_game::install::vfs() else { return };
        let mut w = crate::world::World::load(std::sync::Arc::new(vfs), "map/single_missions/single_01", 0.0, 1).unwrap();
        let castle = w.ents.values().find(|e| e.alive && e.kingdom == w.player && e.has_class("castle")).unwrap().id;
        let cpos = w.ents[&castle].pos;
        let p = (1..40).flat_map(|r| (0..16).map(move |a| (r, a))).map(|(r, a)| {
            let a = a as f32 * std::f32::consts::TAU / 16.0;
            m2_sim::loco::V2::new(cpos.x + 20.0 + libm::cosf(a) * r as f32, cpos.y + libm::sinf(a) * r as f32)
        }).find(|q| w.walkable(*q)).unwrap();
        let rat = w.spawn_unit_at("beast_rat", p, w.player, None).unwrap();
        for id in [castle, rat] {
            w.ents.get_mut(&id).unwrap().tags.push("probe_cnt".into());
        }
        let s = |k: &str, v: &str| (k.to_owned(), Some(m2_sdl::Value::Str(v.to_owned())));
        let t = m2_game::mission::Term { name: "tags count".into(), props: m2_game::mission::Props(vec![s("tag", "probe_cnt"), s("operation", "=="), s("value", "2")]), inverse: false, uid: 0 };
        assert_eq!(super::Adapter { w: &mut w }.term(&t, None), Some(true));
        w.kill(castle, None);
        w.kill(rat, None);
        let t1 = m2_game::mission::Term { props: m2_game::mission::Props(vec![s("tag", "probe_cnt"), s("operation", "=="), s("value", "1")]), ..t };
        assert_eq!(super::Adapter { w: &mut w }.term(&t1, None), Some(true));
    }

    #[test]
    fn install_change_fraction_needs_a_nationality_and_takes_the_dead() {
        use m2_game::mission::run::MissionWorld;
        let Some(vfs) = m2_game::install::vfs() else { return };
        let vfs = std::sync::Arc::new(vfs);
        let mut w = crate::world::World::load(vfs.clone(), "map/single_missions/single_01", 0.0, 1).unwrap();
        // EntityNationality: units and buildings have it, a banner not.
        assert!(w.defs.get(&vfs, "beast_rat").unwrap().nationality);
        assert!(w.defs.get(&vfs, "castle").unwrap().nationality);
        assert!(!w.defs.get(&vfs, "banner01").unwrap().nationality);
        let k = w.player.unwrap();
        let cpos = w.ents.values().find(|e| e.alive && e.kingdom == w.player && e.has_class("castle")).unwrap().pos;
        let p = (1..40).flat_map(|r| (0..16).map(move |a| (r, a))).map(|(r, a)| {
            let a = a as f32 * std::f32::consts::TAU / 16.0;
            m2_sim::loco::V2::new(cpos.x + 20.0 + libm::cosf(a) * r as f32, cpos.y + libm::sinf(a) * r as f32)
        }).find(|q| w.walkable(*q)).unwrap();
        let foe = w.kingdoms.find("monsters").or_else(|| (0..8).find(|x| Some(*x) != w.player)).unwrap();
        let rat = w.spawn_unit_at("beast_rat", p, Some(foe), None).unwrap();
        w.kill(rat, None);
        let s = |k: &str, v: &str| (k.to_owned(), Some(m2_sdl::Value::Str(v.to_owned())));
        let act = |props| m2_game::mission::Action { name: "change fraction".into(), props: m2_game::mission::Props(props), args: Vec::new() };
        // The raw walk takes the corpse too.
        assert!(super::Adapter { w: &mut w }.action(&act(vec![s("type", "raw"), s("entities", "beast_rat"), s("new_kingdom", "player")]), None));
        assert_eq!(w.ents[&rat].kingdom, Some(k));
        // A name no kingdom has, an empty one or none changes nothing.
        for mut props in [vec![s("new_kingdom", "nobody")], vec![s("new_kingdom", "")], vec![]] {
            props.extend([s("type", "raw"), s("entities", "beast_rat")]);
            assert!(super::Adapter { w: &mut w }.action(&act(props), None));
            assert_eq!(w.ents[&rat].kingdom, Some(k));
        }
    }

    #[test]
    fn building_exist_completely_built() {
        // Finished buildings and upgrades in progress always count.
        assert!(counts_as_built(false, 0, true));
        assert!(counts_as_built(true, 1, true));
        // A first construction counts only without `completely_built`.
        assert!(!counts_as_built(true, 0, true));
        assert!(counts_as_built(true, 0, false));
    }
}

/// SetStrategy(Everyday) as the script's `update behaviour` calls it
/// (0x6a1670 → 0x4b6100): the request is stored (+0x60), and when the
/// current task can stop (vt+0x30) it is stopped (0x427bf0) and the
/// strategy switched (0x4b5870) at once, in the action's own run; else the
/// behaviour's update switches when the task allows [O]. r51-16092: the
/// ogre's WaypointBoldTask stopped (status 1) and its SleepTask started in
/// the quant of the update [R].
fn set_everyday(w: &mut World, id: Id) {
    use m2_game::behaviour::ids::Strategy;
    use m2_game::behaviour::ports::TaskPort;
    let Some(cur) = w.ents.get(&id).and_then(|e| e.unit.as_ref()).and_then(|u| u.behaviour.as_ref()).map(|b| b.current_strategy) else { return };
    if cur == Strategy::Everyday {
        return;
    }
    let now = {
        let mut env = ai::UnitEnv { w: &mut *w, id };
        if !env.has_group(Strategy::Everyday) {
            return;
        }
        let now = env.current().is_none() || env.can_stop();
        if now && env.current().is_some() {
            env.stop();
        }
        now
    };
    let Some(u) = w.ents.get_mut(&id).and_then(|e| e.unit.as_deref_mut()) else { return };
    let Some(b) = u.behaviour.as_mut() else { return };
    b.has_order = false;
    if now {
        b.current_strategy = Strategy::Everyday;
        b.new_strategy = Strategy::None;
        if let Some(m) = u.motivator.as_mut() {
            m.set_refresh(true);
        }
    } else {
        b.new_strategy = Strategy::Everyday;
    }
}
