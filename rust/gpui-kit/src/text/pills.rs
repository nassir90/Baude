//! (Baude) A link drawn as a pill: a logo and a few words on a rounded patch in a colour of their own, in the line they're
//! written in and at its size (a pull request's: git's merge logo and its number). The app says which links are, and
//! what they read (hooks::set_link_pills); they're clicked, right-clicked and selected as the links they are, and copied
//! as what the app says they stand for.

use std::ops::Range;

use gpui::{
    AnyElement, App, AvailableSpace, Bounds, Hsla, InteractiveElement as _, IntoElement as _, Pixels, SharedString,
    StatefulInteractiveElement as _, Styled as _, TextLayout, TextStyle, TransformationMatrix, Window, div, fill, point, px,
    size,
};

use crate::tooltip::Tooltip;

/// A link as a pill; or, with no patch (plain), a name in the line's own letters, a logo before it and a count after.
#[derive(Clone)]
pub struct Pill {
    /// What of the link's words is shortened: each stretch of them, and what's read there.
    pub edits: Vec<(Range<usize>, String)>,
    /// What's written after its words, faintly: how many it may be.
    pub after: SharedString,
    /// Its logo (an asset's path).
    pub logo: Option<SharedString>,
    pub ink: Hsla,
    pub patch: Option<Hsla>,
    pub struck: bool,
    pub tip: SharedString,
    /// What copying any of it gives.
    pub copied: SharedString,
    pub room: PillRoom,
}

impl Pill {
    /// A name with no patch: its logo, in ink; what's after its words; its tooltip.
    pub fn plain(logo: Option<SharedString>, ink: Hsla, after: SharedString, tip: SharedString) -> Self {
        let room = PillRoom { before: px(0.), gap: px(1.), after: px(0.), radius: px(0.) };
        Self { edits: Vec::new(), after, logo, ink, patch: None, struck: false, tip, copied: SharedString::default(), room }
    }
}

/// The room in a pill: before its logo, between that and its words, after them; its corners.
#[derive(Clone, Copy)]
pub struct PillRoom {
    pub before: Pixels,
    pub gap: Pixels,
    pub after: Pixels,
    pub radius: Pixels,
}

/// A pill in the text that's laid out: where it is, and where its words start in that.
#[derive(Clone)]
pub(super) struct PlacedPill {
    pub range: Range<usize>,
    words: usize,
    end: usize,
    written: SharedString,
    pub pill: Pill,
}

/// A pill's place in the text it was in and the text it's in now.
struct Move {
    was: Range<usize>,
    now: Range<usize>,
    /// Where its words start now, and what of them changed: each stretch (from its own start), and how long it is now.
    words: usize,
    cuts: Vec<(Range<usize>, usize)>,
    /// It's a plain name, its words as they were: any of them is copied on its own.
    plain: bool,
}

/// Where a text's places went as its pills were written into it.
#[derive(Default)]
pub(super) struct Moves {
    /// The text before they were.
    was: SharedString,
    pills: Vec<Move>,
}

impl Moves {
    fn at(&self, old: usize, end: bool) -> usize {
        let (mut was, mut now) = (0, 0);
        for m in self.pills.iter().take_while(|m| m.was.start < old) {
            if old < m.was.end {
                (was, now) = (m.was.start, m.words);
                for (cut, len) in m.cuts.iter().map(|(c, len)| (m.was.start + c.start..m.was.start + c.end, len)) {
                    if old <= cut.start {
                        break;
                    }
                    now += cut.start - was;
                    if old < cut.end {
                        return if end { now + len } else { now };
                    }
                    now += len;
                    was = cut.end;
                }
                break;
            }
            (was, now) = (m.was.end, m.now.end);
        }
        now + old - was
    }

    /// A range of the text it was, in the text it is: one starting or ending where a pill does has all of it.
    pub fn range(&self, old: &Range<usize>) -> Range<usize> {
        self.at(old.start, false)..self.at(old.end, true)
    }

