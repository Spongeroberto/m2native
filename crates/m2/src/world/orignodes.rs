//! The node numbers of the original game's compiled trigger scripts, so a
//! script thread can be written for an action list no thread of the
//! template stands in (docs/saves.md §7.5).
//!
//! How the game numbers them [O]: scene.dll compiles each trigger's action
//! list at load (0x100d63b0) and then its condition (0x100d6ab0, `{expr
//! ...}`), every trigger in file order, `{## ...}` and `{disabled}` ones
//! too, into one atom collection; `xScript::LoadAtom(string)`
//! (script.dll 0x10018b50) makes a root atom and loads the text, and every
//! atom made takes the next index of the collection (`eAtom::eAtom`
//! 0x1001a870 → `eCollection::AtomAdd` 0x10017ec0, the index at +0x1c), a
//! block before its arguments, each argument value an atom of its own
//! (`LoadValue` 0x10018930). The eval frames a thread saves are these
//! indices (`eStack` store 0x100153b0). An action list takes 3 atoms
//! (root, two blocks) and its commands; a condition 2 (root, `expr`) and its
//! term, or 1 for the constant `1` of an empty condition
//! (`eScriptCondition::Store` 0x100ed270).
//!
//! A command's atoms are its block and the values its text generator
//! writes. The exe's commands with a parameter list write one value per
//! parameter, and the parameter objects are the class's bases: the
//! constructors set a pair of vtable slots per parameter (`SC_SetProg_Tag`
//! 0x6bad70: 4 parameters, `SC_WaypointTypeTag` 0x69d3d0: 4,
//! `SC_GoSafetyBuildingTypeTag` 0x6d1370: 2, `SC_FogTypeZones` 0x6928a0: 2,
//! `SC_UpdateSpawnerTypeTag` 0x6a0070: 3, `SC_UnitHealthLockTypeTag`
//! 0x6c8660: 3, `SC_TrajectoryTypeTag` 0x695180: 2,
//! `SC_Play_FallbackMusic_Params` 0x6e9680: 4, `ST_RandomParams` 0x705750:
//! 3). Hand-written ones: `Message_Box` 0x6eafc0 (the kingdom selector and
//! three strings: 5), `SC_Change_pl_gold` 0x69b570 (2), `Update_Quest`
//! 0x6e6350 (2), `sc_play_css` 0x693be0 (1), `Lose_mission` 0x6e1970 (1),
//! `sc_delay_days` 0x6eb5a0 and `delay` (1), the spawners 0x6b3fe0 (count,
//! entities, prototype, tag, full health) plus the zone spawner's three
//! (0x6b4360) or the random zone spawner's three (0x6b40f0), the observers
//! (zone 0x6fa8a0, then tag and count 0x6fbb80 or the kingdom 0x6fbc30),
//! `SC_TagAnnihilation` 0x6fe100 (the tag). scene.dll's `if` / `while`
//! (eSC_Conditional 0x100eb320) write `{if TERM CMD...}`: the keyword, the
//! condition's first enabled term (eScriptCondition::Store 0x100ed270, `1`
//! when none) and the body's commands. script.dll registers `if` to
//! eAtomIf (factory 0x1000d1f0, ctor 0x1000d270: the atom and two embedded
//! ones at +0x20 / +0x40, the else body) and `while` to eAtomWhile
//! (factory 0x10004410, ctor 0x10004490: the atom and its embedded body,
//! an eAtomLoopUnconditional at +0x20). eAtomIf::Load (0x1000d020) makes an
//! eAtomSingleIf per branch (ctor 0x1000ce50: the atom and its embedded body
//! at +0x24), then loads the term and the body into it; eAtomWhile::Load
//! (0x10004350) loads the term, then the body into +0x20 [O]. So an `if`
//! takes 5 atoms + term + body (its body block is the 5th, `if + 4`) and a
//! `while` 2 + term + body (its body block `while + 1`). `or` / `and`
//! (0x100ed420): the block and the terms; `{! }` (0x100ed9b0) around an
//! inverted term.
//!
//! Checked against the template threads [S]: mission_start's 19 frames
//! (box at 10, … `Set spawn prog` at 93), 4houses at 167 / 173 and
//! 5houses at 257 / 263 of single_01, which also fixes the `Play ambient`
//! command at 2 atoms, `Mission start` at 1 and `Building exist` at 6
//! (`orignodes_match_single_01`). A command or term not in these tables
//! gives `None` and no thread is written for it or for any list after it.

