//! macOS: the window's thread as it's told by its run loop, and looked at from another thread.

use std::{ffi::c_void, sync::Arc, time::Duration};

use objc2_core_foundation::{CFIndex, CFRunLoop, CFRunLoopActivity, CFRunLoopObserver, CFRunLoopObserverContext, kCFRunLoopCommonModes};

use super::{Beats, Look, Looked};

unsafe extern "C" {
    fn thread_suspend(thread: libc::mach_port_t) -> libc::kern_return_t;
    fn thread_resume(thread: libc::mach_port_t) -> libc::kern_return_t;
    fn thread_get_state(thread: libc::mach_port_t, flavor: i32, state: *mut u32, count: *mut u32) -> libc::kern_return_t;
}

/// A thread's registers: how the system asks for them, and where what's wanted is among them (each 8 bytes).
#[cfg(target_arch = "aarch64")]
mod registers {
    pub const FLAVOR: i32 = 6;
    pub const WORDS: usize = 34;
    pub const FRAME: usize = 29;
    pub const CALLER: Option<usize> = Some(30);
    pub const STACK: usize = 31;
    pub const AT: usize = 32;
}
#[cfg(target_arch = "x86_64")]
mod registers {
    pub const FLAVOR: i32 = 4;
    pub const WORDS: usize = 21;
    pub const FRAME: usize = 6;
    pub const CALLER: Option<usize> = None;
    pub const STACK: usize = 7;
    pub const AT: usize = 16;
}

/// An address without what the processor signs it with.
const ADDRESS: usize = 0x7fff_ffff_ffff;

/// A thread, known by the system's name for it, and where its stack begins (its highest address).
pub(super) struct Window {
    thread: libc::mach_port_t,
    top: usize,
}

impl Window {
    /// The thread that asks.
    pub(super) fn this() -> Self {
        // SAFETY: the running thread's own handle, asked where its stack is.
        unsafe {
            let this = libc::pthread_self();
            Self { thread: libc::pthread_mach_thread_np(this), top: libc::pthread_get_stackaddr_np(this) as usize }
        }
    }

    /// The thread that asks, its run loop telling beats from now on as it takes something up or goes to wait.
    pub(super) fn here(beats: &Arc<Beats>) -> Option<Self> {
        unsafe extern "C-unwind" fn told(_: *mut CFRunLoopObserver, activity: CFRunLoopActivity, beats: *mut c_void) {
            // SAFETY: the Beats given with it below, never let go of.
            let beats = unsafe { &*beats.cast::<Beats>() };
            // (left: with an event, a click or a key, which AppKit gives the window outside of any loop)
            beats.beat(activity.contains(CFRunLoopActivity::BeforeWaiting));
        }
        let mut context = CFRunLoopObserverContext {
            version: 0,
            info: Arc::into_raw(Arc::clone(beats)).cast_mut().cast(),
            retain: None,
            release: None,
            copyDescription: None,
        };
        let activities = CFRunLoopActivity::AfterWaiting | CFRunLoopActivity::BeforeTimers | CFRunLoopActivity::BeforeWaiting | CFRunLoopActivity::Exit;
        // (last of all told: what else is done as it goes to wait, as drawing is, is in it)
        // SAFETY: told keeps to what it's given, and the context's copied.
        let observer = unsafe { CFRunLoopObserver::new(None, activities.0, true, CFIndex::MAX, Some(told), &mut context) }?;
        // SAFETY: a constant of the system's.
        CFRunLoop::current()?.add_observer(Some(&observer), unsafe { kCFRunLoopCommonModes });
        Some(Self::this())
    }

    /// The registers' addresses walked to its stack's top, into at: how many. The thread's stopped meanwhile, and may
    /// hold any lock (the allocator's too): nothing here takes one.
    fn walk(&self, at: &mut [usize]) -> usize {
        let mut state = [0u64; registers::WORDS];
        let mut count = (registers::WORDS * 2) as u32;
        // SAFETY: as many words as it's told there are.
        if unsafe { thread_get_state(self.thread, registers::FLAVOR, state.as_mut_ptr().cast(), &mut count) } != 0 {
            return 0;
        }
        let mut n = 0;
        let mut put = |a: usize| {
            let a = a & ADDRESS;
            let fits = a > 0xfff && n < at.len();
            if fits {
                at[n] = a;
                n += 1;
            }
            fits
        };
        put(state[registers::AT] as usize);
        // (a function that calls none keeps its caller there alone. One that does may leave an address of its own: the
        // same name again. As what was called, not what's next)
        if let Some(r) = registers::CALLER {
            put((state[r] as usize & ADDRESS).saturating_sub(1));
        }
        let (mut frame, low) = (state[registers::FRAME] as usize, state[registers::STACK] as usize);
        while frame >= low && frame % 8 == 0 && frame.checked_add(16).is_some_and(|end| end <= self.top) {
            // SAFETY: two words of its stack between where it is and its top, all there while it's stopped.
            let [next, back] = unsafe { std::ptr::read_volatile(frame as *const [usize; 2]) };
            if !put((back & ADDRESS).saturating_sub(1)) || next <= frame {
                break;
            }
            frame = next;
        }
        n
    }
}

impl Looked for Window {
    fn look(&self, at: &mut [usize]) -> Option<(Look, usize)> {
        // SAFETY: plain numbers, filled in as many as it's told there are.
        let info = unsafe {
            let mut info: libc::thread_basic_info = std::mem::zeroed();
            let mut count = (size_of::<libc::thread_basic_info>() / 4) as u32;
            if libc::thread_info(self.thread, libc::THREAD_BASIC_INFO as u32, (&raw mut info).cast(), &mut count) != 0 {
                return None;
            }
            info
        };
        // SAFETY: a thread of this process, not this one, let go on right after.
        let n = unsafe {
            if thread_suspend(self.thread) != 0 {
                return None;
            }
            let n = self.walk(at);
            thread_resume(self.thread);
            n
        };
        let time = |t: libc::time_value_t| Duration::from_secs(t.seconds as u64) + Duration::from_micros(t.microseconds as u64);
        const RUNNING: i32 = 1;
        Some((Look { worked: time(info.user_time) + time(info.system_time), waits: info.run_state != RUNNING }, n))
    }

    fn name(at: usize) -> Option<String> {
        // SAFETY: a look in the loaded images' tables; the name it gives stays there with its image.
        unsafe {
            let mut info: libc::Dl_info = std::mem::zeroed();
            if libc::dladdr(at as *const c_void, &mut info) == 0 || info.dli_sname.is_null() {
                return None;
            }
            Some(std::ffi::CStr::from_ptr(info.dli_sname).to_string_lossy().into_owned())
        }
    }
}

/// Whether another process with that number is there.
pub(super) fn lives(pid: i32) -> bool {
    pid != std::process::id() as i32 && rustix::process::Pid::from_raw(pid).is_some_and(|pid| rustix::process::test_kill_process(pid).is_ok())
}

/// The thread that asks runs when it's due, on a busy machine too: that's when the window freezes.
pub(super) fn hurried() {
    // SAFETY: about the running thread alone.
    unsafe { libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE, 0) };
}