    /// A range of the text it is, in the text it was: any of a pill is all of it, as it's copied, a plain name
    /// as much of it as that is.
    pub(super) fn back(&self, now: &Range<usize>) -> Range<usize> {
        let at = |new: usize, end: bool| {
            let (mut was, mut from) = (0, 0);
            for m in self.pills.iter().take_while(|m| m.now.start < new) {
                if new < m.now.end {
                    return match m.plain {
                        true => m.was.start + new.saturating_sub(m.words).min(m.was.len()),
                        false if end => m.was.end,
                        false => m.was.start,
                    };
                }
                (was, from) = (m.was.end, m.now.end);
            }
            was + new - from
        };
        at(now.start, false)..at(now.end, true)
    }

    pub(super) fn was(&self) -> &SharedString {
        &self.was
    }
}

/// A space no line ends at.
const SPACE: &str = "\u{a0}";
/// What's kept clear of a pill's patch at each end.
const MARGIN: Pixels = px(1.);
/// A pill's words longer than this may go over a line's end; shorter ones are kept together.
const TOGETHER: usize = 32;

fn logo_size(font: Pixels) -> Pixels {
    (font * 0.86).round()
}

/// text with its pills (each link's range, in order) written into it: their words as they read, with room before and
/// after them for the logo and the patch's ends, in spaces of the text's own font (style, font: its size).
pub(super) fn place_pills(
    text: &str,
    pills: Vec<(Range<usize>, Pill)>,
    style: &TextStyle,
    font: Pixels,
    window: &mut Window,
) -> (String, Moves, Vec<PlacedPill>) {
    let system = window.text_system();
    let space = system
        .advance(system.resolve_font(&style.font()), font, ' ')
        .map_or(font * 0.25, |s| s.width)
        .max(px(1.));
    let room = |wide: Pixels| SPACE.repeat((wide / space).round().max(1.) as usize);
    let mut out = String::with_capacity(text.len());
    let (mut moves, mut placed, mut at) = (Moves { was: text.to_owned().into(), pills: Vec::new() }, Vec::new(), 0);
    for (range, pill) in pills {
        let Some(said) = text.get(range.clone()).filter(|s| !s.is_empty() && range.start >= at) else { continue };
        out.push_str(&text[at..range.start]);
        let start = out.len();
        if pill.patch.is_some() || pill.logo.is_some() {
            out.push_str(&room(MARGIN + pill.room.before + logo_size(font) + pill.room.gap));
        }
        let words = out.len();
        // (what's shortened, and the spaces its words are kept together by)
        let mut cuts = pill.edits.clone();
        cuts.retain(|(cut, _)| said.get(cut.clone()).is_some());
        if pill.patch.is_some() && said.chars().count() <= TOGETHER {
            let spaces = said.match_indices(' ').map(|(i, s)| (i..i + s.len(), SPACE.to_owned()));
            cuts.extend(spaces.filter(|(at, _)| !pill.edits.iter().any(|(cut, _)| cut.contains(&at.start))).collect::<Vec<_>>());
            cuts.sort_by_key(|(cut, _)| cut.start);
        }
        let mut from = 0;
        for (cut, to) in &cuts {
            out.push_str(&said[from..cut.start]);
            out.push_str(to);
            from = cut.end;
        }
        out.push_str(&said[from..]);
        let end = out.len();
        out.push_str(&pill.after);
        if pill.patch.is_some() {
            out.push_str(&room(pill.room.after + MARGIN));
        }
        moves.pills.push(Move {
            was: range.clone(),
            now: start..out.len(),
            words,
            plain: pill.patch.is_none() && cuts.is_empty(),
            cuts: cuts.into_iter().map(|(cut, to)| (cut, to.len())).collect(),
        });
        placed.push(PlacedPill { range: start..out.len(), words, end, written: said.to_owned().into(), pill });
        at = range.end;
    }
    out.push_str(&text[at..]);
    (out, moves, placed)
}

impl PlacedPill {
    pub(super) fn words(&self) -> Range<usize> {
        self.words..self.end
    }

    pub(super) fn copies(&self) -> Copies {
        let words = self.pill.patch.is_none().then(|| self.words());
        Copies { range: self.range.clone(), words, copied: self.pill.copied.clone(), written: self.written.clone() }
    }