use m2_game::mission::{Action, Cmd, Cond, MissionScript, Term};

fn ty(a: &Action) -> String {
    a.props.str("type").unwrap_or_default().to_ascii_lowercase()
}

/// Atoms of one command of an action list.
pub fn cmd_atoms(c: &Cmd) -> Option<u32> {
    Some(match c {
        Cmd::Delay(_) | Cmd::DelayDays(_) => 2,
        Cmd::If { cond, body } => IF_ATOMS + cond_atoms(cond)? + list_atoms(body)?,
        Cmd::While { cond, body } => WHILE_ATOMS + cond_atoms(cond)? + list_atoms(body)?,
        Cmd::ForEach { body, .. } => FOR_EACH_ATOMS + list_atoms(body)?,
        // `{Rnd_command 708078448}`: the block and one number naming the
        // commands it picks from (Game::eAtom_Rnd_command, Majesty2.exe
        // 0x40aac0), 2 atoms whatever it holds (05_exp_03's compiled
        // roots, record_loadatom.js) [R].
        Cmd::Rnd(_) => 2,
        Cmd::Action(a) => action_atoms(a)?,
        _ => return None,
    })
}

/// eAtomIf, its two embedded atoms, the branch's eAtomSingleIf and its
/// embedded body block.
const IF_ATOMS: u32 = 5;
/// eAtomWhile and its embedded body block.
const WHILE_ATOMS: u32 = 2;
/// scene.dll's eEntityForEach (factory 0x100eb7e0), its embedded body
/// block (an eAtomLoopUnconditional at +0x20) and the one value its Load
/// 0x100ebad0 reads (the selector's registered id) before the body [O];
/// the body block `for + 1` [I: the order follows `while`].
const FOR_EACH_ATOMS: u32 = 3;

/// The body of an `if` or `while` whose atom is `id`: the body block's
/// atom (the frame a thread inside it keeps) and its commands' atoms.
pub fn body_ids(id: u32, c: &Cmd) -> Option<(u32, &[Cmd], Vec<u32>)> {
    let (block, first, body) = match c {
        Cmd::If { cond, body } => (id + IF_ATOMS - 1, id + IF_ATOMS + cond_atoms(cond)?, body),
        Cmd::While { cond, body } => (id + 1, id + WHILE_ATOMS + cond_atoms(cond)?, body),
        Cmd::ForEach { body, .. } => (id + 1, id + FOR_EACH_ATOMS, body),
        _ => return None,
    };
    // `command_ids` counts from `root + 3`.
    Some((block, body.as_slice(), command_ids(first - 3, body)?))
}

/// The command a thread's deepest frame `id` names in a list whose
/// commands' atoms are `ids`: its index path through nested `if` /
/// `while` bodies.
pub fn find_path(cmds: &[Cmd], ids: &[u32], id: u32) -> Option<Vec<usize>> {
    for (i, c) in cmds.iter().enumerate() {
        if ids[i] == id {
            return Some(vec![i]);
        }
        if let Some((_, body, bids)) = body_ids(ids[i], c) {
            if let Some(mut p) = find_path(body, &bids, id) {
                p.insert(0, i);
                return Some(p);
            }
        }
    }
    None
}

fn list_atoms(cmds: &[Cmd]) -> Option<u32> {
    cmds.iter().map(cmd_atoms).sum()
}

