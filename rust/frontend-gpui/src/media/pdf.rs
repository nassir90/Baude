//! A PDF read in the app: its pages one under another, scrolled and zoomed, each drawn (hayro, the same on every
//! system) as it comes into sight, as sharp as it's shown, on a thread of the document's own; those out of sight let go
//! of.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
};

use client_core::copy::say;
use futures::StreamExt as _;
use gpui::{
    Context, InteractiveElement, IntoElement, ParentElement, Pixels, Point, Render, RenderImage, ScrollHandle, StatefulInteractiveElement,
    Styled, Window, div, img, prelude::FluentBuilder, px,
};
use hayro::{
    PixmapSettings, RenderCache, RenderSettings,
    hayro_interpret::InterpreterSettings,
    hayro_syntax::{Pdf, page::Page},
    vello_cpu::color::palette::css::WHITE,
};

/// The widest a page is drawn, in pixels: past it, it's drawn larger from that.
const WIDEST: f32 = 4096.;
/// Its widest on the screen, fitted; the room round the pages.
const FITTED: f32 = 920.;
const GAP: f32 = 12.;
const ZOOM: (f32, f32) = (0.5, 6.);

/// f's answer, a page this can't draw said as an error (it's another's file: whatever's in it, the app goes on).
fn caught<T>(f: impl FnOnce() -> T) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).map_err(|_| say("media.not_drawn", &[]))
}

fn read(path: &Path) -> Result<Pdf, String> {
    let data = std::fs::read(path).map_err(|e| e.to_string())?;
    let pdf = caught(|| Pdf::new(data))?.map_err(|e| format!("{e:?}"))?;
    if caught(|| pdf.pages().len())? == 0 {
        return Err(say("media.no_pages", &[]));
    }
    Ok(pdf)
}

/// A page wide pixels wide.
fn drawn<'a>(page: &'a Page<'a>, cache: &RenderCache<'a>, wide: f32) -> Option<image::RgbaImage> {
    let (w, h) = page.render_dimensions();
    // (no taller than a picture can be: one page as long as a roll)
    let scale = (wide / w.max(1.)).min(16_000. / h.max(1.));
    // (whole pixels, and a hair over: it cuts off what's short of one)
    let whole = |n: f32| ((n * scale).round().max(1.) + 0.01) / n.max(1.);
    let settings = PixmapSettings { x_scale: whole(w), y_scale: whole(h), bg_color: WHITE };
    let made = hayro::render(page, cache, &InterpreterSettings::default(), &RenderSettings::default(), &settings);
    let (w, h) = (u32::from(made.width()), u32::from(made.height()));
    image::RgbaImage::from_raw(w, h, made.data_as_u8_slice().to_vec())
}

/// Its first page at most tall pixels high, and how many it has.
pub fn first(path: &Path, tall: u32) -> Result<(image::RgbaImage, usize), String> {
    let pdf = read(path)?;
    let pages = pdf.pages();
    let (w, h) = pages[0].render_dimensions();
    let made = caught(|| drawn(&pages[0], &RenderCache::new(), tall as f32 * w / h.max(1.)))?;
    Ok((made.ok_or_else(|| say("media.not_drawn", &[]))?, pages.len()))
}

/// What a document's thread tells.
enum Told {
    /// Its pages' sizes; or why it can't be read.
    Read(Result<Vec<(f32, f32)>, String>),
    Page { n: usize, wide: u32, image: Option<Arc<RenderImage>> },
}

