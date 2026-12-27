//! The quest log (`QUEST_LOG`, Game::Ui::QuestlogWindow, ctor 0x609ac0;
//! opened by QuestlogOpenAction 0x60a3f0 from `but_qlog` or J, filled by
//! 0x60a5e0, a row picked by QuestSelectAction 0x60a410 → 0x609b60).
//!
//! The player's launched, visible quests: main quests in `LIST_mainquest`,
//! the others in `LIST_quest`, active ones first. A row shows the title in
//! the status colour (`GUI_QUEST_STATUS_ACTIVE/COMPLETE/FAILED`) and the
//! status icon (`ICON_QUEST_STATUS_*`); the picked quest's title, status
//! (`#uiQuestStatusActive/Complete/Failed`), counter text and description
//! fill the right side. Enter, Escape and J close it (0x60a280).

use m2_game::mission::QuestState;
use m2_ui::{Gui, Input, ListItem, Value, Window};
use m2_vfs::Vfs;

use crate::world::World;

#[derive(Debug, Clone, PartialEq)]
pub struct QuestRow {
    /// Index into the mission's quests.
    pub index: usize,
    /// The game time the quest launched (ms).
    pub launched: i64,
    pub main: bool,
    pub title: String,
    pub description: String,
    pub counter_text: String,
    pub state: QuestState,
    /// The counter's remaining value (`quest_counter_remain`), `None`
    /// when the quest has no counter the port runs.
    pub remain: Option<f32>,
}

/// The quest's ScriptCounter (quest +0xf0, made from `Counter_type` by
/// 0x6694f0): the remaining value 0x706270 is `count - current` kept
/// within `[0, count]`; TagsScriptCounter's current (0x705e00) counts the
/// entities with the tag, units only while alive [O].
pub fn remain(w: &World, d: &m2_game::mission::QuestData, launched: Option<i64>) -> Option<f32> {
    match d.counter_type.as_str() {
        // 0x609b60 calls the counter's vfunc +0xc before reading it; for
        // TagsScriptCounter that is 0x705bf0, which sets count to twice the
        // current value, so the remaining value shown is the current count
        // of tagged entities whatever the script's `count` [O]. Run 10
        // showed 3 ogre dens left with `{count 0}` [R].
        "tags" | "tag" => Some(w.ents.values().filter(|e| crate::world::script::has_tag(e, &d.tag) && (!e.is_unit() || e.alive)).count() as f32),
        // RawScriptCounter (0x706a00; current as the raw counter term,
        // 0x7071f0 / 0x706bf0): the kingdom's living entities of the raws
        // plus those ordered at its buildings [O].
        "raw" => {
            let k = match d.kingdom.trim() {
                "" => None,
                n if n.eq_ignore_ascii_case("player") || n.eq_ignore_ascii_case("player_kingdom") => w.script_player().or(w.player),
                n => w.kingdoms.find(n),
            };
            let is = |r: &str| d.raws.iter().any(|x| x.eq_ignore_ascii_case(r));
            let n = w.ents.values().filter(|e| e.alive && (k.is_none() || e.kingdom == k) && is(&e.def.name)).count();
            let queued = w.ents.values().filter(|b| b.alive && (k.is_none() || b.kingdom == k)).flat_map(|b| b.hire.iter()).filter(|o| is(&o.name)).count();
            let c = d.count as f32;
            Some((c - (n + queued) as f32).clamp(0.0, c.max(0.0)))
        }
        // DaysScriptCounter (ctor 0x707570): reset to 0 when made, +1 on
        // every new day (event 0x6ad085, 0x707460) while active; current
        // 0x707730 [O]. The port counts the days begun since the quest
        // launched [I].
        "days" => {
            let day = |ms: i64| ms.div_euclid((crate::world::LONG_DAY as f64 * 1000.0) as i64);
            let n = launched.map_or(0, |t| day(w.now()) - day(t)) as f32;
            let c = d.count as f32;
            Some((c - n).clamp(0.0, c.max(0.0)))
        }
        _ => None,
    }
}

