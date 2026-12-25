//! The glow round a page's edges while a Bot's tools are at it: drawn over the page by the app, never put in it. A
//! picture of the page (screenshot, zoom, a PDF, the picture behind a dialog, what a watcher's sent) is the page's own,
//! so none of them has it (BaudeInternal#820).

#[cfg(any(target_os = "macos", target_os = "linux"))]
use client_core::glow::glow_frame;
#[cfg(any(target_os = "macos", target_os = "linux", test))]
use client_core::glow::GlowTokens;
use gpui_kit::wry;

#[cfg(any(target_os = "macos", target_os = "linux"))]
const RGB: (f64, f64, f64) = (55. / 255., 155. / 255., 1.);

/// On the Mac: a layer over the web view's own, its fades run by the system.
#[cfg(target_os = "macos")]
#[derive(Default)]
pub struct Activity(());

#[cfg(target_os = "macos")]
impl Activity {
    /// A tool's at the page now: the glow comes up (from how far it's got), holds a while and goes.
    pub fn pulse(&self, view: &wry::WebView) {
        use objc2::{rc::Retained, runtime::AnyObject};
        use objc2_app_kit::NSView;
        use objc2_foundation::{NSArray, NSNumber, NSString};
        use objc2_quartz_core::{CAKeyframeAnimation, CALayer, CAMediaTiming as _, CATransaction};
        use wry::WebViewExtMacOS;

        let page: Retained<NSView> = Retained::into_super(Retained::into_super(view.webview()));
        let Some(over) = page.layer() else { return };
        let name = NSString::from_str(NAME);
        // SAFETY: the main thread's (the web view's own calls are), the layers all the view's.
        let mine = unsafe { over.sublayers() }.and_then(|all| all.iter().find(|l| l.name().is_some_and(|n| *n == *name)));
        let Some(glow) = mine.or_else(|| {
            let glow = layer()?;
            glow.setName(Some(&name));
            over.addSublayer(&glow);
            Some(glow)
        }) else { return };
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        glow.setFrame(over.bounds());
        CATransaction::commit();
        let tokens = GlowTokens::default();
        // SAFETY: as above.
        let from = unsafe { glow.presentationLayer() }.map_or(0., |l: Retained<CALayer>| f64::from(l.opacity()));
        let (values, times, lasts) = fades(&tokens, from);
        let numbers = |all: [f64; 4]| NSArray::from_retained_slice(&all.map(NSNumber::new_f64));
        let run = CAKeyframeAnimation::animationWithKeyPath(Some(&NSString::from_str("opacity")));
        let values = numbers(values);
        // SAFETY: numbers, as opacity's values are.
        unsafe { run.setValues(Some(values.cast_unchecked::<AnyObject>())) };
        run.setKeyTimes(Some(&numbers(times)));
        run.setDuration(lasts);
        // (in place of the one running: one key)
        glow.addAnimation_forKey(&run, Some(&name));
    }
}

#[cfg(target_os = "macos")]
const NAME: &str = "baude-activity";

/// The glow's own layer, unseen till it's run: one small picture, its corners kept and its middle stretched to the
/// page's size, whatever that comes to.
#[cfg(target_os = "macos")]
fn layer() -> Option<objc2::rc::Retained<objc2_quartz_core::CALayer>> {
    use objc2_core_foundation::{CGPoint, CGRect, CGSize};
    use objc2::runtime::ProtocolObject;
    use objc2_foundation::{NSDictionary, NSString};
    use objc2_quartz_core::{CAAction, CAAutoresizingMask, CALayer};
    const SCALE: f64 = 2.;
    let tokens = GlowTokens::default();
    let side = 2 * (tokens.reach * SCALE).ceil() as usize + 2;
    let pixels = image::RgbaImage::from_raw(side as u32, side as u32, glow_frame(&tokens, side, side, RGB, SCALE))?;
    let picture = crate::mac_picture::image(pixels)?;
    let layer = CALayer::new();
    // SAFETY: a CGImage, which a layer's contents may be.
    unsafe { layer.setContents(Some(AsRef::<objc2::runtime::AnyObject>::as_ref(&*picture))) };
    layer.setContentsScale(SCALE);
    let middle = 1. / side as f64;
    layer.setContentsCenter(CGRect { origin: CGPoint { x: 0.5 - middle, y: 0.5 - middle }, size: CGSize { width: 2. * middle, height: 2. * middle } });
    layer.setAutoresizingMask(CAAutoresizingMask::LayerWidthSizable | CAAutoresizingMask::LayerHeightSizable);
    layer.setZPosition(1e6);
    layer.setOpacity(0.);
    // (resized with the page at once, not eased after it, as a layer of no view's is by itself)
    let still = objc2_foundation::NSNull::null();
    let still = ProtocolObject::<dyn CAAction>::from_ref(&*still);
    let sizes = ["bounds", "position"].map(NSString::from_str);
    layer.setActions(Some(&NSDictionary::from_slices(&[&*sizes[0], &*sizes[1]], &[still, still])));
    Some(layer)
}