/// path read on a thread of its own, which then draws the pages asked for (n, wide), the last asked first, till no one
/// asks.
fn pages(path: PathBuf) -> (mpsc::Sender<(usize, u32)>, futures::channel::mpsc::UnboundedReceiver<Told>) {
    let (ask, asked) = mpsc::channel::<(usize, u32)>();
    let (tell, told) = futures::channel::mpsc::unbounded();
    std::thread::spawn(move || {
        let pdf = match read(&path) {
            Ok(pdf) => pdf,
            Err(why) => {
                let _ = tell.unbounded_send(Told::Read(Err(why)));
                return;
            }
        };
        let pages = pdf.pages();
        let _ = tell.unbounded_send(Told::Read(Ok(pages.iter().map(Page::render_dimensions).collect())));
        let cache = RenderCache::new();
        let mut waiting: Vec<(usize, u32)> = Vec::new();
        loop {
            if waiting.is_empty() {
                let Ok(next) = asked.recv() else { return };
                waiting.push(next);
            }
            // (scrolled past, or zoomed again, meanwhile: a page is drawn once, as it was last asked for)
            for next in asked.try_iter() {
                waiting.retain(|(n, _)| *n != next.0);
                waiting.push(next);
            }
            let Some((n, wide)) = waiting.pop() else { continue };
            let image = pages.get(n).and_then(|page| caught(|| drawn(page, &cache, wide as f32)).ok().flatten());
            if tell.unbounded_send(Told::Page { n, wide, image: image.map(crate::scene::render_image) }).is_err() {
                return;
            }
        }
    });
    (ask, told)
}

/// A PDF's pages, scrolled through.
pub struct PdfView {
    ask: mpsc::Sender<(usize, u32)>,
    /// Each page's size; None till it's read.
    sizes: Option<Vec<(f32, f32)>>,
    failed: bool,
    zoom: f32,
    scroll: ScrollHandle,
    /// The pages drawn, how wide each is; and those asked for.
    held: HashMap<usize, (u32, Arc<RenderImage>)>,
    asked: HashMap<usize, u32>,
    /// Where it's to be scrolled once it's laid out at a new zoom.
    then: Option<Point<Pixels>>,
}

impl PdfView {
    pub fn new(path: &Path, cx: &mut Context<Self>) -> Self {
        let (ask, mut told) = pages(path.to_owned());
        let name = path.display().to_string();
        cx.spawn(async move |weak, cx| {
            while let Some(told) = told.next().await {
                let going = weak.update(cx, |this, cx| {
                    match told {
                        Told::Read(Ok(sizes)) => this.sizes = Some(sizes),
                        Told::Read(Err(why)) => {
                            eprintln!("{name}: not read: {why}");
                            this.failed = true;
                        }
                        Told::Page { n, wide, image } => {
                            if let Some(image) = image && let Some((_, old)) = this.held.insert(n, (wide, image)) {
                                cx.drop_image(old, None);
                            }
                        }
                    }
                    cx.notify();
                });
                if going.is_err() {
                    return;
                }
            }
        })
        .detach();
        cx.on_release(|this, cx| {
            for (_, (_, image)) in this.held.drain() {
                cx.drop_image(image, None);
            }
        })
        .detach();
        Self {
            ask,
            sizes: None,
            failed: false,
            zoom: 1.,
            scroll: ScrollHandle::new(),
            held: HashMap::new(),
            asked: HashMap::new(),
            then: None,
        }
    }

    pub fn failed(&self) -> bool {
        self.failed
    }

    /// Whether a page of it's drawn (the voice:click-media scene).
    #[cfg(feature = "snapshot")]
    pub fn drawn(&self) -> bool {
        !self.held.is_empty()
    }

    /// A page's width on the screen, the view this wide.
    fn wide(&self, room: f32) -> f32 {
        (room - 2. * GAP).clamp(80., FITTED) * self.zoom
    }

    /// Each page's top and height, wide this much; and how high they all are.
    fn laid(sizes: &[(f32, f32)], wide: f32) -> (Vec<(f32, f32)>, f32) {
        let mut top = GAP;
        let laid = sizes
            .iter()
            .map(|(w, h)| {
                let high = wide * h / w.max(1.);
                let at = (top, high);
                top += high + GAP;
                at
            })
            .collect();
        (laid, top)
    }

