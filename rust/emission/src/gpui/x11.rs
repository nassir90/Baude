//! GPUI's X11 window as the parent wry sets a page into (WebKitGTK in an X11 child of it). GPUI 0.2 doesn't give out
//! its X11 window's handle (X11Window::window_handle is unimplemented there), so the window's found as the X server
//! has it: the top-level window of this process (_NET_WM_PID) whose WM_CLASS is the app's id, as GPUI sets them.

use std::{
    ffi::{CStr, c_ulong},
    os::raw::{c_int, c_uchar, c_uint},
    ptr,
};

use raw_window_handle as rwh;
use x11_dl::xlib::{self, Xlib};

pub struct Parent(c_ulong);

impl rwh::HasWindowHandle for Parent {
    fn window_handle(&self) -> Result<rwh::WindowHandle<'_>, rwh::HandleError> {
        let handle = rwh::XlibWindowHandle::new(self.0);
        Ok(unsafe { rwh::WindowHandle::borrow_raw(handle.into()) })
    }
}

/// This process's window whose WM_CLASS is app_id, if the X server has one.
pub fn own_window(app_id: &str) -> Option<Parent> {
    let xlib = Xlib::open().ok()?;
    unsafe {
        let display = (xlib.XOpenDisplay)(ptr::null());
        if display.is_null() {
            return None;
        }
        let root = (xlib.XDefaultRootWindow)(display);
        let pid_atom = (xlib.XInternAtom)(display, c"_NET_WM_PID".as_ptr(), xlib::True);
        // (top-level, or one down where a window manager has framed it)
        let found = children(&xlib, display, root).into_iter().find_map(|w| {
            std::iter::once(w)
                .chain(children(&xlib, display, w))
                .find(|&c| ours(&xlib, display, c, pid_atom, app_id))
        });
        (xlib.XCloseDisplay)(display);
        found.map(Parent)
    }
}

unsafe fn children(xlib: &Xlib, display: *mut xlib::Display, window: c_ulong) -> Vec<c_ulong> {
    let (mut root, mut parent, mut list, mut n): (c_ulong, c_ulong, *mut c_ulong, c_uint) =
        (0, 0, ptr::null_mut(), 0);
    unsafe {
        if (xlib.XQueryTree)(display, window, &mut root, &mut parent, &mut list, &mut n) == 0
            || list.is_null()
        {
            return Vec::new();
        }
        let got = std::slice::from_raw_parts(list, n as usize).to_vec();
        (xlib.XFree)(list.cast());
        got
    }
}

unsafe fn ours(
    xlib: &Xlib,
    display: *mut xlib::Display,
    window: c_ulong,
    pid_atom: c_ulong,
    app_id: &str,
) -> bool {
    unsafe {
        let mut hint = xlib::XClassHint {
            res_name: ptr::null_mut(),
            res_class: ptr::null_mut(),
        };
        if (xlib.XGetClassHint)(display, window, &mut hint) == 0 {
            return false;
        }
        let class = (!hint.res_class.is_null()).then(|| {
            CStr::from_ptr(hint.res_class)
                .to_string_lossy()
                .into_owned()
        });
        for p in [hint.res_name, hint.res_class] {
            if !p.is_null() {
                (xlib.XFree)(p.cast());
            }
        }
        if class.as_deref() != Some(app_id) {
            return false;
        }
        let (mut kind, mut format, mut n, mut after, mut data): (
            c_ulong,
            c_int,
            c_ulong,
            c_ulong,
            *mut c_uchar,
        ) = (0, 0, 0, 0, ptr::null_mut());
        let read = (xlib.XGetWindowProperty)(
            display,
            window,
            pid_atom,
            0,
            1,
            xlib::False,
            xlib::XA_CARDINAL,
            &mut kind,
            &mut format,
            &mut n,
            &mut after,
            &mut data,
        );
        if read != 0 || data.is_null() {
            return false;
        }
        // (a 32-bit property comes back as longs)
        let pid = if format == 32 && n == 1 {
            *(data as *const c_ulong) as u32
        } else {
            0
        };
        (xlib.XFree)(data.cast());
        pid == std::process::id()
    }
}