fn action_atoms(a: &Action) -> Option<u32> {
    let t = ty(a);
    Some(match a.name.as_str() {
        // 7 atoms with the fallback music in mission_start [S].
        "play ambient" => 2,
        "play music" => 5,
        "message box" => 6,
        "spawn" => match a.props.str("spawn type").unwrap_or_default().to_ascii_lowercase().as_str() {
            "zone spawn" | "random zone" => 9,
            // `{SC_SpawnFX` 0x6b4310: its own three values (0x6b4270, the
            // vtable's next slot), not the spawners' five [O].
            "fx spawn" => 4,
            _ => return None,
        },
        "go safety building" => match t.as_str() {
            "tag" | "name" => 3,
            "zone" => 5,
            _ => return None,
        },
        "set spawn prog" => 5,
        "waypoint" => match t.as_str() {
            "tag" | "name" => 5,
            "raw" => 6,
            "script" => 3,
            _ => return None,
        },
        "fog of war" => 3,
        "update spawner" => 4,
        // A command with no `Raw` type class takes the editor's `raw` with
        // its `Class` one (the entity raw names) [I].
        "health lock" => match t.as_str() {
            "tag" | "name" | "zone" => 4,
            "class" | "raw" => 5,
            _ => return None,
        },
        "camera.linked_trajectory" => match t.as_str() {
            "tag" | "raw" => 3,
            "script" => 2,
            _ => return None,
        },
        "css.play" => 2,
        "update quest" => 3,
        "change player gold" => 3,
        "lose mission" => 2,
        // Campaign commands (Majesty2.exe text generators, the block and
        // one value per parameter; a type's parameters counted from its
        // constructor's vtable pairs as above) [O].
        // `{show_advisor` 0x6e7730: Message_Box's kingdom selector, two
        // strings and a flag; its atom class is Message_Box's twin.
        "show advisor" => 6,
        // `{sc_protect_tag` / `_raw` (SC_Protect_Tag 0x6bf830 / _Raw
        // 0x6bf8e0: 6 parameters).
        "protect entity" => match t.as_str() {
            "tag" | "raw" => 7,
            _ => return None,
        },
        // `{Update_trigger` 0x6e5450: the trigger and the state.
        "update trigger" => 3,
        // `{SC_Change_pl_gold ` 0x69b570: the kingdom and the gold, the
        // shape of `{Update_trigger ` 0x6e5450 [O].
        "player.change_gold" => 3,
        // `{sc_zone_tag` / `_name` (SC_LinkZoneTypeTag 0x6cb620: 2).
        "link zone" => match t.as_str() {
            "tag" | "name" => 3,
            _ => return None,
        },
        // `{sc_delete_entity_*` (Tag 0x6d6b40 / Name 0x6d6bb0: 2, Class
        // 0x6d6e70: 3); `{sc_delete_entity_script}` 0x6d61a0 has none.
        "delete entity" => match t.as_str() {
            "tag" | "name" => 3,
            "class" => 4,
            "script" => 1,
            _ => return None,
        },
        // Compiled as `{ with {"entity.spawn" "lose_fx"}}` (an unnamed
        // block around a `with` and scene.dll's eAtom_eEntitySpawn
        // 0x100eb710): 5 atoms, from the roots the game gave 33_lich's
        // and 05_exp_03's scripts (record_loadatom.js) [R].
        "entity.spawn" => 5,
        "attack entity" => match t.as_str() {
            "tag" | "raw" => 6,
            "zone" => 4,
            _ => return None,
        },
        "experience" => match t.as_str() {
            "tag" | "name" => 3,
            "class" | "raw" => 4,
            "zone" => 5,
            _ => return None,
        },
        "set rnd spawn prog" => 5,
        "link fx" => match t.as_str() {
            "tag" | "raw" => 6,
            "script" => 4,
            _ => return None,
        },
        "change fraction" => match t.as_str() {
            "tag" | "name" => 4,
            "raw" => 5,
            _ => return None,
        },
        // `{SC_Regal_Artefact` 0x6dd7c0: the mode, two strings.
        "player.regal_artefact" => 4,
        // `{SC_change_kingdoms_diplomacy` 0x697380: two kingdoms, the
        // relation.
        "diplomacy" => 4,
        "unit perk" | "unit action" | "unit artefact" => match t.as_str() {
            "tag" | "name" | "zone" => 5,
            "class" | "raw" => 6,
            _ => return None,
        },
        "unit elixir" => match t.as_str() {
            "tag" => 5,
            "class" | "raw" => 6,
            "script" => 3,
            _ => return None,
        },
        "update behaviour" => match t.as_str() {
            "tag" | "name" => 3,
            "class" | "raw" => 4,
            _ => return None,
        },
        // `{Win_Mission` 0x6e11c0: one string, as `Lose_mission`.
        "win mission" => 2,
        // `{sc_lock_gui_item` 0x6dc160: the buttons and the mode.
        "gui.lock_item" => 3,
        "cast spell" => match t.as_str() {
            "tag" | "name" => 4,
            "zone" => 3,
            "script" => 2,
            _ => return None,
        },
        "pocket" => match t.as_str() {
            "tag" | "name" => 4,
            "class" => 6,
            _ => return None,
        },
        _ => return None,
    })
}