    /// Zoomed to z, what's at `at` (in the window; None: its middle) kept there.
    pub fn zoom_to(&mut self, z: f32, at: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        let z = z.clamp(ZOOM.0, ZOOM.1);
        let bounds = self.scroll.bounds();
        let k = z / self.zoom;
        let from = at.map_or(bounds.size.height / 2., |at| at.y - bounds.origin.y);
        let side = at.map_or(bounds.size.width / 2., |at| at.x - bounds.origin.x);
        let offset = self.scroll.offset();
        self.zoom = z;
        self.then = Some(Point { x: side - (side - offset.x) * k, y: from - (from - offset.y) * k });
        cx.notify();
    }

    /// A key: whether it's one of its own.
    pub fn key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let high = self.scroll.bounds().size.height;
        let step = match key {
            "+" | "=" => return self.zoomed(self.zoom * 1.25, cx),
            "-" => return self.zoomed(self.zoom / 1.25, cx),
            "0" => return self.zoomed(1., cx),
            "down" => px(-60.),
            "up" => px(60.),
            "pagedown" | "space" => high * -0.9,
            "pageup" => high * 0.9,
            "home" => px(1e7),
            "end" => px(-1e7),
            _ => return false,
        };
        let offset = self.scroll.offset();
        let most = self.scroll.max_offset().y;
        self.scroll.set_offset(Point { x: offset.x, y: (offset.y + step).clamp(-most, px(0.)) });
        cx.notify();
        true
    }

    fn zoomed(&mut self, z: f32, cx: &mut Context<Self>) -> bool {
        self.zoom_to(z, None, cx);
        true
    }
}