    /// Its patch, a piece for each line it's on, and where on the first its words start. The spaces made for it are its
    /// room, whatever they came to in the letters they're drawn in: it's as near to what's before it as to what's after.
    fn patches(&self, text: &str, layout: &TextLayout, font: Pixels) -> (Vec<Bounds<Pixels>>, Option<Pixels>) {
        let line = layout.line_height();
        let tall = (font * 1.3).round().min(line);
        let mut lines: Vec<(Pixels, Pixels, Pixels)> = Vec::new();
        let mut words = None;
        for (i, ch) in text[self.range.clone()].char_indices() {
            let i = self.range.start + i;
            let Some((at, next)) = super::inline::glyph_span(layout, i, ch) else { continue };
            let right = next.filter(|n| n.y == at.y).map_or(at.x + font * 0.5, |n| n.x);
            if i == self.words {
                words = Some(at.x);
            }
            match lines.last_mut() {
                Some(l) if l.0 == at.y => l.2 = l.2.max(right),
                _ => lines.push((at.y, at.x, right)),
            }
        }
        if let Some(first) = lines.first_mut() {
            first.1 += MARGIN;
        }
        if let Some(last) = lines.last_mut() {
            last.2 -= MARGIN;
        }
        let patches = lines
            .into_iter()
            .map(|(y, left, right)| Bounds::new(point(left, y + (line - tall) / 2.), size(right - left, tall)))
            .collect();
        (patches, words)
    }

    /// Its patch and logo, to go under the text that's laid out.
    pub(super) fn paint(&self, text: &str, layout: &TextLayout, font: Pixels, window: &mut Window, cx: &mut App) {
        let (patches, words) = self.patches(text, layout, font);
        for (patch, fills) in patches.iter().zip(self.pill.patch.iter().cycle()) {
            window.paint_quad(fill(*patch, *fills).corner_radii(self.pill.room.radius));
        }
        if let (Some(first), Some(words), Some(path)) = (patches.first(), words, &self.pill.logo) {
            let logo = logo_size(font);
            let room = self.pill.room;
            let before = (words - first.left() - logo) * (room.before / (room.before + room.gap).max(px(1.)));
            let at = point(first.left() + before, first.center().y - logo / 2.);
            let _ = window.paint_svg(
                Bounds::new(at, size(logo, logo)),
                path.clone(),
                None,
                TransformationMatrix::unit(),
                self.pill.ink,
                cx,
            );
        }
    }

    /// Its tooltip's place: nothing seen, over its patch.
    pub(super) fn tip(&self, n: usize, text: &str, layout: &TextLayout, font: Pixels, window: &mut Window, cx: &mut App) -> Vec<AnyElement> {
        if self.pill.tip.is_empty() {
            return Vec::new();
        }
        let (patches, _) = self.patches(text, layout, font);
        patches
            .into_iter()
            .enumerate()
            .map(|(i, patch)| {
                let said = self.pill.tip.clone();
                let mut over = div()
                    .id(SharedString::from(format!("pill-{n}-{i}")))
                    .size_full()
                    .tooltip(move |window, cx| Tooltip::new(said.clone()).build(window, cx))
                    .into_any_element();
                let room = size(AvailableSpace::Definite(patch.size.width), AvailableSpace::Definite(patch.size.height));
                over.prepaint_as_root(patch.origin, room, window, cx);
                over
            })
            .collect()
    }
}

/// A pill in a text, by what's copied for it, and the words of its link.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Copies {
    range: Range<usize>,
    /// Its words, if it's a plain name: as much of them is copied as is selected.
    words: Option<Range<usize>>,
    copied: SharedString,
    written: SharedString,
}

impl Copies {
    /// Words drawn without all that's written for them, copied as that.
    pub(super) fn of(range: Range<usize>, written: &str) -> Self {
        let written = SharedString::from(written.to_owned());
        Self { range, words: None, copied: written.clone(), written }
    }
}