fn term_atoms(t: &Term) -> Option<u32> {
    let p = |k: &str| t.props.str(k).unwrap_or_default().to_ascii_lowercase();
    let n = match t.name.as_str() {
        "mission start" => 1,
        "arrival" => match p("observe type").as_str() {
            "tagged entity" => 4,
            "player unit" => 3,
            // SC_Arrival (0x6fb3a0) keeps a name observer and a name +
            // number one; the model name is the name observer's
            // (eAtom_SC_NamedEntityObserver, writer 0x6fa980: zone and
            // name; handler 0x6fab70 compares xEntity::Name) [O]. That
            // "Entity model" picks it is [I]: its only value is a name.
            "entity model" => 3,
            _ => return None,
        },
        "building exist" => 6,
        // The condition writes its observer's block [I: the condition's
        // own Store was not read; the arrival observers fit this way].
        "annihilation" => match p("entity type").as_str() {
            // `{SC_AllTagAnnihilation` 0x6fe120 writes the tag with
            // SC_TagAnnihilation's 0x6fe100 (both vtables) [O].
            "tagged" | "all tagged" => 2,
            _ => return None,
        },
        "random" => 4,
        // ` {is_randomization_started}` (0x418610): no value [O].
        "randomization" => 1,
        // `{sc_days_counter` 0x707600: the count; `{sc_tags_counter`
        // 0x7060d0: the count and the tag; `{sc_raw_counter` 0x706b60 and
        // `{sc_class_counter` 0x707f10: the count and two strings [O].
        "counter" => match p("type").as_str() {
            "days" => 2,
            "tags" => 3,
            "raw" | "class" => 4,
            _ => return None,
        },
        // `{SC_QuestComplete` 0x7044d0 → 0x704520: the quest and the
        // state; `{SC_TriggerComplete` 0x704c90 → 0x704ce0: the trigger.
        "quest complete" => 3,
        "trigger complete" => 2,
        // `{st_tags_count` (ST_TagsCountParams 0x6b3a60: 3).
        "tags count" => 4,
        "check level" => match p("type").as_str() {
            "raw" => 4,
            _ => return None,
        },
        "check player gold" => 4,
        "ai task active" => 4,
        // `{SC_check_health` 0x6f79d0 → 0x6f7a20 (vtable 0x8bd1c8 +0x20):
        // the tag, the operation and the health [O].
        "check health" => 4,
        // `{sc_building_upgrade_tag` / `_class` (SC_CheckUpgradeTypeTag
        // 0x6ee000 / Class 0x6edf60: 5); `raw` as `class` [I].
        "building upgrade" => match p("type").as_str() {
            "tag" | "class" | "raw" => 6,
            _ => return None,
        },
        "flag exist" => match p("type").as_str() {
            "tag" | "raw" => 6,
            "zone" => 5,
            _ => return None,
        },
        _ => return None,
    };
    Some(n + t.inverse as u32)
}

