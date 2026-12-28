//! The loading screen (`LOADING_SCR`, LoadingScreenWindow, Majesty2.exe
//! 0x4079f0; docs/hud.md "Loading screen").
//!
//! What it shows comes from a playlist of `interface/screen_list/*.pls`
//! (format in that folder's `playlist_readme.txt`): `@include`,
//! `@slideshow S` (seconds per picture), `@tipshow S` (seconds per tip),
//! `@shuffle`, `@background`, `@showlogo`, `@showtips`, `@showlegal`, `@!x`
//! to turn a flag off, `@target W H`, then picture files from
//! `interface/screen_list/textures/`. A single mission uses
//! `single_mission.pls`, a campaign level `campaign_01.pls`, a multiplayer
//! game `multiplayer_mission.pls`, a save `loading_game.pls` [O: the files;
//! I: which list each launch picks].
//!
//! The tips are `#Tip<N>` with N drawn at random until a key exists (up to
//! ten draws, 0x473220), changed every `@tipshow` seconds (0x473380); the
//! picture changes every `@slideshow` seconds, shuffled or in order
//! (0x4730f0) [O]. For a `.mi` the window shows the mission's title and
//! description (0x4083e0) [O]. When the mission has loaded the progress bar
//! hides and `but_start` shows (0x4081a0); StartGameProcess (0x407ae0, the
//! button, base.dll event 0x6ad1a4) starts the game [O].

use m2_vfs::Vfs;
use m2_ui::{DrawList, Gui, Input, Rect, UiEvent, Value, Window};

const DIR: &str = "interface/screen_list/";

/// A parsed playlist.
#[derive(Debug, Clone, PartialEq)]
pub struct Playlist {
    pub slideshow: f64,
    pub tipshow: f64,
    pub shuffle: bool,
    pub background: bool,
    pub logo: bool,
    pub tips: bool,
    pub legal: bool,
    pub stretch: bool,
    pub pictures: Vec<String>,
}

impl Default for Playlist {
    fn default() -> Playlist {
        // `@slideshow` defaults to 3 s (playlist_readme.txt).
        Playlist { slideshow: 3.0, tipshow: 30.0, shuffle: false, background: false, logo: false, tips: false, legal: false, stretch: false, pictures: Vec::new() }
    }
}

impl Playlist {
    pub fn load(vfs: &Vfs, name: &str) -> Playlist {
        let mut p = Playlist::default();
        p.read(vfs, name, 0);
        p
    }

    fn read(&mut self, vfs: &Vfs, name: &str, depth: u32) {
        let Ok(data) = vfs.read(&format!("{DIR}{name}")) else { return };
        let text = String::from_utf8_lossy(&data).into_owned();
        for line in text.lines() {
            let line = line.split(';').next().unwrap_or("").trim();
            if line.is_empty() {
                continue;
            }
            let Some(cmd) = line.strip_prefix('@') else {
                self.pictures.push(format!("{DIR}textures/{line}"));
                continue;
            };
            let (on, cmd) = match cmd.strip_prefix('!') {
                Some(c) => (false, c),
                None => (true, cmd),
            };
            let mut words = cmd.split_whitespace();
            let key = words.next().unwrap_or("").to_ascii_lowercase();
            let num = words.next().and_then(|v| v.parse::<f64>().ok());
            match key.as_str() {
                "include" if depth < 4 => {
                    if let Some(f) = cmd.split_whitespace().nth(1) {
                        self.read(vfs, f, depth + 1);
                    }
                }
                "slideshow" => self.slideshow = num.unwrap_or(3.0),
                "tipshow" => self.tipshow = num.unwrap_or(30.0),
                "shuffle" => self.shuffle = on,
                "background" => self.background = on,
                "showlogo" => self.logo = on,
                "showtips" => self.tips = on,
                "showlegal" => self.legal = on,
                "stretch" => self.stretch = on,
                _ => {}
            }
        }
    }
}

/// What is being loaded, for the texts and the playlist.
#[derive(Debug, Clone, PartialEq)]
pub enum What {
    /// A mission: its title and description texts (`#key` or plain).
    Mission { title: String, description: String, campaign: bool },
    Multiplayer { title: String, description: String },
    Save,
}

pub struct LoadScreen {
    pub win: Window,
    pub list: Playlist,
    pub pic: usize,
    pub ready: bool,
    slide_t: f64,
    tip_t: f64,
    /// The game's LCG (0x473220: `x * 0x7ff8a3ed + 0x2aa01d31`, `>> 8`).
    rng: u32,
    max_tip: u32,
    size: (i32, i32),
    /// PANEL_texts sized for `size` ([`LoadScreen::fit_texts`]).
    fitted: bool,
}

