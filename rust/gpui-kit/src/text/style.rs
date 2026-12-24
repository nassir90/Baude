use std::sync::Arc;

use gpui::{
    App, Div, FontWeight, Hsla, ParentElement as _, Pixels, Rems, StyleRefinement, Styled as _, div, linear_color_stop,
    linear_gradient, px, rems,
};

use crate::{ActiveTheme as _, highlighter::HighlightTheme};

/// A heading's size in px where the text around it is at the theme's own size, and its weight: every heading there is,
/// a reply's, an ask's and a page's.
pub fn heading(level: u8) -> (f32, FontWeight) {
    match level {
        0 | 1 => (22., FontWeight::BOLD),
        2 => (18., FontWeight::SEMIBOLD),
        3 => (16., FontWeight::SEMIBOLD),
        4 | 5 => (15., FontWeight::SEMIBOLD),
        _ => (15., FontWeight::MEDIUM),
    }
}

/// A heading's size against the text's around it.
pub fn heading_scale(level: u8, cx: &App) -> f32 {
    heading(level).0 / f32::from(cx.theme().font_size)
}

/// Code's shade, inline and in blocks.
pub fn code_shade(cx: &App) -> gpui::Hsla {
    cx.theme().foreground.opacity(0.06)
}

/// How far a code block's corner fades in over, px.
const CORNER_FADE: f32 = 14.;

/// What's over a code block's top right corner (its language, Copy): filled as the block is where it's on `on`, so a
/// long line runs under it, not through it, and faded in from the left.
pub fn code_corner(on: Hsla, radius: Pixels, cx: &App) -> Div {
    let fill = on.blend(code_shade(cx));
    let fade = linear_gradient(90., linear_color_stop(fill.opacity(0.), 0.), linear_color_stop(fill, 1.));
    div()
        .absolute()
        .top_0()
        .right_0()
        .flex()
        .child(div().w(px(CORNER_FADE)).bg(fade))
        .child(div().absolute().top_0().bottom_0().right_0().left(px(CORNER_FADE)).rounded_tr(radius).bg(fill))
}

/// TextViewStyle used to customize the style for [`TextView`]. The default is how everything that's read looks, the
/// chat's replies first: change it here, not where a view's made. A size goes by the text the view's in, so it follows
/// a zoom; whether it's dark is the theme's.
#[derive(Clone)]
pub struct TextViewStyle {
    /// Gap of each paragraphs, default is 0.35 rem.
    pub paragraph_gap: Rems,
    /// Another size for headings than [`heading`]'s, by the level (1-6) and the size of the text around.
    pub heading_font_size: Option<Arc<dyn Fn(u8, Pixels) -> Pixels + Send + Sync + 'static>>,
    /// The theme's syntax colours: the view's own to set, as is_dark.
    pub(crate) highlight_theme: Arc<HighlightTheme>,
    /// The style refinement for code blocks.
    pub code_block: StyleRefinement,
    /// The fill of what the view's in, over the theme's list colour (a message's bubble): None on that itself.
    pub over: Option<Hsla>,
    pub(crate) is_dark: bool,
}

impl PartialEq for TextViewStyle {
    fn eq(&self, other: &Self) -> bool {
        self.paragraph_gap == other.paragraph_gap
            && self.is_dark == other.is_dark
            && self.over == other.over
            && self.highlight_theme == other.highlight_theme
    }
}

impl Default for TextViewStyle {
    fn default() -> Self {
        Self {
            paragraph_gap: rems(0.35),
            heading_font_size: None,
            highlight_theme: HighlightTheme::default_light().clone(),
            code_block: StyleRefinement::default(),
            over: None,
            is_dark: false,
        }
    }
}

impl TextViewStyle {
    /// What the view's in is filled with this, over the theme's list colour.
    pub fn over(mut self, fill: Option<Hsla>) -> Self {
        self.over = fill;
        self
    }

    /// Set paragraph gap, default is 0.35 rem.
    pub fn paragraph_gap(mut self, gap: Rems) -> Self {
        self.paragraph_gap = gap;
        self
    }

    pub fn heading_font_size<F>(mut self, f: F) -> Self
    where
        F: Fn(u8, Pixels) -> Pixels + Send + Sync + 'static,
    {
        self.heading_font_size = Some(Arc::new(f));
        self
    }

    /// Set style for code blocks.
    pub fn code_block(mut self, style: StyleRefinement) -> Self {
        self.code_block = style;
        self
    }
}

#[cfg(test)]
mod tests {
    use gpui::{AppContext as _, Context, InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _, TestAppContext, Window, div, px, relative};

    use super::*;
    use crate::text::TextView;

    struct Page(f32);

    impl Render for Page {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            // (a panel with lines of its own, as Record's Meta and the Tasks page have)
            div().w(px(400.)).text_size(px(self.0)).line_height(relative(1.)).child(
                div().debug_selector(|| "view".into()).child(TextView::markdown("page", "# Heading", window, cx)),
            )
        }
    }

    /// A heading's in proportion to the text around it, on a line of its own height, not the panel's.
    #[gpui::test]
    fn a_heading_follows_the_text_around_it(cx: &mut TestAppContext) {
        let mut tall = |size: f32| {
            cx.update(crate::init);
            let (_, cx) = cx.add_window_view(|window, cx| {
                let page = cx.new(|_| Page(size));
                crate::Root::new(page, window, cx)
            });
            cx.run_until_parked();
            f32::from(cx.debug_bounds("view").expect("drawn").size.height)
        };
        let (small, large) = (tall(16.), tall(32.));
        let line = 22. * 1.618;
        assert!((large - small - line).abs() < 2., "{small} {large}");
    }

    /// Text that changes is parsed again on another thread: its code keeps the app's colours there.
    #[test]
    fn code_is_coloured_alike_on_every_thread() {
        crate::text::set_code_colours(|code, _, dark| vec![(0..code.len(), gpui::hsla(if dark { 0.5 } else { 0. }, 1., 0.5, 1.))]);
        let here = crate::text::hooks::code_colours("let a", "rust", true);
        let there = std::thread::spawn(|| crate::text::hooks::code_colours("let a", "rust", true)).join().unwrap();
        assert!(here.is_some() && here == there);
    }

    #[test]
    fn a_theme_change_is_another_look() {
        let light = TextViewStyle::default();
        assert!(light == light.clone());
        assert!(light != TextViewStyle { is_dark: true, ..light.clone() }, "its code's colours are made again");
    }
}