pub fn status(s: QuestState) -> (&'static str, &'static str, &'static str) {
    match s {
        QuestState::Active => ("#uiQuestStatusActive", "GUI_QUEST_STATUS_ACTIVE", "ICON_QUEST_STATUS_ACTIVE"),
        QuestState::Victory => ("#uiQuestStatusComplete", "GUI_QUEST_STATUS_COMPLETE", "ICON_QUEST_STATUS_COMPLETE"),
        QuestState::Defeat => ("#uiQuestStatusFailed", "GUI_QUEST_STATUS_FAILED", "ICON_QUEST_STATUS_FAILED"),
    }
}

/// The quests the log lists (0x60a5e0): launched, not hidden, the
/// player's (no kingdom named, or the player's), sorted by 0x60ba80
/// (comparator in 0x60b8e0): active quests first, the latest launched
/// first (quest +0xf4, the game time 0x668ab0 stores at launch); then
/// failed before complete; ties keep script order (the insertion sort is
/// stable for the few quests a mission has) [O]. Run 10 listed Ogres'
/// Dens (launched later) above Speak with the Mage [R].
pub fn rows(w: &World) -> Vec<QuestRow> {
    let player = w.player.and_then(|k| w.kingdoms.list.get(k)).map(|k| k.name.to_ascii_lowercase());
    let mut v: Vec<QuestRow> = w
        .mission
        .script
        .quests
        .iter()
        .zip(&w.mission.quests)
        .enumerate()
        .filter(|(_, (q, r))| r.launched && !r.disabled && (q.data.kingdom.trim().is_empty() || player.as_deref() == Some(&q.data.kingdom.trim().to_ascii_lowercase())))
        .map(|(i, (q, r))| QuestRow { index: i, launched: r.launched_ms.unwrap_or(0), main: q.data.main, title: q.data.title.clone(), description: q.data.description.clone(), counter_text: q.data.counter_text.clone(), state: r.state, remain: remain(w, &q.data, r.launched_ms) })
        .collect();
    let rank = |s: QuestState| match s {
        QuestState::Active => 0,
        QuestState::Defeat => 1,
        QuestState::Victory => 2,
    };
    v.sort_by_key(|r| (rank(r.state), if r.state == QuestState::Active { std::cmp::Reverse(r.launched) } else { std::cmp::Reverse(0) }));
    v
}

pub struct QuestLog {
    pub rows: Vec<QuestRow>,
    /// The picked row (index into `rows`).
    pub sel: Option<usize>,
}

impl QuestLog {
    pub fn new(w: &World) -> QuestLog {
        let rows = rows(w);
        // On open 0x60ada0 clears the right side and 0x60a5e0 fills both
        // lists; the row that ends up picked (QuestSelectAction 0x60a410
        // → 0x609b60) is the first additional quest, or the first main
        // quest when there are no additional ones: runs 9 and 10 in
        // single_01 picked Speak with the Mage / Ogres' Dens over the main
        // Archers' Hideouts, 13_giant_ogre (main only) its main quest [R].
        let sel = rows.iter().position(|r| !r.main).or_else(|| rows.iter().position(|r| r.main));
        QuestLog { rows, sel }
    }

    fn list(&self, main: bool) -> Vec<usize> {
        (0..self.rows.len()).filter(|&i| self.rows[i].main == main).collect()
    }