impl LoadScreen {
    pub fn new(gui: &Gui, vfs: &Vfs, what: &What, size: (i32, i32), seed: u32) -> Option<LoadScreen> {
        let mut win = gui.window(vfs, "LOADING_SCR").ok()?;
        let list = Playlist::load(
            vfs,
            match what {
                What::Mission { campaign: true, .. } => "campaign_01.pls",
                What::Mission { .. } => "single_mission.pls",
                What::Multiplayer { .. } => "multiplayer_mission.pls",
                What::Save => "loading_game.pls",
            },
        );
        let (title, desc) = match what {
            What::Mission { title, description, .. } | What::Multiplayer { title, description } => (gui.loc.resolve(title).to_owned(), gui.loc.resolve(description).to_owned()),
            What::Save => (String::new(), String::new()),
        };
        let info = !matches!(what, What::Save);
        // 0x4083e0 for a `.mi`: the texts panel, the logo, no message box;
        // the picture is drawn by the port under the window, so the
        // window's own background panel is hidden when there is one [I].
        win.set_var("briefing_title", Value::Str(title));
        win.set_var("mission_description", Value::Str(desc));
        // 0x4083e0 (both branches): PANEL_info and panel_base_design2
        // show only without `@background` (playlist +0x11), the logo is
        // `@showlogo` (+0x15), the legal panel `@showlegal` (+0x14);
        // CONTENT_MSG shows #uiContentVerificationFailed only when the
        // game's content check failed (0x5fd260), never here [O].
        win.set_var("info_panel_vis", Value::Bool(!list.background));
        if let Some(c) = win.root.find_mut("PANEL_new_text") {
            c.props.set("visible", Value::Bool(info));
        }
        if let Some(c) = win.root.find_mut("mission_description") {
            c.props.set("word_wrap", Value::Bool(true));
        }
        win.set_var("CONTENT_MSG_vis", Value::Bool(false));
        win.set_var("PANEL_main_calliber_fr_vis", Value::Bool(list.logo));
        win.set_var("PANEL_img_legal_vis", Value::Bool(list.legal));
        win.set_var("panel_background_vis", Value::Bool(!list.background));
        win.set_var("state", Value::Str(gui.loc.resolve("#uiLoading").to_owned()));
        win.set_var("percent", Value::Int(0));
        win.set_var("progress_visible", Value::Bool(true));
        win.set_var("start_visible", Value::Bool(false));
        if let Some(c) = win.root.find_mut("panel_hint") {
            c.props.set("visible", Value::Bool(list.tips));
        }
        // The highest `#Tip<N>` the texts have.
        let max_tip = (1..=200).take_while(|n| gui.loc.get(&format!("#Tip{n}")).is_some()).last().unwrap_or(0);
        let mut s = LoadScreen { win, list, pic: 0, ready: false, slide_t: 0.0, tip_t: 0.0, rng: seed, max_tip, size, fitted: false };
        if s.list.shuffle && !s.list.pictures.is_empty() {
            s.pic = (s.next() as usize) % s.list.pictures.len();
        }
        s.new_tip(gui);
        s.win.layout(size.0, size.1);
        Some(s)
    }

    fn next(&mut self) -> u32 {
        self.rng = self.rng.wrapping_mul(0x7ff8_a3ed).wrapping_add(0x2aa0_1d31);
        self.rng >> 8
    }

    fn new_tip(&mut self, gui: &Gui) {
        if self.max_tip == 0 {
            return;
        }
        let n = self.next() % self.max_tip + 1;
        let t = gui.loc.resolve(&format!("#Tip{n}")).to_owned();
        self.win.set_var("hint_text", Value::Str(t));
    }

    /// The mission has loaded: the progress bar goes, Start shows
    /// (0x4081a0).
    pub fn loaded(&mut self) {
        self.ready = true;
        self.win.set_var("percent", Value::Int(100));
        self.win.set_var("progress_visible", Value::Bool(false));
        self.win.set_var("start_visible", Value::Bool(true));
    }

    /// A multiplayer mission has loaded here (0x4081a0 when
    /// Game::Multiplayer::Initialized): the bar stays full under
    /// `#uiWaiting` and no Start button shows; the screen goes when every
    /// machine has loaded and the game starts [O]. `ready` stays false so
    /// no key or click starts it.
    pub fn waiting(&mut self, gui: &Gui) {
        self.win.set_var("percent", Value::Int(100));
        self.win.set_var("state", Value::Str(gui.loc.resolve("#uiWaiting").to_owned()));
    }