impl Render for PdfView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bounds = self.scroll.bounds();
        let laid_out = bounds.size.width > px(1.);
        if !laid_out {
            window.request_animation_frame();
        }
        if let Some(then) = self.then.take() {
            self.scroll.set_offset(then);
        }
        let room = f32::from(if laid_out { bounds.size.width } else { window.viewport_size().width });
        let high = f32::from(if laid_out { bounds.size.height } else { window.viewport_size().height });
        let wide = self.wide(room);
        let sizes = self.sizes.clone().unwrap_or_default();
        let (laid, all) = Self::laid(&sizes, wide);
        let top = -f32::from(self.scroll.offset().y);
        // (those in sight, and half a view on either side)
        let near: Vec<usize> = (0..laid.len()).filter(|n| laid[*n].0 + laid[*n].1 > top - high / 2. && laid[*n].0 < top + high * 1.5).collect();
        let pixels = (wide * window.scale_factor()).min(WIDEST).round() as u32;
        for n in &near {
            if self.held.get(n).map(|(w, _)| *w) != Some(pixels) && self.asked.get(n) != Some(&pixels) {
                self.asked.insert(*n, pixels);
                let _ = self.ask.send((*n, pixels));
            }
        }
        let gone: Vec<usize> = self.held.keys().copied().filter(|n| !near.contains(n)).collect();
        for n in gone {
            self.asked.remove(&n);
            if let Some((_, image)) = self.held.remove(&n) {
                cx.drop_image(image, Some(window));
            }
        }
        self.asked.retain(|n, _| near.contains(n));
        let middle = top + high / 2.;
        let on = laid.iter().position(|(t, h)| t + h + GAP > middle).unwrap_or(laid.len().saturating_sub(1)) + 1;
        let across = room.max(wide + 2. * GAP);
        div()
            .size_full()
            .relative()
            .child(
                div()
                    .id("pdf-pages")
                    .size_full()
                    .overflow_scroll()
                    .track_scroll(&self.scroll)
                    // (⌘ or Ctrl and a wheel, or a pinch: zoomed about the pointer)
                    .on_scroll(cx.listener(|this, ev: &gpui::ScrollEvent, _, cx| {
                        if ev.modifiers.platform || ev.modifiers.control {
                            let by = f32::from(ev.delta.pixel_delta(px(20.)).y);
                            this.zoom_to(this.zoom * (1. + by / 200.).clamp(0.5, 2.), Some(ev.position), cx);
                            cx.stop_propagation();
                        } else {
                            cx.notify();
                        }
                    }))
                    .on_pinch(cx.listener(|this, ev: &gpui::PinchEvent, _, cx| {
                        this.zoom_to(this.zoom * (1. + ev.delta), Some(ev.position), cx);
                        cx.stop_propagation();
                    }))
                    .child(div().relative().w(px(across)).h(px(all.max(1.))).children(near.iter().map(|n| {
                        let (t, h) = laid[*n];
                        div()
                            .absolute()
                            .top(px(t))
                            .left(px((across - wide) / 2.))
                            .w(px(wide))
                            .h(px(h))
                            .bg(gpui::white())
                            .when_some(self.held.get(n), |el, (_, image)| el.child(img(Arc::clone(image)).size_full()))
                    }))),
            )
            .when(sizes.len() > 1, |el| {
                let said = say("linked_media.page_of", &[("n", on.to_string().as_str().into()), ("total", sizes.len().to_string().as_str().into())]);
                el.child(
                    div().absolute().bottom(px(14.)).left_0().right_0().flex().justify_center().child(
                        div()
                            .px(px(12.))
                            .py(px(5.))
                            .rounded_full()
                            .bg(gpui::black().opacity(0.7))
                            .text_color(gpui::white())
                            .text_size(px(12.))
                            .child(said),
                    ),
                )
            })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A PDF of n A5 pages, a black box on each (lower as they go on), written by hand.
    pub(crate) fn pdf(n: usize) -> Vec<u8> {
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut at = Vec::new();
        let mut add = |out: &mut Vec<u8>, body: String| {
            at.push(out.len());
            let n = at.len();
            out.extend(format!("{n} 0 obj\n{body}\nendobj\n").bytes());
        };
        let kids: String = (0..n).map(|i| format!("{} 0 R ", 3 + 2 * i)).collect();
        add(&mut out, "<< /Type /Catalog /Pages 2 0 R >>".into());
        add(&mut out, format!("<< /Type /Pages /Kids [{kids}] /Count {n} >>"));
        for i in 0..n {
            add(&mut out, format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 420 595] /Contents {} 0 R >>", 4 + 2 * i));
            let draw = format!("0 0 0 rg 0 {} 420 100 re f", 495 - 100 * i.min(4));
            add(&mut out, format!("<< /Length {} >>\nstream\n{draw}\nendstream", draw.len()));
        }
        let xref = out.len();
        out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", at.len() + 1).bytes());
        for a in &at {
            out.extend(format!("{a:010} 00000 n \n").bytes());
        }
        out.extend(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", at.len() + 1).bytes());
        out
    }

    #[test]
    fn the_first_page_and_how_many() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.pdf");
        std::fs::write(&path, pdf(3)).unwrap();
        let (page, count) = first(&path, 200).unwrap();
        assert_eq!((page.height(), count), (200, 3));
        // (the box at its top, white under it)
        assert!(page.get_pixel(50, 10).0[0] < 10 && page.get_pixel(50, 150).0[0] > 245);
        std::fs::write(&path, b"not one").unwrap();
        assert!(first(&path, 200).is_err());
    }

    #[test]
    fn pages_are_drawn_as_theyre_asked_for() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.pdf");
        std::fs::write(&path, pdf(2)).unwrap();
        let (ask, mut told) = pages(path);
        let next = |told: &mut futures::channel::mpsc::UnboundedReceiver<Told>| futures::executor::block_on(told.next());
        let Some(Told::Read(Ok(sizes))) = next(&mut told) else { panic!("read") };
        assert_eq!(sizes, [(420., 595.); 2]);
        ask.send((1, 210)).unwrap();
        let Some(Told::Page { n: 1, wide: 210, image: Some(image) }) = next(&mut told) else { panic!("drawn") };
        assert_eq!(image.size(0).width.0, 210);
        drop(ask);
        assert!(next(&mut told).is_none());
        let (laid, all) = PdfView::laid(&sizes, 420.);
        assert_eq!((laid, all), (vec![(12., 595.), (619., 595.)], 1226.));
    }
}