    pub fn fill(&self, win: &mut Window, gui: &Gui, vfs: &Vfs) {
        for (list, main) in [("LIST_mainquest", true), ("LIST_quest", false)] {
            let idx = self.list(main);
            let items: Vec<ListItem> = idx
                .iter()
                .map(|&i| {
                    let r = &self.rows[i];
                    let (hint, color, icon) = status(r.state);
                    ListItem {
                        captions: Vec::new(),
                        textures: Vec::new(),
                        vars: vec![
                            ("quest_name".into(), Value::Str(gui.loc.resolve(&r.title).to_owned())),
                            ("quest_name_color".into(), Value::Str(color.into())),
                            ("quest_status_icon".into(), Value::Str(icon.into())),
                            ("panel_counter_visible".into(), Value::Bool(false)),
                            ("hint".into(), Value::Str(hint.into())),
                            ("tag".into(), Value::Str(r.index.to_string())),
                        ],
                    }
                })
                .collect();
            let sel = self.sel.and_then(|s| idx.iter().position(|&i| i == s));
            win.fill_list(gui, vfs, list, &items, sel, None);
        }
        let r = self.sel.and_then(|s| self.rows.get(s));
        let left = r.and_then(|r| r.remain);
        let (name, st, color, text, counter) = match r {
            Some(r) => {
                let (s, c, _) = status(r.state);
                (gui.loc.resolve(&r.title).to_owned(), gui.loc.resolve(s).to_owned(), c, gui.loc.resolve(&r.description).to_owned(), gui.loc.resolve(&r.counter_text).to_owned())
            }
            None => Default::default(),
        };
        win.set_var("quest_name", Value::Str(name));
        win.set_var("quest_status_text", Value::Str(st));
        if !color.is_empty() {
            win.set_var("quest_status_color", Value::Str(color.into()));
        }
        win.set_var("quest_text", Value::Str(text));
        // 0x609b60: the counter shows while the quest has a counter;
        // `quest_counter_remain` is its remaining value (%d), empty when
        // it has none.
        win.set_var("quest_counter_visible", Value::Bool(left.is_some() || !counter.trim().is_empty()));
        win.set_var("quest_counter_text", Value::Str(counter));
        win.set_var("quest_counter_remain", Value::Str(left.map(|v| format!("{}", v as i64)).unwrap_or_default()));
        // The icon and the hint are set to an empty static string
        // (DAT_00a1274c) whatever the counter [O]; the layout's ICON_TIME /
        // "uiTimeCount" are editor samples.
        win.set_var("quest_counter_icon", Value::Str(String::new()));
        win.set_var("quest_counter_hint", Value::Str(String::new()));
        for (n, on) in [("LIST_event_log_vis", false), ("BUT_event_log_vis", false), ("BUT_chat_log_vis", false), ("LIST_chat_log_vis", false)] {
            win.set_var(n, Value::Bool(on));
        }
        if let Some(c) = win.root.find_mut("select_quest_description") {
            c.props.set("word_wrap", Value::Bool(true));
        }
    }

