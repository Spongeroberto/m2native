//! Hints: the small `HINT` window over a component that carries a `hint`
//! (GUI::HintWindow, `.\SystemLevel\Windows\HintWindow.cpp`), and the
//! `tag` strings the game's hint panel reads (`Game::Ui::HintPanel`).
//! See docs/hud.md.

use crate::gui::Window;
use crate::widget::{Component, Rect};

/// Margin the hint window keeps from the screen edges (0x7edbe0).
pub const HINT_MARGIN: i32 = 10;

impl Window {
    /// The hint of the component under a point: the deepest component on
    /// the hit path whose `show_hint` is set and whose `hint` (its
    /// `inactive_hint` while inactive [I]) is not empty, with that
    /// component's client rectangle. Properties `show_hint`, `hint` and
    /// `inactive_hint` are the generic component properties the HintWindow
    /// reads.
    pub fn hint_at(&self, x: i32, y: i32) -> Option<(String, Rect)> {
        let path = self.hit(x, y)?;
        let mut chain: Vec<&Component> = vec![&self.root];
        let mut c = &self.root;
        for &i in &path {
            c = c.children.get(i)?;
            chain.push(c);
        }
        chain.into_iter().rev().find_map(|c| {
            if !c.props.bool("show_hint") {
                return None;
            }
            let h = if c.active() { c.props.str("hint") } else { c.props.str("inactive_hint") };
            let h = if h.trim().is_empty() { c.props.str("hint") } else { h };
            (!h.trim().is_empty()).then(|| (h, c.client))
        })
    }
}

/// Where the hint window of size `size` goes next to rectangle `r`
/// (0x7edbe0): right of `r` (`r.x + r.w - 1`) when `r`'s centre is in the
/// left half of the screen, else left of it (`r.x - width`); below
/// (`r.y + r.h - 1`) in the top half, else above (`r.y - height`); then
/// kept `HINT_MARGIN` pixels inside the screen. [R] for the four
/// positions and the clamp. The half-screen test is `(2x + w − 1) / 2 <
/// trunc(screen × 0.5)` in integers, the 0.5 the constructor's, and the
/// clamp tests the far edge first, so a hint wider than the screen less
/// both margins sits at `screen − w − 10` (0x7edbe0 [O, REA rest-c]),
/// where the port compared `2x + w` with the screen and clamped to the
/// near margin last.
pub fn place_hint(r: Rect, size: (i32, i32), screen: (i32, i32)) -> (i32, i32) {
    let (w, h) = size;
    let half = |s: i32| (s as f32 * 0.5) as i32;
    let left_half = (r.x + r.w - 1 + r.x) / 2 < half(screen.0);
    let top_half = (r.h - 1 + r.y * 2) / 2 < half(screen.1);
    let mut x = if left_half { r.x + r.w - 1 } else { r.x - w };
    let mut y = if top_half { r.y + r.h - 1 } else { r.y - h };
    if screen.0 - HINT_MARGIN < x + w {
        x = screen.0 - w - HINT_MARGIN;
    } else if x < HINT_MARGIN {
        x = HINT_MARGIN;
    }
    if screen.1 - HINT_MARGIN < y + h {
        y = screen.1 - h - HINT_MARGIN;
    } else if y < HINT_MARGIN {
        y = HINT_MARGIN;
    }
    (x, y)
}

