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
    /// The source they were found in.
    pub text: SharedString,
    pub all: Arc<[Name]>,
    pub told: Arc<dyn Fn(NameEvent, &mut Window, &mut App) + Send + Sync>,
}

impl std::fmt::Debug for Names {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Names({})", self.all.len())
    }
}

impl Names {
    /// Those written in a stretch of the source (from) that reads as text, where they are in that.
    pub(super) fn within<'a>(&'a self, from: &'a Range<usize>, text: &'a str) -> impl Iterator<Item = (Range<usize>, &'a Name)> {
        let first = self.all.partition_point(|name| name.at.start < from.start);
        let mut after = 0;
        self.all[first..].iter().take_while(|name| name.at.end <= from.end).filter_map(move |name| {
            // (as far into it as in the source; or, with an escape, a code's marks or a quote's in the source alone, the
            // one that has as many that read the same before it)
            let here = name.at.start - from.start;
            let start = if from.len() == text.len() {
                text.get(here..).filter(|rest| rest.starts_with(&*name.said)).map(|_| here)?
            } else {
                let before = self.text.get(from.start..name.at.start)?.matches(&*name.said).count();
                text.match_indices(&*name.said).nth(before)?.0
            };
            if start < after {
                return None;
            }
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
        let names = |source: &'static str, all: Vec<Name>| Names { text: source.into(), all: all.into(), told: Arc::new(|_, _, _| {}) };
        let found = |names: &Names, from: Range<usize>, text: &str| names.within(&from, text).map(|(r, _)| r).collect::<Vec<_>>();
        // (each of two that read the same is its own; one in another stretch isn't here)
        let two = names("in abc and abc !\n\n- abc", vec![name(3..6, "abc"), name(11..14, "abc"), name(20..23, "abc")]);
        assert_eq!(found(&two, 0..16, "in abc and abc !"), [3..6, 11..14]);
        // (> a quote's second line: its mark isn't in the text)
        let quoted = names("> on\n> abc", vec![name(7..10, "abc")]);
        assert_eq!(found(&quoted, 2..10, "on\nabc"), [3..6]);
        // (another word that starts as it does isn't it, before it or after)
        let near = names("> abcs\n> abc\n> abcs", vec![name(9..12, "abc")]);
        assert_eq!(found(&near, 2..19, "abcs\nabc\nabcs"), [5..8]);
        // (a span of code, its marks one or two, with or without room in them)
        for (source, at) in [("`abc`", 0..5), ("``abc``", 1..6), ("` abc `", 0..7)] {
            assert_eq!(found(&names(source, vec![name(at, "abc")]), 0..source.len(), "abc"), [0..3], "{source}");
        }
        // (the view still has an older text)
        assert!(found(&names("in abc", vec![name(3..6, "abc")]), 0..6, "at all").is_empty());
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
        Names { text: md.to_owned().into(), all: all.collect(), told: Arc::new(told) }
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

    /// Something over a name has its clicks, and a press elsewhere let go of on one isn't a click of it.
    #[gpui::test]
    fn only_a_press_on_a_name_in_sight_clicks_it(cx: &mut gpui::TestAppContext) {
        use gpui::{InteractiveElement as _, MouseButton, ParentElement as _, Styled as _, point, px};
        struct Under(Reply, bool);
        impl gpui::Render for Under {
            fn render(&mut self, w: &mut Window, cx: &mut gpui::Context<Self>) -> impl gpui::IntoElement {
                let reply = crate::text::TextView::markdown("reply", self.0.0, w, cx).names(Some(self.0.1.clone()));
                let over = self.1.then(|| gpui::div().absolute().top_0().left_0().size_full().occlude());
                gpui::div().relative().size_full().child(reply).children(over)
            }
        }
        const MD: &str = "abc is in";
        cx.update(crate::init);
        let log = Arc::new(std::sync::Mutex::new(Vec::new()));
        let names = named(MD, &log, |_| crate::text::Pill::plain(None, gpui::red(), "".into(), "".into()));
        let (view, cx) = cx.add_window_view(|_, _| Under(Reply(MD, names), false));
        cx.run_until_parked();
        let (name, away) = (point(px(6.), px(9.)), point(px(6.), px(300.)));
        let press = |cx: &mut gpui::VisualTestContext, button, down, up| {
            cx.simulate_mouse_move(down, None, Default::default());
            cx.simulate_mouse_down(down, button, Default::default());
            cx.simulate_mouse_move(up, button, Default::default());
            cx.simulate_mouse_up(up, button, Default::default());
            std::mem::take(&mut *log.lock().unwrap()).into_iter().filter(|t| !t.starts_with("in ") && !t.starts_with("out ")).collect::<Vec<_>>()
        };
        assert_eq!(press(cx, MouseButton::Left, name, name), ["clicked n0"]);
        assert!(press(cx, MouseButton::Left, away, name).is_empty());
        assert_eq!(press(cx, MouseButton::Right, name, name), ["asked n0"]);
        view.update(cx, |view, cx| {
            view.1 = true;
            cx.notify();
        });
        cx.run_until_parked();
        for button in [MouseButton::Left, MouseButton::Right] {
            assert!(press(cx, button, name, name).is_empty());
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