    /// Time passes: the slide show and the tips.
    pub fn advance(&mut self, gui: &Gui, dt: f64) {
        self.slide_t += dt;
        self.tip_t += dt;
        let n = self.list.pictures.len();
        if n > 1 && self.slide_t >= self.list.slideshow {
            self.slide_t = 0.0;
            self.pic = if self.list.shuffle {
                // 0x4730f0: another picture than the current.
                let mut p = self.pic;
                while p == self.pic {
                    p = self.next() as usize % n;
                }
                p
            } else {
                (self.pic + 1) % n
            };
        }
        if self.tip_t >= self.list.tipshow {
            self.tip_t = 0.0;
            self.new_tip(gui);
        }
    }

    pub fn resize(&mut self, w: i32, h: i32) {
        self.size = (w, h);
        self.fitted = false;
        self.win.layout(w, h);
    }

    /// True when the game should start: a press on `but_start`
    /// (StartGameProcess) or Enter/Space once loaded.
    pub fn input(&mut self, input: Input) -> bool {
        let ev = self.win.handle(input);
        self.ready && ev.iter().any(|e| matches!(e, UiEvent::Message { action: Some(a), message, .. } if a == "StartGameProcess" && message.eq_ignore_ascii_case("MT_MOUSELCLICK")))
    }

    /// The texts panel's size (0x4083e0 for a `.mi`, 0x4089e3..0x408bd7)
    /// [O, REA assembly]: `mission_description` (a ScrollText) is given
    /// widths from 500 up in steps of 10, while below the screen's width
    /// less 100, until its text (0x794950 -> 0x7c6250, after the layout
    /// vcall +0x38) is less tall than the screen's height less 300; then
    /// PANEL_texts takes that width and the text's height, and shows when
    /// there is a description and the height is above 0. The game laid
    /// 24_dark_mage's briefing at 1280x725 in 570 x 411 [R lords13-6436].
    pub fn fit_texts(&mut self, gui: &mut Gui, vfs: &Vfs) {
        self.fitted = true;
        let (sw, sh) = self.size;
        let Some(desc) = self.win.root.find("mission_description").cloned() else { return };
        // The caption may sit on the ScrollText's label.
        let label = desc.children.iter().find(|c| c.name.eq_ignore_ascii_case("label") && !c.props.str("caption").is_empty()).cloned().unwrap_or_else(|| desc.clone());
        gui.caption_height(vfs, &label);
        let bw = gui.skin.defaults.get("SCROLLBAR").and_then(|d| d.get("width")).map_or(20, m2_ui::Value::as_int);
        let bar = desc.props.bool_or("scroll_bar_visible", true);
        let box_h = label.client.h;
        // 0x795d10: the label takes the ScrollText's own width, narrowed
        // by the bar when `scroll_bar_visible` is set and the text
        // overflows: single_01's label rect was 500 wide in a 500 px
        // ScrollText, no frame taken off [R run r60-40840,
        // record_text181.js on 0x7bcb50 from 0x7da137].
        let height = |w: i32| {
            let cw = w;
            let narrow = if bar { gui.text_height_in(&label, cw - bw) } else { 0 };
            if bar && narrow > box_h { narrow } else { gui.text_height_in(&label, cw) }
        };
        let (mut w, mut h) = (500, 0);
        if sw - 100 > 500 {
            loop {
                h = height(w);
                if h < sh - 300 {
                    break;
                }
                w += 10;
                if w >= sw - 100 {
                    break;
                }
            }
        }
        let shown = !label.props.str("caption").is_empty() && h > 0;
        if let Some(c) = self.win.root.find_mut("mission_description") {
            c.props.set("width", Value::Int(w));
        }
        if let Some(c) = self.win.root.find_mut("PANEL_texts") {
            c.props.set("width", Value::Int(w));
            c.props.set("height", Value::Int(h));
            c.props.set("visible", Value::Bool(shown));
        }
        self.win.layout(sw, sh);
    }