    /// A press on a row picks it. True when the window must be refilled.
    pub fn input(&mut self, win: &Window, input: Input) -> bool {
        let Input::Down { x, y, .. } = input else { return false };
        for (list, main) in [("LIST_mainquest", true), ("LIST_quest", false)] {
            if let Some(i) = win.list_item_at(list, x, y) {
                if let Some(&r) = self.list(main).get(i) {
                    self.sel = Some(r);
                    return true;
                }
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The game's Label keeps the text with its markup parsed away
    /// (+0x1870); the port keeps the tags for its renderer.
    fn plain(t: &str) -> String {
        let mut o = String::new();
        let mut tag = false;
        for ch in t.chars() {
            match ch {
                '<' => tag = true,
                '>' => tag = false,
                c if !tag => o.push(c),
                _ => {}
            }
        }
        o
    }

    #[test]
    fn install_quest_log_lists_the_launched_quests() {
        let Some(vfs) = m2_game::install::vfs() else { return };
        let gui = Gui::load(&vfs).unwrap();
        let vfs = std::sync::Arc::new(vfs);
        let mut w = World::load(vfs.clone(), "map/single_missions/single_01", 0.0, 1).unwrap();
        for _ in 0..40 {
            w.quant(crate::world::TICK_MS);
        }
        let q = QuestLog::new(&w);
        assert!(!q.rows.is_empty(), "single_01 launches its quests at the start");
        assert!(q.rows.iter().all(|r| w.mission.quests[r.index].launched));
        let mut win = gui.window(&vfs, "QUEST_LOG").unwrap();
        win.layout(1024, 768);
        q.fill(&mut win, &gui, &vfs);
        win.layout(1024, 768);
        // Three rows show in each list (`i_size_rows` 3).
        for (l, main) in [("LIST_mainquest", true), ("LIST_quest", false)] {
            let shown = win.root.find(l).unwrap().children.iter().filter(|c| c.name.starts_with("item") && c.name != "item_selected").count();
            assert_eq!(shown, q.rows.iter().filter(|r| r.main == main).count().min(3), "{l}");
        }
        assert!(!win.root.find("select_quest_name").unwrap().props.str("caption").is_empty());
        assert_eq!(status(QuestState::Victory).2, "ICON_QUEST_STATUS_COMPLETE");
    }

    /// The texts of the real quest log in 13_giant_ogre on day 4 [R run
    /// 17976, record_guitree.js]: one main quest, no additional ones.
    #[test]
    fn install_quest_log_texts_match_giant_ogre() {
        let Some(vfs) = m2_game::install::vfs() else { return };
        let gui = Gui::load(&vfs).unwrap();
        let vfs = std::sync::Arc::new(vfs);
        let mut w = World::load(vfs.clone(), "map/campaign_01/13_giant_ogre", 0.0, 1).unwrap();
        for _ in 0..40 {
            w.quant(crate::world::TICK_MS);
        }
        // The game's Label keeps the text with its markup parsed away
        // (+0x1870); the port keeps the tags for its renderer.
        let plain = |t: &str| {
            let mut o = String::new();
            let mut tag = false;
            for ch in t.chars() {
                match ch {
                    '<' => tag = true,
                    '>' => tag = false,
                    c if !tag => o.push(c),
                    _ => {}
                }
            }
            o
        };
        let q = QuestLog::new(&w);
        let main: Vec<String> = q.rows.iter().filter(|r| r.main).map(|r| plain(gui.loc.resolve(&r.title))).collect();
        let add: Vec<String> = q.rows.iter().filter(|r| !r.main).map(|r| plain(gui.loc.resolve(&r.title))).collect();
        assert_eq!(main, ["Eliminate the Threat"], "{add:?}");
        assert!(add.is_empty(), "{add:?}");
        let mut win = gui.window(&vfs, "QUEST_LOG").unwrap();
        win.layout(1024, 768);
        q.fill(&mut win, &gui, &vfs);
        win.layout(1024, 768);
        let cap = |n: &str| plain(&win.root.find(n).unwrap().props.str("caption"));
        assert_eq!(cap("select_quest_name"), "Eliminate the Threat");
        assert_eq!(cap("quest_status"), "Active");
        assert_eq!(
            cap("select_quest_description"),
            "You must deal with an ogre ravaging the local villages and towns. To give yourself time to prepare for battle, do not wake the monster while it still slumbers."
        );
    }

    /// The real quest log in single_01 after the ogre trigger [R run 10,
    /// pid 44072, record_guitree.js "questlog"]: main "Destroy all the
    /// Archers' Hideouts"; additional "Destroy all the Ogres' Dens" (the
    /// later launch) above "Speak with the Mage"; the first additional row
    /// picked, its counter "Left to destroy:" with 3 dens left.
    /// 12_tradepost [R run 12, hudrun12-35160, 1280x725]: three main
    /// quests active, latest launched first (wait_for_caravan at 312.4 s,
    /// supportcaravan at 152.2 s, the trade posts from the start), then
    /// the won visitport, out of view in a list of three rows; the
    /// days counter read 2 at 346.2 s and 1 at 381.5 s (day events at
    /// 316.5 and 361.5 s), the raw counter 2 with one trade post standing.
    #[test]
    fn install_quest_log_counters_match_run_12() {
        let Some(vfs) = m2_game::install::vfs() else { return };
        let gui = Gui::load(&vfs).unwrap();
        let vfs = std::sync::Arc::new(vfs);
        let mut w = World::load(vfs.clone(), "map/campaign_01/12_trade_posts", 0.0, 1).unwrap();
        w.quant(crate::world::TICK_MS);
        let find = |w: &World, n: &str| w.mission.script.quests.iter().position(|q| q.name == n).unwrap();
        let (build, escort, wait) = (find(&w, "buildtrdepost"), find(&w, "supportcaravan"), find(&w, "wait_for_caravan"));
        for (i, t) in [(build, 0), (escort, 152_163), (wait, 312_406)] {
            w.mission.quests[i].disabled = false;
            w.mission.quests[i].launched = true;
            w.mission.quests[i].launched_ms = Some(t);
        }
        // visitport was won by then (a hero in zone nearport) [R].
        let visit = find(&w, "visitport");
        w.mission.quests[visit].launched = true;
        w.mission.quests[visit].state = QuestState::Victory;
        let k = w.player;
        let at = w.ents.values().find(|e| e.has_class("castle") && e.kingdom == k).unwrap().pos;
        assert!(w.spawn_building_at("tradepost", m2_sim::loco::V2::new(at.x + 20.0, at.y), m2_sim::loco::V2::new(1.0, 0.0), k).is_some());
        let mut win = gui.window(&vfs, "QUEST_LOG").unwrap();
        let mut show = |w: &World, sel: usize| {
            let mut q = QuestLog::new(w);
            q.sel = Some(sel);
            win.layout(1280, 725);
            q.fill(&mut win, &gui, &vfs);
            win.layout(1280, 725);
            let cap = |n: &str| plain(gui.loc.resolve(&win.root.find(n).unwrap().props.str("caption")));
            let titles: Vec<String> = q.rows.iter().filter(|r| r.main).map(|r| plain(gui.loc.resolve(&r.title))).collect();
            let l = win.root.find("LIST_mainquest").unwrap();
            let shown = l.children.iter().filter(|c| c.visible() && c.name.strip_prefix("item").is_some_and(|n| n.parse::<usize>().is_ok())).count();
            (titles, cap("select_quest_name"), cap("counter_text_s"), cap("counter_remain_s"), (l.client.h, shown))
        };
        w.clock.time_ms = 346_194;
        let (titles, name, text, remain, h) = show(&w, 0);
        // The won Visit the Port comes last, below the three rows shown
        // (the game's item3, hidden, scroll bar shown) [R].
        assert_eq!(titles, ["Wait for the New Caravan to Arrive", "Escort the Caravan to the Palace", "Build the Trading Posts", "Visit the Port"]);
        assert_eq!((name.as_str(), text.as_str(), remain.as_str()), ("Wait for the New Caravan to Arrive", "Time Left for the New Caravan to Arrive:", "2"));
        assert_eq!(h, (175, 3), "three rows shown: 3 x 60 - 5");
        let (_, name, text, remain, _) = show(&w, 2);
        assert_eq!((name.as_str(), text.as_str(), remain.as_str()), ("Build the Trading Posts", "Left to Build:", "2"));
        w.clock.time_ms = 381_526;
        assert_eq!(show(&w, 0).3, "1");
    }

    #[test]
    fn install_quest_log_matches_run_10() {
        let Some(vfs) = m2_game::install::vfs() else { return };
        let gui = Gui::load(&vfs).unwrap();
        let vfs = std::sync::Arc::new(vfs);
        let mut w = World::load(vfs.clone(), "map/single_missions/single_01", 0.0, 1).unwrap();
        for _ in 0..40 {
            w.quant(crate::world::TICK_MS);
        }
        let find = |w: &World, n: &str| w.mission.script.quests.iter().position(|q| q.data.title == n).unwrap();
        let (mage, ogre) = (find(&w, "#sg01_Quest3_name"), find(&w, "#sg01_Quest1_name"));
        let now = w.now();
        for (i, t) in [(mage, now), (ogre, now + 5000)] {
            // ogre_near_castle enables the commented-out ogre quest
            // ("Update quest" enabled on) and launches both.
            w.mission.quests[i].disabled = false;
            w.mission.quests[i].launched = true;
            w.mission.quests[i].launched_ms = Some(t);
        }
        let q = QuestLog::new(&w);
        let titles = |main: bool| q.rows.iter().filter(|r| r.main == main).map(|r| plain(gui.loc.resolve(&r.title))).collect::<Vec<_>>();
        assert_eq!(titles(true), ["Destroy all the Archers' Hideouts"]);
        assert_eq!(titles(false), ["Destroy all the Ogres' Dens", "Speak with the Mage"]);
        let mut win = gui.window(&vfs, "QUEST_LOG").unwrap();
        win.layout(1280, 725);
        q.fill(&mut win, &gui, &vfs);
        win.layout(1280, 725);
        let cap = |n: &str| plain(&win.root.find(n).unwrap().props.str("caption"));
        assert_eq!(cap("select_quest_name"), "Destroy all the Ogres' Dens");
        assert_eq!(cap("quest_status"), "Active");
        assert_eq!(cap("counter_text_s"), "Left to destroy:");
        let dens = w.ents.values().filter(|e| crate::world::script::has_tag(e, "ogre_cave")).count();
        assert_eq!(cap("counter_remain_s"), dens.to_string());
        assert_eq!(dens, 3, "run 10 showed 3 dens left");
        // The game's rectangles at 1280x725 [R run 10]; a ControlsList
        // shrinks to its rows (0x7a27a0: LIST_mainquest 55, LIST_quest 115
        // where the layout says 175).
        let r = |n: &str| {
            let c = win.root.find(n).unwrap().client;
            (c.x, c.y, c.w, c.h)
        };
        for (n, want) in [
            ("panel_central_win", (240, 97, 800, 530)),
            ("select_quest_name", (650, 137, 380, 50)),
            ("quest_status", (670, 219, 200, 24)),
            ("counter_text_s", (670, 247, 260, 30)),
            ("counter_remain_s", (870, 247, 100, 24)),
            ("select_quest_description", (660, 277, 360, 270)),
        ] {
            assert_eq!(r(n), want, "{n}");
        }
        assert_eq!(r("LIST_mainquest"), (260, 157, 330, 55));
        assert_eq!(r("LIST_quest").3, 115);
        // ButtonWithText: the game's text child is the client area.
        let close = win.root.find("but_close").unwrap().client;
        assert_eq!((close.x, close.y, close.w, close.h), (565, 577, 150, 25), "but_close");
        let rows = |l: &str| {
            let list = win.root.find(l).unwrap();
            list.children.iter().filter(|c| c.visible() && c.name.starts_with("item") && c.name[4..].parse::<usize>().is_ok()).map(|c| (c.client.x, c.client.y, c.client.w, c.client.h)).collect::<Vec<_>>()
        };
        assert_eq!(rows("LIST_mainquest"), [(260, 157, 330, 55)]);
        assert_eq!(rows("LIST_quest"), [(260, 377, 330, 55), (260, 437, 330, 55)]);
    }

    #[test]
    fn install_quest_counters_count_down() {
        let Some(vfs) = m2_game::install::vfs() else { return };
        let vfs = std::sync::Arc::new(vfs);
        let w = World::load(vfs, "map/single_missions/single_01", 0.0, 1).unwrap();
        let mut d = m2_game::mission::QuestData { counter_type: "raw".into(), raws: vec!["castle".into()], kingdom: "player".into(), count: 3.0, ..Default::default() };
        // The player owns one castle: two to go.
        let castles = w.ents.values().filter(|e| e.alive && e.kingdom == w.player && e.def.name.eq_ignore_ascii_case("castle")).count() as f32;
        assert_eq!(remain(&w, &d, None), Some((3.0 - castles).max(0.0)));
        d.counter_type = "days".into();
        // Launched now: no day has begun since.
        assert_eq!(remain(&w, &d, Some(w.now())), Some(3.0));
        d.counter_type = "none".into();
        assert_eq!(remain(&w, &d, None), None);
    }
}