/// A pulse from a level: its levels, when each is (0 to 1 of it), and how long it lasts, in seconds.
#[cfg(any(target_os = "macos", test))]
fn fades(tokens: &GlowTokens, from: f64) -> ([f64; 4], [f64; 4], f64) {
    let from = from.clamp(0., 1.);
    let lasts = tokens.hold + tokens.fade_out;
    let up = (tokens.fade_in * (1. - from)).min(tokens.hold);
    ([from, 1., 1., 0.], [0., up / lasts, tokens.hold / lasts, 1.], lasts)
}

/// On Linux: painted over the web view's widget once it's drawn itself, a frame at a time while it's there.
#[cfg(target_os = "linux")]
#[derive(Default)]
pub struct Activity(std::rc::Rc<Pulse>);

#[cfg(target_os = "linux")]
#[derive(Default)]
struct Pulse {
    glow: std::cell::RefCell<Option<client_core::glow::Glow>>,
    /// The glow at the widget's size, as last painted.
    picture: std::cell::RefCell<Option<((i32, i32, i32), gtk3::cairo::ImageSurface)>>,
    painting: std::cell::Cell<bool>,
    ticking: std::cell::Cell<bool>,
}

#[cfg(target_os = "linux")]
impl Activity {
    pub fn pulse(&self, view: &wry::WebView) {
        use gtk3::{glib, prelude::*};
        use wry::WebViewExtUnix;
        let web = view.webview();
        self.0.glow.borrow_mut().get_or_insert_with(|| client_core::glow::Glow::new(GlowTokens::default())).on();
        if !self.0.painting.replace(true) {
            let pulse = std::rc::Rc::downgrade(&self.0);
            web.connect_local("draw", true, move |args| {
                if let (Some(pulse), Ok(widget), Ok(cr)) = (pulse.upgrade(), args[0].get::<gtk3::Widget>(), args[1].get::<gtk3::cairo::Context>()) {
                    pulse.paint(&widget, &cr);
                }
                Some(false.to_value())
            });
        }
        if !self.0.ticking.replace(true) {
            let pulse = std::rc::Rc::downgrade(&self.0);
            web.add_tick_callback(move |web, _| {
                let Some(pulse) = pulse.upgrade() else { return glib::ControlFlow::Break };
                let on = pulse.glow.borrow_mut().as_mut().is_some_and(client_core::glow::Glow::tick);
                web.queue_draw();
                if on {
                    return glib::ControlFlow::Continue;
                }
                pulse.ticking.set(false);
                pulse.picture.borrow_mut().take();
                glib::ControlFlow::Break
            });
        }
    }
}

#[cfg(target_os = "linux")]
impl Pulse {
    fn paint(&self, widget: &gtk3::Widget, cr: &gtk3::cairo::Context) {
        use gtk3::prelude::*;
        let level = self.glow.borrow().as_ref().map_or(0., |g| g.level);
        let (w, h, scale) = (widget.allocated_width(), widget.allocated_height(), widget.scale_factor().max(1));
        if level <= 0. || w <= 0 || h <= 0 {
            return;
        }
        let mut kept = self.picture.borrow_mut();
        if kept.as_ref().is_none_or(|(size, _)| *size != (w, h, scale)) {
            let (pw, ph) = (w * scale, h * scale);
            let mut bytes = glow_frame(&GlowTokens::default(), pw as usize, ph as usize, RGB, f64::from(scale));
            // (Cairo's pixels are whole words, blue first here)
            for p in bytes.chunks_exact_mut(4) {
                let word = u32::from_be_bytes([p[3], p[0], p[1], p[2]]);
                p.copy_from_slice(&word.to_ne_bytes());
            }
            let Ok(surface) = gtk3::cairo::ImageSurface::create_for_data(bytes, gtk3::cairo::Format::ARgb32, pw, ph, pw * 4) else { return };
            surface.set_device_scale(f64::from(scale), f64::from(scale));
            *kept = Some(((w, h, scale), surface));
        }
        if let Some((_, surface)) = kept.as_ref()
            && cr.set_source_surface(surface, 0., 0.).is_ok()
        {
            let _ = cr.paint_with_alpha(level);
        }
    }
}

/// Elsewhere (Windows): none yet.
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
#[derive(Default)]
pub struct Activity(());

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
impl Activity {
    pub fn pulse(&self, _: &wry::WebView) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pulse_goes_on_from_where_the_last_one_got_to() {
        let tokens = GlowTokens::default();
        for from in [0., 0.4, 1.] {
            let (levels, times, lasts) = fades(&tokens, from);
            assert_eq!((levels[0], levels[3]), (from, 0.));
            assert!(times.windows(2).all(|t| t[0] <= t[1]), "{times:?}");
            assert!((times[1] * lasts - tokens.fade_in * (1. - from)).abs() < 1e-9);
            assert!((lasts - tokens.hold - tokens.fade_out).abs() < 1e-9);
        }
    }
}