/// Atoms of a condition's text (the first enabled term, as parsed).
pub fn cond_atoms(c: &Cond) -> Option<u32> {
    Some(match c {
        Cond::True | Cond::False => 1,
        Cond::Term(t) => term_atoms(t)?,
        Cond::Or(v) | Cond::And(v) => 1 + v.iter().map(cond_atoms).sum::<Option<u32>>()?,
        Cond::Not(c) => 1 + cond_atoms(c)?,
    })
}

/// The root atom of each trigger's action list, in script order; `None`
/// from the first trigger with a command or term not known.
pub fn trigger_roots(s: &MissionScript) -> Vec<Option<u32>> {
    let mut at = Some(0u32);
    s.triggers
        .iter()
        .map(|t| {
            let root = at;
            at = at.and_then(|a| Some(a + 3 + list_atoms(&t.actions)? + 2 + cond_atoms(&t.cond)?));
            root
        })
        .collect()
}

/// The atoms of the top-level commands of an action list whose root is
/// `root`: the list block is `root + 2`, the first command `root + 3`.
pub fn command_ids(root: u32, cmds: &[Cmd]) -> Option<Vec<u32>> {
    let mut at = root + 3;
    cmds.iter()
        .map(|c| {
            let id = at;
            at += cmd_atoms(c)?;
            Some(id)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// single_01's triggers from mission_start to randomizer, as the game
    /// has them (the commands' texts shortened to what sizes them).
    const SCRIPT: &str = r#"
{"helper/triggers"
 {"mission_start" {condition {"Mission start"}}
  {actions
   {"Play ambient" {properties {ambient "a.mp3"}}}
   {"Play music" {properties {type fallback} {Music "a.mp3"}}}
   {"Message box" {properties {title t} {message m} {picture p} {Kingdom player}}}
   {"Spawn" {properties {"spawn type" "zone spawn"} {count 1} {entities giant_ogre} {tag first_ogre} {zone z} {nationality enemy}}}
   {"Go safety building" {properties {type tag} {Tag first_ogre} {Logovo_tag l}}}
   {"delay_days" 1}
   {"Set spawn prog" {properties {type tag} {Tag a} {Spawn_prog b}}}
   {"delay_days" 2}
   {"Spawn" {properties {"spawn type" "zone spawn"} {count 3} {entities beast_bear} {zone z} {nationality enemy}}}
   {"Spawn" {properties {"spawn type" "zone spawn"} {count 3} {entities beast_bear} {zone z} {nationality enemy}}}
   {"Set spawn prog" {properties {type tag} {Tag a} {Spawn_prog b}}}
   {"Waypoint" {properties {type tag} {Tag first_ogre} {Path ogre_path} {Mode aggressive}}}
   {"delay" 90}
   {"Set spawn prog" {properties {type tag} {Tag a} {Spawn_prog b}}}
   {"delay" 240}
   {"Set spawn prog" {properties {type tag} {Tag a} {Spawn_prog b}}}
   {"delay" 90}
   {"Set spawn prog" {properties {type tag} {Tag a} {Spawn_prog b}}}
   {"Set spawn prog" {properties {type tag} {Tag a} {Spawn_prog b}}}
   {"delay_days" 2}
   {"Set spawn prog" {properties {type tag} {Tag a} {Spawn_prog b}}}
  }
 }
 {"ogre_near_castle"
  {condition {"Arrival" {properties {zone z} {"Observe type" "Tagged entity"} {Tag first_ogre} {Count 1}}}}
  {actions
   {"Fog of war" {properties {type zone} {Zone z} {Kingdom player}}}
   {"Update spawner" {properties {type tag} {State off}}}
   {"Update spawner" {properties {type tag} {Tag a} {State on}}}
   {"Health lock" {properties {type tag} {Mode unlock} {Tag tower_ogre}}}
   {"camera.linked_trajectory" {properties {type tag} {Tag first_ogre} {Trajectory c}}}
   {"delay" 10}
   {"Message box" {properties {title t} {message m} {picture p} {Kingdom player}}}
   {"Fog of war" {properties {type zone} {Zone z} {Kingdom player}}}
   {"css.play" {properties {css c}}}
   {"Update quest" {properties {Quest q} {enabled on}}}
  }
 }
 {## "logo_starts" {disabled}
  {condition {"or"
   {"Arrival" {properties {zone a} {"Observe type" "Player unit"} {kingdom player}}}
   {"Arrival" {properties {zone b} {"Observe type" "Player unit"} {kingdom player}}}
   {"Arrival" {properties {zone c} {"Observe type" "Player unit"} {kingdom player}}}
   {"Arrival" {properties {zone d} {"Observe type" "Player unit"} {kingdom player}}}}}
  {actions {"Set spawn prog" {properties {type tag} {Tag a} {Spawn_prog b}}}}
 }
 {"4houses" {condition {"Building exist" {properties {Kingdom k} {Building b} {Count 4} {Operation "=="} {Completely_built 1}}}}
  {actions {"Change player gold" {properties {Kingdom player} {Gold 200}}}
   {"Message box" {properties {title t} {message m} {picture p} {Kingdom player}}}}}
 {"3houses" {condition {"Building exist" {properties {Kingdom k} {Building b} {Count 3} {Operation "=="} {Completely_built 1}}}}
  {actions {"Change player gold" {properties {Kingdom player} {Gold 200}}}
   {"Set spawn prog" {properties {type tag} {Tag a} {Spawn_prog b}}}
   {"Message box" {properties {title t} {message m} {picture p} {Kingdom player}}}}}
 {"2houses" {condition {"Building exist" {properties {Kingdom k} {Building b} {Count 2} {Operation "=="} {Completely_built 1}}}}
  {actions {"Change player gold" {properties {Kingdom player} {Gold 200}}}
   {"Message box" {properties {title t} {message m} {picture p} {Kingdom player}}}}}
 {"1house" {condition {"Building exist" {properties {Kingdom k} {Building b} {Count 1} {Operation "=="} {Completely_built 1}}}}
  {actions {"Play music" {properties {type action} {Music m} {Fade_in 3} {Fade_out 1}}}
   {"Change player gold" {properties {Kingdom player} {Gold 200}}}
   {"Message box" {properties {title t} {message m} {picture p} {Kingdom player}}}}}
 {"5houses" {condition {"Building exist" {properties {Kingdom k} {Building b} {Count 5} {Operation "=="} {Completely_built 1}}}}
  {actions {"Change player gold" {properties {Kingdom player} {Gold 200}}}
   {"Message box" {properties {title t} {message m} {picture p} {Kingdom player}}}}}
 {"destroy_player_castle" {condition {"Annihilation" {properties {"Entity type" Tagged} {Tag player_castle}}}}
  {actions {"Message box" {properties {title t} {message m} {picture p} {Kingdom player}}}
   {"delay" 5} {"Lose mission" {properties}}}}
 {"fog_of_war_lake" {condition {"Arrival" {properties {zone a} {"Observe type" "Player unit"}}}}
  {actions {"Fog of war" {properties {type zone} {Zone z} {Kingdom player}}}}}
 {"fog_of_war_mount01" {condition {"Arrival" {properties {zone a} {"Observe type" "Player unit"}}}}
  {actions {"Fog of war" {properties {type zone} {Zone z} {Kingdom player}}}}}
 {"fog_of_war_mount02" {condition {"Arrival" {properties {zone a} {"Observe type" "Player unit"}}}}
  {actions {"Fog of war" {properties {type zone} {Zone z} {Kingdom player}}}}}
 {"fog_of_war_mount03" {condition {"Arrival" {properties {zone a} {"Observe type" "Player unit"}}}}
  {actions {"Fog of war" {properties {type zone} {Zone z} {Kingdom player}}}}}
 {"player_is_near_ogre_cave" {condition {"Arrival" {properties {zone a} {"Observe type" "Player unit"} {kingdom player}}}}
  {actions {"Fog of war" {properties {type zone} {Zone z} {Kingdom player}}} {"css.play" {properties {css c}}}}}
 {"randomizer" {condition {"Randomization"}}
  {actions
   {"Spawn" {properties {"spawn type" "random zone"} {count 1} {entities null_spawner} {tag t} {full_health} {zones "r1 r2 r3"} {nationality enemy}}}
   {"delay_days" 5}
   {"Set spawn prog" {properties {type tag} {Tag t} {Global_prog g}}}
   {"if" {condition {"Random" {properties {MaxRndValue 3} {Operation "=="} {Value 1}}}}
    {"Set spawn prog" {properties {type tag} {Tag t} {Global_prog g}}}}
   {"if" {condition {"Random" {properties {MaxRndValue 2} {Operation "=="} {Value 3}}}}
    {"Set spawn prog" {properties {type tag} {Tag t} {Global_prog g}}}}
  }
 }
}
"#;

    #[test]
    fn orignodes_match_single_01() {
        let doc = m2_sdl::parse(SCRIPT.as_bytes()).unwrap();
        let s = MissionScript::from_document(&doc).unwrap();
        let roots = trigger_roots(&s);
        let names: Vec<&str> = s.triggers.iter().map(|t| t.name.as_str()).collect();
        let root = |n: &str| roots[names.iter().position(|x| *x == n).unwrap()].unwrap();
        // mission_start: the frames of save0 (box at 10) and save2.
        assert_eq!(root("mission_start"), 0);
        let ids = command_ids(0, &s.triggers[0].actions).unwrap();
        assert_eq!(&ids[2..], &[10, 16, 25, 28, 30, 35, 37, 46, 55, 60, 65, 67, 72, 74, 79, 81, 86, 91, 93]);
        // 4houses and 5houses: root and box of the saves' threads.
        assert_eq!(root("4houses"), 167);
        assert_eq!(command_ids(167, &s.triggers[names.iter().position(|x| *x == "4houses").unwrap()].actions).unwrap()[1], 173);
        assert_eq!(root("5houses"), 257);
        assert_eq!(command_ids(257, &s.triggers[names.iter().position(|x| *x == "5houses").unwrap()].actions).unwrap()[1], 263);
        // Threads of later game saves (sav2 game_ctrl, game_v2) [S]:
        // 2houses at its box (212, 214, 218), 3houses (187, 189, 198) and
        // ogre_near_castle at its 7th command (101, 103, then 135, 133, 130
        // after it, 124 current).
        let cmds = |n: &str| command_ids(root(n), &s.triggers[names.iter().position(|x| *x == n).unwrap()].actions).unwrap();
        assert_eq!((root("2houses"), cmds("2houses")[1]), (212, 218));
        assert_eq!(root("3houses"), 187);
        assert!(cmds("3houses").contains(&198), "{:?}", cmds("3houses"));
        assert_eq!(root("ogre_near_castle"), 101);
        assert_eq!(&cmds("ogre_near_castle")[6..], &[124, 130, 133, 135]);
        // The randomizer: no game save has its thread [I].
        let r = root("randomizer");
        assert_eq!(r, 351);
        assert_eq!(command_ids(r, &s.triggers[names.iter().position(|x| *x == "randomizer").unwrap()].actions).unwrap(), vec![354, 363, 365, 370, 384]);
        // Inside the first `if` (370): its body block is 374, the term
        // (`Random`, 4 atoms) 375..378, the body's command 379.
        let rcmds = &s.triggers[names.iter().position(|x| *x == "randomizer").unwrap()].actions;
        let (block, _, bids) = body_ids(370, &rcmds[3]).unwrap();
        assert_eq!((block, bids), (374, vec![379]));
        assert_eq!(find_path(rcmds, &[354, 363, 365, 370, 384], 379), Some(vec![3, 0]));
    }

    /// The campaign's commands are numbered too: every trigger of 33_lich
    /// gets its root, and a command inside its `entity.for_each` bodies is
    /// found from its atom.
    #[test]
    fn orignodes_number_33_lich() {
        let Some(vfs) = m2_game::install::vfs() else { return };
        let w = crate::world::World::load(std::sync::Arc::new(vfs), "map/campaign_01/33_lich", 0.0, 1).unwrap();
        let s = &w.mission.script;
        let roots = trigger_roots(s);
        assert!(roots.iter().all(Option::is_some), "{roots:?}");
        let mut found = 0;
        for (t, r) in s.triggers.iter().zip(&roots) {
            let ids = command_ids(r.unwrap(), &t.actions).unwrap();
            for (i, c) in t.actions.iter().enumerate() {
                if let Cmd::ForEach { body, .. } = c {
                    let (block, _, bids) = body_ids(ids[i], c).unwrap();
                    assert_eq!((block, bids[0]), (ids[i] + 1, ids[i] + 3));
                    assert_eq!(find_path(&t.actions, &ids, bids[body.len() - 1]), Some(vec![i, body.len() - 1]));
                    found += 1;
                }
            }
        }
        assert!(found >= 6, "{found}");
    }

    /// The roots the game gave a mission's compiled scripts
    /// (tools/oracle/record_loadatom.js): `M2_LOADATOM` = `log;map dir;edition`
    /// (edition 0 base, 1..3 expansions). Each trigger compiles its action
    /// list, then its condition; both roots must be the ones counted here.
    #[test]
    fn orignodes_match_loadatom_log() {
        let Ok(spec) = std::env::var("M2_LOADATOM") else { return };
        let mut it = spec.split(';');
        let (log, dir, ed) = (it.next().unwrap(), it.next().unwrap(), it.next().unwrap_or("0"));
        let ed = match ed { "0" => m2_vfs::Edition::Base, n => m2_vfs::Edition::Expansion(n.parse().unwrap()) };
        let base = m2_game::install::vfs().unwrap();
        let vfs = m2_vfs::Vfs::mount_install(base.install(), ed).unwrap();
        let w = crate::world::World::load(std::sync::Arc::new(vfs), dir, 0.0, 1).unwrap();
        let s = &w.mission.script;
        let text = std::fs::read_to_string(log).unwrap();
        // The mission's collection: the one with the most compiled texts.
        let mut by: std::collections::BTreeMap<&str, Vec<(u32, &str)>> = Default::default();
        for l in text.lines() {
            let mut p = l.splitn(3, ' ');
            let (Some(i), Some(c), Some(t)) = (p.next(), p.next(), p.next()) else { continue };
            // Console texts compile outside any collection (index -1).
            if let Ok(i) = i.parse::<u32>().map_err(|_| ()).and_then(|i| if i == u32::MAX { Err(()) } else { Ok(i) }) {
                by.entry(c).or_default().push((i, t));
            }
        }
        let got = by.values().max_by_key(|v| v.len()).unwrap();
        let mut want = Vec::new();
        for (t, r) in s.triggers.iter().zip(trigger_roots(s)) {
            let Some(r) = r else { break };
            want.push(r);
            want.push(r + 3 + list_atoms(&t.actions).unwrap());
        }
        let mut bad = 0;
        for (k, w) in want.iter().enumerate() {
            let g = got.get(k).map(|x| x.0);
            if g != Some(*w) {
                bad += 1;
                eprintln!("#{k} ({}): game {g:?}, counted {w}: {}", s.triggers[k / 2].name, got.get(k).map_or("", |x| &x.1[..x.1.len().min(300)]));
            }
        }
        eprintln!("{} roots compared, {bad} differ; game compiled {} texts", want.len(), got.len());
        assert_eq!(bad, 0);
    }
}




