//! The glow over a page on Windows (activity.rs). WebView2's page is a window of its own, over all the app draws, and a
//! see-through window inside another needs a manifest Baude hasn't got: so a borderless window of the page's size, owned
//! by the app's, lies over it while the glow's up. It takes no clicks and no keys, and is in no list of windows.

use super::RGB;
use client_core::glow::{Glow, GlowTokens, glow_frame};
use gpui_kit::wry::{self, WebViewExtWindows};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::{Rc, Weak},
};
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT, SIZE},
    Graphics::Gdi::{
        AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
        DeleteDC, DeleteObject, HBITMAP, HDC, SelectObject,
    },
    UI::{
        HiDpi::GetDpiForWindow,
        WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, GA_ROOT, GW_HWNDPREV, GetAncestor, GetWindow, GetWindowRect, HWND_TOP, IsIconic, IsWindow,
            IsWindowVisible, KillTimer, SW_HIDE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetTimer, SetWindowPos, ShowWindow,
            SWP_NOZORDER, ULW_ALPHA, UpdateLayeredWindow, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
        },
    },
};

/// A frame every so often, while it's up.
const FRAME_MS: u32 = 16;

thread_local! {
    /// The glows up now, by their windows: the timer's told only the window.
    static UP: RefCell<HashMap<isize, Weak<Pulse>>> = RefCell::default();
}

#[derive(Default)]
pub struct Activity(Rc<Pulse>);

#[derive(Default)]
struct Pulse {
    glow: RefCell<Option<Glow>>,
    /// The page's own window, and the glow's over it (none yet, or gone with the window that owned it).
    page: Cell<isize>,
    over: Cell<isize>,
    picture: RefCell<Option<Picture>>,
}

impl Activity {
    pub fn pulse(&self, view: &wry::WebView) {
        let mut page = Default::default();
        // SAFETY: the view's own controller, on its thread.
        if unsafe { view.controller().ParentWindow(&mut page) }.is_err() {
            return;
        }
        let page = page.0 as HWND;
        let pulse = &self.0;
        pulse.page.set(page as isize);
        pulse.glow.borrow_mut().get_or_insert_with(|| Glow::new(GlowTokens::default())).on();
        // SAFETY: plain calls on windows of this thread, asked whether they're still there first.
        unsafe {
            if IsWindow(pulse.over.get() as HWND) == 0 {
                let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
                let how = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
                let none = std::ptr::null_mut();
                let over = CreateWindowExW(how, class.as_ptr(), std::ptr::null(), WS_POPUP, 0, 0, 0, 0, GetAncestor(page, GA_ROOT), none, none, none);
                if over.is_null() {
                    return;
                }
                pulse.over.set(over as isize);
            }
            UP.with_borrow_mut(|up| up.insert(pulse.over.get(), Rc::downgrade(pulse)));
            SetTimer(pulse.over.get() as HWND, 1, FRAME_MS, Some(frame));
        }
        pulse.draw();
    }
}

unsafe extern "system" fn frame(over: HWND, _: u32, _: usize, _: u32) {
    let pulse = UP.with_borrow(|up| up.get(&(over as isize)).and_then(Weak::upgrade));
    if !pulse.is_some_and(|p| p.draw()) {
        // SAFETY: this thread's window, whose timer it is.
        unsafe {
            KillTimer(over, 1);
            ShowWindow(over, SW_HIDE);
        }
        UP.with_borrow_mut(|up| up.remove(&(over as isize)));
    }
}

impl Pulse {
    /// The glow as it is now, over the page wherever that is. False once it's gone.
    fn draw(&self) -> bool {
        let (page, over) = (self.page.get() as HWND, self.over.get() as HWND);
        let level = {
            let mut glow = self.glow.borrow_mut();
            let Some(glow) = glow.as_mut() else { return false };
            if !glow.tick() {
                self.picture.borrow_mut().take();
                return false;
            }
            glow.level
        };
        let mut at = RECT::default();
        // SAFETY: plain calls on windows of this thread; the picture's device context lives as long as it.
        unsafe {
            let app = GetAncestor(page, GA_ROOT);
            // (the page out of sight, under a menu or in a tab behind: the glow with it, till it's back or over)
            if IsWindowVisible(page) == 0 || IsIconic(app) != 0 || GetWindowRect(page, &mut at) == 0 {
                ShowWindow(over, SW_HIDE);
                return true;
            }
            let (w, h) = (at.right - at.left, at.bottom - at.top);
            let scale = f64::from(GetDpiForWindow(page).max(96)) / 96.;
            let mut kept = self.picture.borrow_mut();
            if kept.as_ref().is_none_or(|p| (p.w, p.h) != (w, h)) {
                *kept = Picture::new(w, h, scale);
            }
            let Some(picture) = kept.as_ref() else { return true };
            let (to, from, size) = (POINT { x: at.left, y: at.top }, POINT { x: 0, y: 0 }, SIZE { cx: w, cy: h });
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: (level.clamp(0., 1.) * 255.).round() as u8,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            UpdateLayeredWindow(over, std::ptr::null_mut(), &to, &size, picture.dc, &from, 0, &blend, ULW_ALPHA);
            // (just over the app's window, under whatever covers that)
            let before = GetWindow(app, GW_HWNDPREV);
            if before != over {
                let after = if before.is_null() { HWND_TOP } else { before };
                SetWindowPos(over, after, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
            SetWindowPos(over, std::ptr::null_mut(), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOZORDER);
        }
        true
    }
}

impl Drop for Pulse {
    fn drop(&mut self) {
        let over = self.over.get();
        // SAFETY: made on this thread by pulse; gone already if the window that owned it is.
        unsafe {
            if IsWindow(over as HWND) != 0 {
                DestroyWindow(over as HWND);
            }
        }
        let _ = UP.try_with(|up| up.try_borrow_mut().map(|mut up| up.remove(&over)));
    }
}

/// The glow at the page's size, in the form Windows takes it.
struct Picture {
    w: i32,
    h: i32,
    dc: HDC,
    bitmap: HBITMAP,
}

impl Picture {
    fn new(w: i32, h: i32, scale: f64) -> Option<Self> {
        if w <= 0 || h <= 0 {
            return None;
        }
        // (top row first)
        let header = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        };
        let info = BITMAPINFO { bmiHeader: header, ..Default::default() };
        let mut to = std::ptr::null_mut();
        // SAFETY: Windows gives w × h pixels of four bytes at to, written before anything reads them.
        unsafe {
            let dc = CreateCompatibleDC(std::ptr::null_mut());
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut to, std::ptr::null_mut(), 0);
            if bitmap.is_null() || to.is_null() {
                DeleteDC(dc);
                return None;
            }
            let mut bytes = glow_frame(&GlowTokens::default(), w as usize, h as usize, RGB, scale);
            // (blue first)
            for p in bytes.chunks_exact_mut(4) {
                p.swap(0, 2);
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), to.cast::<u8>(), bytes.len());
            SelectObject(dc, bitmap);
            Some(Self { w, h, dc, bitmap })
        }
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        // SAFETY: both made in new; the bitmap's let go of with the context it was picked into.
        unsafe {
            DeleteDC(self.dc);
            DeleteObject(self.bitmap);
        }
    }
}