    pub fn draw(&mut self, gui: &mut Gui, vfs: &Vfs) -> DrawList {
        if !self.fitted {
            self.fit_texts(gui, vfs);
        }
        let (w, h) = self.size;
        let mut list = DrawList::default();
        if let Some(p) = self.list.pictures.get(self.pic).cloned() {
            let clip = Rect { x: 0, y: 0, w, h };
            // The pictures are made for `@target 1280 720`: fill the
            // screen keeping that aspect, centred [I].
            let (tw, th) = (1280.0f32, 720.0f32);
            let s = (w as f32 / tw).max(h as f32 / th);
            let (dw, dh) = (tw * s, th * s);
            let (x0, y0) = ((w as f32 - dw) * 0.5, (h as f32 - dh) * 0.5);
            gui.draw_image_file(vfs, &p, [x0, y0, x0 + dw, y0 + dh], 0xffff_ffff, clip, &mut list);
        }
        list.cmds.extend(gui.draw(vfs, &self.win, self.size).cmds);
        list
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_loading_screen_reads_the_playlists() {
        let Some(vfs) = m2_game::install::vfs() else { return };
        let single = Playlist::load(&vfs, "single_mission.pls");
        assert_eq!((single.slideshow, single.tipshow, single.shuffle, single.logo, single.tips, single.legal), (10.0, 30.0, true, true, true, false));
        assert_eq!(single.pictures.len(), 5);
        assert!(single.pictures.iter().all(|p| p.starts_with("interface/screen_list/textures/")));
        let save = Playlist::load(&vfs, "loading_game.pls");
        assert!(save.legal && !save.logo && save.slideshow == 5.0);
        let gui = Gui::load(&vfs).unwrap();
        let what = What::Mission { title: "#single_01_name".into(), description: "x".into(), campaign: false };
        let mut s = LoadScreen::new(&gui, &vfs, &what, (1280, 720), 1).unwrap();
        assert!(s.max_tip > 0, "the texts have #Tip keys");
        assert!(!s.input(Input::Down { x: 640, y: 700, button: m2_ui::MouseButton::Left }), "no start before the mission loaded");
        s.loaded();
        s.win.layout(1280, 720);
        let b = s.win.root.find("but_start").unwrap().frame;
        let (x, y) = (b.x + b.w / 2, b.y + b.h / 2);
        let down = s.input(Input::Down { x, y, button: m2_ui::MouseButton::Left });
        let up = s.input(Input::Up { x, y, button: m2_ui::MouseButton::Left });
        assert!(down || up, "a click on but_start starts the game");
        let before = s.pic;
        s.advance(&gui, 10.5);
        assert_ne!(s.pic, before, "the slide show moves on after @slideshow seconds");
        // @background hides PANEL_info and panel_base_design2 (0x4083e0).
        assert!(!s.win.root.find("PANEL_info").unwrap().visible());
        // A multiplayer mission loaded here: a full bar under #uiWaiting,
        // no Start (0x4081a0).
        let mp = What::Multiplayer { title: "#single_01_name".into(), description: "x".into() };
        let mut s = LoadScreen::new(&gui, &vfs, &mp, (1280, 720), 1).unwrap();
        s.waiting(&gui);
        s.win.layout(1280, 720);
        assert!(!s.ready);
        assert!(!s.win.root.find("but_start").unwrap().visible());
        assert!(s.win.root.find("progress").unwrap().visible());
        assert_eq!(s.win.root.find("progress").unwrap().props.int("value"), 100);
        assert_eq!(s.win.root.find("state").unwrap().props.str("caption"), gui.loc.resolve("#uiWaiting"));
    }

    /// A campaign level's briefing is this screen (the map button's
    /// 0x604b30 -> 0x604890 sends 0x6ddd16; after the shop login the game
    /// goes GameStateLoadLevel with LOADING_SCR, but_start then
    /// StartGameProcess) [R run 44088, 13_giant_ogre]: title, description,
    /// a tip, the logo; once loaded the bar hides and Start shows.
    #[test]
    fn install_loading_screen_briefing_matches_giant_ogre() {
        let Some(vfs) = m2_game::install::vfs() else { return };
        let gui = Gui::load(&vfs).unwrap();
        let what = What::Mission { title: "#13_giant_ogre_name".into(), description: "#13_giant_ogre_briefing".into(), campaign: true };
        let mut s = LoadScreen::new(&gui, &vfs, &what, (1280, 720), 1).unwrap();
        s.loaded();
        s.win.layout(1280, 720);
        let strip = |t: &str| {
            let mut o = String::new();
            let mut tag = false;
            for c in t.chars() {
                match c {
                    '<' => tag = true,
                    '>' => tag = false,
                    _ if !tag => o.push(c),
                    _ => {}
                }
            }
            o
        };
        let cap = |n: &str| s.win.root.find(n).unwrap_or_else(|| panic!("{n}")).props.str("caption").to_owned();
        assert_eq!(cap("win_title_text"), "The Big Trouble");
        let label = s.win.root.find("mission_description").unwrap().children.iter().find(|c| c.name == "label").map(|c| c.props.str("caption").to_owned()).unwrap_or_else(|| cap("mission_description"));
        let d = strip(&label);
        assert!(d.starts_with("One Sunny Day on the Eastern Forests"), "{d}");
        assert!(d.contains("could you possibly see to the ogre that's been terrorizing her lands."), "{d}");
        assert!(d.ends_with("begin construction of a Royal Palace on your Great Aunt's lands!"), "{d}");
        assert!(s.win.root.find("PANEL_new_text").unwrap().visible());
        assert!(s.win.root.find("PANEL_main_calliber_fr").unwrap().visible());
        assert!(s.win.root.find("panel_hint").unwrap().visible());
        assert!(!s.win.root.find("progress").unwrap().visible());
        assert!(s.win.root.find("but_start").unwrap().visible());
        let b = s.win.root.find("but_start").unwrap();
        let start = b.find("button_text").map(|c| c.props.str("caption").to_owned()).unwrap_or_else(|| b.props.str("text").to_owned());
        assert_eq!(gui.loc.resolve(&start), "Start");
    }

    /// 24_dark_mage started from the campaign map [R run lords13-6436,
    /// record_guitree.js "load"]: title "Shadow of the Past", the briefing
    /// in `label`, a tip, Start shown once loaded.
    #[test]
    fn install_loading_screen_briefing_matches_dark_mage() {
        let Some(vfs) = m2_game::install::vfs() else { return };
        let gui = Gui::load(&vfs).unwrap();
        let what = What::Mission { title: "#24_dark_mage_name".into(), description: "#24_dark_mage_briefing".into(), campaign: true };
        let mut s = LoadScreen::new(&gui, &vfs, &what, (1280, 725), 1).unwrap();
        s.loaded();
        s.win.layout(1280, 725);
        let cap = |n: &str| s.win.root.find(n).unwrap_or_else(|| panic!("{n}")).props.str("caption").to_owned();
        assert_eq!(cap("win_title_text"), "Shadow of the Past");
        let label = s.win.root.find("mission_description").unwrap().children.iter().find(|c| c.name == "label").map(|c| c.props.str("caption").to_owned()).unwrap_or_else(|| cap("mission_description"));
        // The game's caption is 1472 bytes with its tags.
        assert_eq!(label.len(), 1472);
        assert!(label.contains("One Evening on the Edge of the Desert"), "{label}");
        assert!(label.ends_with("surrounded by minotaurs...</font></block>") || label.contains("surrounded by minotaurs..."), "{label}");
        // The texts panel fitted to the screen (0x4083e0): the game gave
        // PANEL_texts 570 x 411 [R lords13-6436], as the port does with
        // the tagged-text line step (Font+0x28), a top-level block's right
        // margin of 6, lines measured with the label's kerning and the
        // label as wide as the ScrollText [R run r60-40840].
        let mut gui = gui;
        s.fit_texts(&mut gui, &vfs);
        let pt = s.win.root.find("PANEL_texts").unwrap();
        let (w, h) = (pt.props.int("width"), pt.props.int("height"));
        assert!(h > 0 && h < 725 - 300 && pt.visible(), "{w} x {h}");
        assert_eq!(s.win.root.find("mission_description").unwrap().props.int("width"), w);
        assert_eq!((w, h), (570, 411));
        assert!(s.win.root.find("but_start").unwrap().visible());
        assert!(!s.win.root.find("progress").unwrap().visible());
    }

    /// single_01's loading screen [R run r60-40840, record_text181.js]: the
    /// briefing's blocks break into 1, 6 and 5 lines in the 500 px label,
    /// text height 309, so PANEL_texts stays 500 wide.
    #[test]
    fn install_loading_screen_fits_single_01_like_r60() {
        let Some(vfs) = m2_game::install::vfs() else { return };
        let mut gui = Gui::load(&vfs).unwrap();
        let what = What::Mission { title: "#single_01_name".into(), description: "#single_01_briefing".into(), campaign: true };
        let mut s = LoadScreen::new(&gui, &vfs, &what, (1280, 725), 1).unwrap();
        s.loaded();
        s.win.layout(1280, 725);
        s.fit_texts(&mut gui, &vfs);
        let pt = s.win.root.find("PANEL_texts").unwrap();
        assert_eq!((pt.props.int("width"), pt.props.int("height")), (500, 309));
    }
}