/// The hint window's size for `text` (HintWindow 0x7ede10, 0x7eda70) [O,
/// REA]: the text is measured in the `hint_text` label's font plus the
/// width of two spaces (0x8d1c6c); what is wider than a third of the
/// screen is broken at the last space that fits, a line at a time, each
/// line again with the two spaces; the width is the widest line, the
/// height the label's for that many lines, (Font+0x28 + spacing) × lines
/// − spacing (0x7c65d0) [R run 44072: 23 for one line, 61 for three of
/// minion_paragraph_c at spacing −4]. Tags are dropped and the label's
/// font measures everything. A word with
/// no space that fits is cut by the font's mean glyph width (0x7e1aa0)
/// [I: the port cuts at the last glyph that fits]. Fonts must be loaded.
pub fn hint_size(gui: &crate::Gui, label: &Component, text: &str, screen_w: i32) -> (i32, i32) {
    let font = label.props.str("font");
    let kerning = label.props.int("kerning");
    let tw = |s: &str| gui.text_width(s, &font, kerning) as i32;
    let pad = tw("  ");
    let max = screen_w / 3;
    let mut rest = text.to_owned();
    let mut w = 0;
    let mut lines = 0;
    while !rest.is_empty() && lines < 64 {
        lines += 1;
        let whole = tw(&rest) + pad;
        if whole <= max {
            w = w.max(whole);
            break;
        }
        let mut cut = None;
        let mut search = rest.len();
        while let Some(p) = rest[..search].rfind(' ') {
            if p > 0 && tw(&rest[..p]) + pad <= max {
                cut = Some(p);
                break;
            }
            search = p;
        }
        let p = cut.unwrap_or_else(|| {
            let mut n = rest.char_indices().map(|(i, _)| i).skip(1).take_while(|&i| tw(&rest[..i]) + pad <= max).last().unwrap_or(0);
            if n == 0 {
                n = rest.char_indices().nth(1).map_or(rest.len(), |(i, _)| i);
            }
            n
        });
        w = w.max(tw(&rest[..p]) + pad);
        rest = rest[p..].to_owned();
    }
    let lh = gui.font_max_height(&font).unwrap_or(0.0) as i32;
    let sp = label.props.int("spacing");
    (w, ((lh + sp) * lines - sp).max(0))
}

/// The fields of a hint tag: `name{#Strength_name}about{#Strength_desc}`
/// (parsed at 0x5c4ad0: `name`, `hotkey`, `about`, `extra`, `state`).
/// Braces nest; text between fields is ignored.
pub fn parse_tag(tag: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let b = tag.as_bytes();
    let mut i = 0;
    let mut key_start = 0;
    while i < b.len() {
        if b[i] == b'{' {
            let key = tag[key_start..i].trim().to_ascii_lowercase();
            let mut depth = 1;
            let start = i + 1;
            let mut j = start;
            while j < b.len() && depth > 0 {
                match b[j] {
                    b'{' => depth += 1,
                    b'}' => depth -= 1,
                    _ => {}
                }
                j += 1;
            }
            let end = if depth == 0 { j - 1 } else { j };
            let key = key.rsplit(|c: char| c.is_whitespace()).next().unwrap_or("").to_owned();
            out.push((key, tag[start..end].to_owned()));
            i = j;
            key_start = j;
            continue;
        }
        i += 1;
    }
    out
}

/// One field of a parsed tag.
pub fn tag_field<'a>(fields: &'a [(String, String)], key: &str) -> Option<&'a str> {
    fields.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_split_into_fields() {
        let f = parse_tag("name{#Strength_name}about{#Strength_desc}");
        assert_eq!(f, vec![("name".into(), "#Strength_name".into()), ("about".into(), "#Strength_desc".into())]);
        let f = parse_tag("name{a {b}} about{x}");
        assert_eq!(tag_field(&f, "name"), Some("a {b}"));
        assert_eq!(tag_field(&f, "about"), Some("x"));
        assert!(parse_tag("12").is_empty());
    }

    #[test]
    fn hint_goes_beside_the_component_and_stays_on_screen() {
        let screen = (1024, 768);
        // Top left: to the right and below.
        assert_eq!(place_hint(Rect { x: 100, y: 100, w: 48, h: 48 }, (150, 23), screen), (147, 147));
        // Bottom right: to the left and above.
        assert_eq!(place_hint(Rect { x: 900, y: 700, w: 48, h: 48 }, (150, 23), screen), (750, 677));
        // Clamped 10 pixels inside.
        assert_eq!(place_hint(Rect { x: 0, y: 0, w: 4, h: 4 }, (150, 23), screen), (10, 10));
        // 0x7edbe0: a rectangle centred on the middle (2x + w = 1024) is
        // still in the left half, (1023) / 2 < 512.
        assert_eq!(place_hint(Rect { x: 500, y: 100, w: 24, h: 24 }, (150, 23), screen), (523, 123));
        // Wider than the screen less both margins: the far edge's clamp.
        assert_eq!(place_hint(Rect { x: 100, y: 100, w: 4, h: 4 }, (1010, 23), screen), (4, 103));
    }
}