thread_local! {
    static AS_WRITTEN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// What's selected read (read) with pills in the words they're written in.
pub(super) fn as_written<T>(read: impl FnOnce() -> T) -> T {
    AS_WRITTEN.set(true);
    let out = read();
    AS_WRITTEN.set(false);
    out
}

/// What's copied of text between two of its places: each pill any of which is in it as what it stands for.
pub(super) fn copied(text: &str, selected: Range<usize>, pills: &[Copies]) -> String {
    let mut out = String::new();
    let mut at = selected.start;
    for pill in pills.iter().filter(|p| p.range.end > selected.start && p.range.start < selected.end) {
        out.push_str(text.get(at..pill.range.start).unwrap_or_default());
        out.push_str(match &pill.words {
            Some(words) => text.get(words.start.max(selected.start)..words.end.min(selected.end)).unwrap_or_default(),
            None if AS_WRITTEN.get() => &pill.written,
            None => &pill.copied,
        });
        at = pill.range.end;
    }
    out.push_str(text.get(at..selected.end).unwrap_or_default());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pill(edits: Vec<(Range<usize>, String)>) -> Pill {
        let room = PillRoom { before: px(4.), gap: px(3.), after: px(5.), radius: px(4.) };
        Pill {
            edits, after: "".into(), logo: Some("".into()), ink: gpui::red(), patch: Some(gpui::red()), struck: false, tip: "".into(),
            copied: "https://example.org/12".into(), room,
        }
    }

    #[gpui::test]
    fn places_follow_the_words(cx: &mut gpui::TestAppContext) {
        let cx = cx.add_empty_window();
        cx.update(|window, _| {
            // see [PR #12 now](…)[#12](…), done
            let text = "see PR #12 now#12, done";
            let pills = vec![(4..14, pill(vec![(0..6, "12".into())])), (14..17, pill(vec![(0..3, "12".into())]))];
            let (out, moves, placed) = place_pills(text, pills, &TextStyle::default(), px(15.), window);
            let shown = |r: Range<usize>| out[moves.range(&r)].trim_matches('\u{a0}').to_owned();
            assert_eq!(out.replace('\u{a0}', ""), "see 12now12, done");
            assert_eq!(shown(0..4), "see ");
            assert_eq!(moves.range(&(4..14)), placed[0].range);
            assert_eq!(moves.range(&(14..17)), placed[1].range);
            assert_eq!(moves.range(&(0..4)).end, placed[0].range.start);
            assert_eq!(shown(17..23), ", done");
            assert_eq!(moves.range(&(17..23)).start, placed[1].range.end);
            // (and back: any of one is all of it)
            assert_eq!(moves.back(&(0..placed[0].range.start)), 0..4);
            assert_eq!(moves.back(&(2..placed[0].range.start + 2)), 2..14);
            assert_eq!(moves.back(&(placed[1].range.end..out.len())), 17..23);
            assert_eq!(moves.back(&(0..out.len())), 0..text.len());
            // (a word inside one: bold in a link)
            assert_eq!(shown(11..14), "now");
            assert_eq!(shown(5..14), "12\u{a0}now");
            // (any of a pill copied is all of what it stands for)
            let copies: Vec<_> = placed.iter().map(PlacedPill::copies).collect();
            assert_eq!(copied(&out, 0..placed[0].range.start, &copies), "see ");
            assert_eq!(copied(&out, 2..placed[0].range.start + 2, &copies), "e https://example.org/12");
            assert_eq!(copied(&out, placed[1].range.start..out.len(), &copies), "https://example.org/12, done");
            assert_eq!(as_written(|| copied(&out, 0..out.len(), &copies)), text);
        });
    }

    #[gpui::test]
    fn part_of_a_plain_name_is_that_part(cx: &mut gpui::TestAppContext) {
        let cx = cx.add_empty_window();
        cx.update(|window, _| {
            let name = Pill::plain(Some("".into()), gpui::red(), "3".into(), "".into());
            let (out, moves, placed) = place_pills("see abc now", vec![(4..7, name)], &TextStyle::default(), px(15.), window);
            let words = placed[0].words();
            assert_eq!(&out[words.clone()], "abc");
            assert_eq!(moves.back(&(0..words.start + 1)), 0..5);
            assert_eq!(moves.back(&(words.start + 1..out.len())), 5..11);
            // (its logo and its count are none of its words)
            assert_eq!(moves.back(&(0..words.start)), 0..4);
            assert_eq!(moves.back(&(0..words.end + 1)), 0..7);
            // (an edit past its words changes nothing)
            let (out, ..) = place_pills("#12", vec![(0..3, pill(vec![(1..9, "x".into())]))], &TextStyle::default(), px(15.), window);
            assert_eq!(out.trim_matches('\u{a0}'), "#12");
        });
    }

    /// A pill clicked and right-clicked is its link, over its logo too; selected and copied, what it stands for.
    #[gpui::test]
    fn a_pill_is_its_link(cx: &mut gpui::TestAppContext) {
        use gpui::{Context, IntoElement, MouseButton, Render};
        use std::{cell::RefCell, rc::Rc};
        const URL: &str = "https://example.org/12";
        struct Reply;
        impl Render for Reply {
            fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                crate::text::TextView::markdown("reply", "[**PR** #12](https://example.org/12) is in", w, cx)
                    .selectable(true)
                    .shared_selection(true)
            }
        }
        cx.update(crate::init);
        let log = Rc::new(RefCell::new(Vec::new()));
        let (opened, menued) = (log.clone(), log.clone());
        crate::text::set_link_opener(move |url, _, _| {
            opened.borrow_mut().push(format!("open {url}"));
            true
        });
        crate::text::set_link_menu(move |url, _, _, _| {
            menued.borrow_mut().push(format!("menu {url}"));
            true
        });
        crate::text::set_link_pills(|url, said, found, _| {
            assert_eq!((said, found), ("PR #12", false));
            (url == URL).then(|| pill(vec![(0..6, "12".into())]))
        });
        let (_, cx) = cx.add_window_view(|_, _| Reply);
        cx.run_until_parked();
        // (over its logo)
        let at = point(px(12.), px(9.));
        for button in [MouseButton::Left, MouseButton::Right] {
            cx.simulate_mouse_down(at, button, Default::default());
            cx.simulate_mouse_up(at, button, Default::default());
        }
        assert_eq!(*log.borrow(), [format!("open {URL}"), format!("menu {URL}")]);
        let window = cx.update(|window, _| window.window_handle().window_id());
        crate::text::set_shared_selection(window, Some((point(px(0.), px(2.)), point(px(600.), px(12.)))));
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        let pieces = crate::text::shared_pieces(window);
        assert_eq!(pieces.iter().map(|p| p.1.as_str()).collect::<Vec<_>>(), ["https://example.org/12 is in"]);
        crate::text::set_shared_selection(window, None);
    }

    /// A passage kept before a link in it was a pill is still marked once it's one; a right click leaves what's selected.
    #[gpui::test]
    fn a_kept_passage_stays_as_a_pill_comes(cx: &mut gpui::TestAppContext) {
        use gpui::{Context, IntoElement, Modifiers, MouseButton, Render};
        struct Reply(crate::text::PassageMarks);
        impl Render for Reply {
            fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                self.0.begin_frame();
                crate::text::TextView::markdown("said", "#12 is in and the totals follow", w, cx)
                    .selectable(true)
                    .links_from(|text| if PILLED.get() { vec![(0..text.find(' ').unwrap(), "https://example.org/12".into())] } else { Vec::new() })
                    .passage_marks(Some(self.0.clone()))
            }
        }
        thread_local!(static PILLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
        cx.update(crate::init);
        crate::text::set_link_pills(|_, _, found, _| found.then(|| pill(vec![(0..3, "12".into())])));
        let marks = crate::text::PassageMarks::default();
        let kept = marks.clone();
        let (_, cx) = cx.add_window_view(move |_, _| Reply(kept));
        let draw = |cx: &mut gpui::VisualTestContext| {
            cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        };
        let picked = |cx: &mut gpui::VisualTestContext| {
            cx.update(|window, cx| crate::text::selected_text_view(window.window_handle().window_id(), cx)).map(|(_, words)| words)
        };
        draw(cx);
        let (from, to) = (point(px(60.), px(9.)), point(px(150.), px(9.)));
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_move(to, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
        draw(cx);
        let words = picked(cx).expect("a passage");
        cx.simulate_mouse_down(from, MouseButton::Right, Modifiers::default());
        cx.simulate_mouse_up(from, MouseButton::Right, Modifiers::default());
        draw(cx);
        assert_eq!(picked(cx).as_deref(), Some(words.as_str()));
        marks.replace_intersections("said", false);
        marks.keep(&words);
        for pilled in [false, true] {
            PILLED.set(pilled);
            draw(cx);
            let hit = marks.marked_at(point(px(105.), px(9.)));
            assert!(hit, "marked, pilled: {pilled}");
        }
    }
}
