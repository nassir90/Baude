//! Names the app knows in a text (a file's, a function's, a pull request's: Baude's Signal), each drawn as a link of its
//! own look wherever it's written, in plain words, in code or in a table (TextView::names). The app finds them in the
//! text's source and is told as one's clicked, right-clicked or pointed at.

use std::{ops::Range, sync::Arc};

use gpui::{App, HighlightStyle, Pixels, Point, SharedString, Window};

/// A name in a text's source.
#[derive(Clone)]
pub struct Name {
    /// Where it is, its backticks with it.
    pub at: Range<usize>,
    /// Its words, as they're read.
    pub said: SharedString,
    pub url: SharedString,
    /// Its words' look, over the one they're written in.
    pub look: HighlightStyle,
    /// Its logo, what's after it and its tooltip; or, with a patch, the pill it is.
    pub pill: super::Pill,
}

/// What's done to a name (its address).
pub enum NameEvent<'a> {
    Clicked(&'a str, Point<Pixels>),
    /// Right-clicked.
    Asked(&'a str, Point<Pixels>),
    Entered(&'a str),
    Left(&'a str),
}

/// A text's names, in order, and who's told of what's done to them.
#[derive(Clone)]
pub struct Names {
    pub all: Arc<[Name]>,
    pub told: Arc<dyn Fn(NameEvent, &mut Window, &mut App) + Send + Sync>,
}

impl std::fmt::Debug for Names {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Names({})", self.all.len())
    }
}

impl Names {
    /// Those written in a stretch of the source (from) that reads as text, where they are in that. code: it's one span of
    /// code, so one name or none.
    pub(super) fn within<'a>(&'a self, from: &'a Range<usize>, text: &'a str, code: bool) -> impl Iterator<Item = (Range<usize>, &'a Name)> {
        let first = self.all.partition_point(|name| name.at.start < from.start);
        let mut after = 0;
        self.all[first..].iter().take_while(|name| name.at.end <= from.end).filter_map(move |name| {
            if code {
                return (name.at == *from).then_some((0..text.len(), name));
            }
            // (as far into it as in the source, or on from there: an escape, or a quote's marks at the start of a line,
            // are in the source alone)
            let here = name.at.start - from.start;
            let start = match text.get(here..) {
                Some(rest) if here >= after && rest.starts_with(&*name.said) => here,
                _ => after + text.get(after..)?.find(&*name.said)?,
            };
            after = start + name.said.len();
            Some((start..after, name))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_found_where_its_written() {
        let pill = crate::text::Pill::plain(None, gpui::red(), "".into(), "".into());
        let name = |at: Range<usize>, said: &'static str| Name { at, said: said.into(), url: said.into(), look: Default::default(), pill: pill.clone() };
        let names = |all: Vec<Name>| Names { all: all.into(), told: Arc::new(|_, _, _| {}) };
        let found = |names: &Names, from: Range<usize>, text: &str, code: bool| names.within(&from, text, code).map(|(r, _)| r).collect::<Vec<_>>();
        // (each of two that read the same is its own; one in another stretch isn't here)
        let two = names(vec![name(3..6, "abc"), name(11..14, "abc"), name(20..23, "abc")]);
        assert_eq!(found(&two, 0..16, "in abc and abc !", false), [3..6, 11..14]);
        // (> a quote's second line: its mark isn't in the text)
        let quoted = names(vec![name(8..11, "abc")]);
        assert_eq!(found(&quoted, 2..11, "on\n\nabc", false), [4..7]);
        // (a span of code is one, or none)
        assert_eq!(found(&names(vec![name(0..5, "abc")]), 0..5, "abc", true), [0..3]);
        assert!(found(&names(vec![name(1..4, "abc")]), 0..5, "abc", true).is_empty());
    }
    /// The names abc in a text, in order: n0, n1…, a span of code with its backticks. What's done to them is kept in log.
    fn named(md: &str, log: &Arc<std::sync::Mutex<Vec<String>>>, pill: impl Fn(usize) -> crate::text::Pill) -> Names {
        let all = md.match_indices("abc").enumerate().map(|(n, (at, said))| {
            let code = md[..at].ends_with('`') as usize;
            Name { at: at - code..at + said.len() + code, said: said.into(), url: format!("n{n}").into(), look: Default::default(), pill: pill(n) }
        });
        let log = log.clone();
        let told = move |event: NameEvent, _: &mut Window, _: &mut App| log.lock().unwrap().push(match event {
            NameEvent::Clicked(url, _) => format!("clicked {url}"),
            NameEvent::Asked(url, _) => format!("asked {url}"),
            NameEvent::Entered(url) => format!("in {url}"),
            NameEvent::Left(url) => format!("out {url}"),
        });
        Names { all: all.collect(), told: Arc::new(told) }
    }

    struct Reply(&'static str, Names);
    impl gpui::Render for Reply {
        fn render(&mut self, w: &mut Window, cx: &mut gpui::Context<Self>) -> impl gpui::IntoElement {
            crate::text::TextView::markdown("reply", self.0, w, cx).selectable(true).shared_selection(true).names(Some(self.1.clone()))
        }
    }

    /// Wherever it's written, a name is its own: pointed at, clicked and right-clicked, the app's told which; a link's words
    /// are the link's.
    #[gpui::test]
    fn a_name_is_a_link_wherever_its_written(cx: &mut gpui::TestAppContext) {
        use gpui::{MouseButton, point, px};
        const MD: &str = "see abc, **abc** and `abc`\n\n> on\n> abc\n\n- [x] abc\n\n| a | b |\n|---|---|\n| abc | `abc` |\n\n### abc\n\n[an abc](https://example.org)";
        cx.update(crate::init);
        let log = Arc::new(std::sync::Mutex::new(Vec::new()));
        let names = named(MD, &log, |_| crate::text::Pill::plain(None, gpui::red(), "".into(), "".into()));
        assert_eq!(names.all.len(), 9);
        let (_, cx) = cx.add_window_view(|_, _| Reply(MD, names));
        cx.run_until_parked();
        let mut found: Vec<(String, Point<Pixels>)> = Vec::new();
        for y in 0..80 {
            for x in 0..240 {
                let at = point(px(x as f32 * 8.), px(y as f32 * 5.));
                cx.simulate_mouse_move(at, None, Default::default());
                for told in std::mem::take(&mut *log.lock().unwrap()) {
                    if let Some(url) = told.strip_prefix("in ") && found.iter().all(|f| f.0 != url) {
                        found.push((url.to_owned(), at));
                    }
                }
            }
        }
        let mut seen: Vec<_> = found.iter().map(|f| f.0.as_str()).collect();
        seen.sort();
        assert_eq!(seen, ["n0", "n1", "n2", "n3", "n4", "n5", "n6", "n7"]);
        for (url, at) in found {
            cx.simulate_mouse_move(at, None, Default::default());
            log.lock().unwrap().clear();
            for button in [MouseButton::Left, MouseButton::Right] {
                cx.simulate_mouse_down(at, button, Default::default());
                cx.simulate_mouse_up(at, button, Default::default());
            }
            cx.simulate_mouse_move(point(px(900.), px(700.)), None, Default::default());
            assert_eq!(*log.lock().unwrap(), [format!("clicked {url}"), format!("asked {url}"), format!("out {url}")]);
        }
    }

    /// A name's logo and the count after it are drawn, not copied; the words selected of it are.
    #[gpui::test]
    fn a_name_is_copied_as_its_words(cx: &mut gpui::TestAppContext) {
        use gpui::{point, px};
        const MD: &str = "see abc and `abc` now";
        cx.update(crate::init);
        let log = Arc::new(std::sync::Mutex::new(Vec::new()));
        let names = named(MD, &log, |n| crate::text::Pill::plain((n == 0).then(|| "".into()), gpui::red(), ["3", ""][n].into(), "".into()));
        let (_, cx) = cx.add_window_view(|_, _| Reply(MD, names));
        cx.run_until_parked();
        let window = cx.update(|window, _| window.window_handle().window_id());
        let mut copied = |from: f32, to: f32| {
            crate::text::set_shared_selection(window, Some((point(px(from), px(2.)), point(px(to), px(12.)))));
            cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
            crate::text::shared_pieces(window).into_iter().map(|p| p.1).collect::<Vec<_>>().concat()
        };
        assert_eq!(copied(0., 900.), "see abc and abc now");
        // (each more letter selected copies one more, or none over the logo and the count)
        let grown: Vec<String> = (1..90).map(|x| copied(0., x as f32 * 4.)).collect();
        assert!(grown.windows(2).all(|w| w[1].starts_with(&w[0])), "{grown:?}");
        assert!(grown.iter().any(|t| t == "see a" || t == "see ab"), "{grown:?}");
        crate::text::set_shared_selection(window, None);
    }
}
