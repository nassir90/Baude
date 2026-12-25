//! Where a Windows process's threads spend their CPU, sampled (pprof, ownwatch.rs's on Unix, has no Windows).
//!
//! HZ times a second each thread that has used 1/HZ s of CPU since it was last sampled is suspended, its registers and
//! stack copied into buffers made beforehand, and resumed; only then is the copy walked. So nothing's allocated and no
//! lock's taken while a thread's stopped: one stopped holding the heap's or the loader's can't hold this up. One that's
//! waiting by then is left till it's seen at work: its time went on what it did before, not on the wait.

use std::{
    collections::HashMap,
    ffi::c_void,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use windows_sys::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE},
        System::{
            Diagnostics::{
                Debug::{
                    CONTEXT, CONTEXT_FULL_AMD64, GetThreadContext, RtlLookupFunctionEntry, RtlVirtualUnwind, SYMBOL_INFOW, SymFromAddrW,
                    UNW_FLAG_NHANDLER,
                },
                ToolHelp::{CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next},
            },
            LibraryLoader::{GetModuleHandleW, GetProcAddress},
            Memory::{MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_GUARD, PAGE_NOACCESS, VirtualQuery},
            Threading::{
                GetCurrentProcess, GetCurrentProcessId, GetCurrentThreadId, OpenThread, ResumeThread, SuspendThread, THREAD_GET_CONTEXT,
                THREAD_QUERY_INFORMATION, THREAD_SUSPEND_RESUME,
            },
            WindowsProgramming::QueryThreadCycleTime,
        },
    },
    core::{s, w},
};

/// How often the process's threads are listed again (the list is of the whole machine's).
const LIST_EVERY: Duration = Duration::from_secs(1);
/// The most of a stack that's copied: its innermost part.
const STACK_BYTES: usize = 512 * 1024;
/// Room after the copy: a frame that says it ends past it is read here, not in memory that isn't there.
const ROOM_BYTES: usize = 1024 * 1024;
const FRAMES_MAX: usize = 128;

/// A stack (its frames' addresses, the innermost first), and how many samples had it.
pub(crate) type Sample = (Vec<usize>, i64);

/// Where the function that has the code at an address starts, as the image's own unwind table has it (None: it has none
/// there: one that calls nothing and saves nothing).
pub(crate) fn function_start(at: usize) -> Option<usize> {
    let mut image = 0;
    // SAFETY: a look in the loaded images' tables, by address; what it gives stays there with its image.
    unsafe {
        let function = RtlLookupFunctionEntry(at as u64, &mut image, std::ptr::null_mut());
        (!function.is_null()).then(|| image as usize + (*function).BeginAddress as usize)
    }
}

/// The whole name of the function that starts at an address (backtrace cuts one at 256 bytes, and one cut can't be
/// demangled: a third of this code's are longer).
///
/// # Safety
/// Only in backtrace::resolve's callback: it has set dbghelp up by then, and holds its lock.
pub(crate) unsafe fn whole_name(start: usize) -> Option<String> {
    const NAME_MAX: usize = 16 * 1024;
    let mut info = vec![0u64; (size_of::<SYMBOL_INFOW>() + NAME_MAX * size_of::<u16>()).div_ceil(size_of::<u64>())];
    let symbol = info.as_mut_ptr().cast::<SYMBOL_INFOW>();
    // SAFETY: the buffer has the struct and the NAME_MAX characters it's said to have after it; the name's read as far
    // as was written.
    unsafe {
        (*symbol).SizeOfStruct = size_of::<SYMBOL_INFOW>() as u32;
        (*symbol).MaxNameLen = NAME_MAX as u32;
        if SymFromAddrW(GetCurrentProcess(), start as u64, std::ptr::null_mut(), symbol) == 0 {
            return None;
        }
        let name = std::slice::from_raw_parts((&raw const (*symbol).Name).cast::<u16>(), ((*symbol).NameLen as usize).min(NAME_MAX - 1));
        String::from_utf16(name).ok()
    }
}

/// The process sampled from start until it's dropped.
pub(crate) struct Sampler {
    samples: Arc<Mutex<HashMap<Vec<usize>, i64>>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Sampler {
    pub(crate) fn start(hz: i32) -> Option<Self> {
        let period = Duration::from_secs(1) / u32::try_from(hz).ok().filter(|hz| *hz > 0)?;
        let samples = Arc::new(Mutex::new(HashMap::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = std::thread::Builder::new()
            .name("telemetry-sampler".into())
            .spawn({
                let (samples, stop) = (samples.clone(), stop.clone());
                move || sample(period, &samples, &stop)
            })
            .ok()?;
        Some(Self { samples, stop, thread: Some(thread) })
    }

    /// What's been sampled so far.
    pub(crate) fn samples(&self) -> Vec<Sample> {
        let samples = self.samples.lock().unwrap_or_else(PoisonError::into_inner);
        samples.iter().map(|(stack, n)| (stack.clone(), *n)).collect()
    }
}

impl Drop for Sampler {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// A thread of this process's, held open (so its id stays its own).
struct Thread {
    handle: HANDLE,
    /// Its CPU cycles as it was last looked at.
    cycles: u64,
    /// CPU time it has used and not been sampled for.
    due: Duration,
}

impl Thread {
    fn open(id: u32) -> Option<Self> {
        // SAFETY: a plain call; a null handle is checked for.
        let handle = unsafe { OpenThread(THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT | THREAD_QUERY_INFORMATION, 0, id) };
        (!handle.is_null()).then(|| {
            let mut thread = Self { handle, cycles: 0, due: Duration::ZERO };
            thread.cycles = thread.cycles_now();
            thread
        })
    }

    fn cycles_now(&self) -> u64 {
        let mut cycles = 0;
        // SAFETY: the handle's open, cycles is written before it returns.
        if unsafe { QueryThreadCycleTime(self.handle, &mut cycles) } == 0 { self.cycles } else { cycles }
    }
}

impl Drop for Thread {
    fn drop(&mut self) {
        // SAFETY: opened by open, closed once, here.
        unsafe { CloseHandle(self.handle) };
    }
}

fn sample(period: Duration, samples: &Mutex<HashMap<Vec<usize>, i64>>, stop: &AtomicBool) {
    let mut copy = Copy::new();
    let mut threads: HashMap<u32, Thread> = HashMap::new();
    let mut listed: Option<Instant> = None;
    let mut last = (Instant::now(), tsc());
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(period);
        if listed.is_none_or(|at| at.elapsed() >= LIST_EVERY) {
            list(&mut threads);
            listed = Some(Instant::now());
        }
        let now = (Instant::now(), tsc());
        if now.1 <= last.1 {
            last = now; // (the counter began again: the machine slept)
            continue;
        }
        let (passed, ticks) = (now.0 - last.0, now.1 - last.1);
        last = now;
        for thread in threads.values_mut() {
            let cycles = thread.cycles_now();
            let used = cycles.saturating_sub(std::mem::replace(&mut thread.cycles, cycles));
            // (a thread's cycles are the time stamp counter's while it ran: the share of the time that passed)
            thread.due += passed.mul_f64((used as f64 / ticks as f64).min(1.0));
            if used == 0 || thread.due < period {
                continue;
            }
            if copy.take(thread.handle) {
                let hits = thread.due.as_nanos() / period.as_nanos();
                thread.due -= period * u32::try_from(hits).unwrap_or(1);
                let stack = copy.walk();
                if !stack.is_empty() {
                    *samples.lock().unwrap_or_else(PoisonError::into_inner).entry(stack).or_default() += hits as i64;
                }
            }
        }
    }
}

fn tsc() -> u64 {
    // SAFETY: every x86_64 has it.
    unsafe { core::arch::x86_64::_rdtsc() }
}

/// The process's threads as they are now, but for this one: new ones opened, ended ones closed.
fn list(threads: &mut HashMap<u32, Thread>) {
    // SAFETY: plain calls, the entry's size said, the snapshot closed once.
    let ids = unsafe {
        let (process, this) = (GetCurrentProcessId(), GetCurrentThreadId());
        let all = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if all == INVALID_HANDLE_VALUE {
            return;
        }
        let mut entry = THREADENTRY32 { dwSize: size_of::<THREADENTRY32>() as u32, ..Default::default() };
        let mut ids = std::collections::HashSet::new();
        let mut more = Thread32First(all, &mut entry);
        while more != 0 {
            if entry.th32OwnerProcessID == process && entry.th32ThreadID != this {
                ids.insert(entry.th32ThreadID);
            }
            more = Thread32Next(all, &mut entry);
        }
        CloseHandle(all);
        ids
    };
    threads.retain(|id, _| ids.contains(id));
    for id in ids {
        if let std::collections::hash_map::Entry::Vacant(new) = threads.entry(id)
            && let Some(thread) = Thread::open(id)
        {
            new.insert(thread);
        }
    }
}

/// A thread's registers, as GetThreadContext wants them: windows-sys has their size and not their alignment.
#[repr(C, align(16))]
struct Registers(CONTEXT);

/// A thread's registers and stack, copied.
struct Copy {
    registers: Registers,
    /// (u128s: a stack's alignment)
    stack: Vec<u128>,
    /// The bytes of it that are the thread's.
    len: usize,
    /// Where the calls a thread waits in are (0: this Windows has no such one).
    waits: [usize; 9],
}

/// How far into one of ntdll's calls a thread that's in it can be: each is a few instructions, the kernel's entry last.
const CALL_BYTES: usize = 32;

/// ntdll's calls that wait.
fn waits() -> [usize; 9] {
    // SAFETY: ntdll's in every process, for as long as it runs; the names are C strings.
    unsafe {
        let ntdll = GetModuleHandleW(w!("ntdll.dll"));
        [
            s!("NtWaitForSingleObject"),
            s!("NtWaitForMultipleObjects"),
            s!("NtWaitForAlertByThreadId"),
            s!("NtWaitForKeyedEvent"),
            s!("NtWaitForWorkViaWorkerFactory"),
            s!("NtSignalAndWaitForSingleObject"),
            s!("NtRemoveIoCompletion"),
            s!("NtRemoveIoCompletionEx"),
            s!("NtDelayExecution"),
        ]
        .map(|name| GetProcAddress(ntdll, name).map_or(0, |call| call as usize))
    }
}

impl Copy {
    fn new() -> Self {
        Self {
            registers: Registers(CONTEXT::default()),
            stack: vec![0; (STACK_BYTES + ROOM_BYTES) / size_of::<u128>()],
            len: 0,
            waits: waits(),
        }
    }

    /// Whether a thread that's at an address is waiting.
    fn waiting(&self, rip: usize) -> bool {
        self.waits.iter().any(|call| *call != 0 && rip.wrapping_sub(*call) < CALL_BYTES)
    }

    /// A thread's taken, stopped while they are; false if it was waiting, or they can't be. Nothing between
    /// SuspendThread and ResumeThread may allocate, lock or panic.
    fn take(&mut self, thread: HANDLE) -> bool {
        self.registers.0.ContextFlags = CONTEXT_FULL_AMD64;
        let to = self.stack.as_mut_ptr().cast::<u8>();
        let mut region = MEMORY_BASIC_INFORMATION::default();
        let mut from = 0;
        self.len = 0;
        // SAFETY: the thread's stopped once GetThreadContext answers, and its stack is there from its pointer to the
        // end of the region that's in, if that can be read: a stack that's just grown can point into its guard page,
        // and touching that would end the process. No more is copied than the buffer has.
        unsafe {
            if SuspendThread(thread) == u32::MAX {
                return false;
            }
            if GetThreadContext(thread, &mut self.registers.0) != 0 && !self.waiting(self.registers.0.Rip as usize) {
                from = self.registers.0.Rsp as usize & !15;
                if VirtualQuery(from as *const c_void, &mut region, size_of::<MEMORY_BASIC_INFORMATION>()) != 0
                    && region.State == MEM_COMMIT
                    && region.Protect & (PAGE_GUARD | PAGE_NOACCESS) == 0
                {
                    let end = (region.BaseAddress as usize).wrapping_add(region.RegionSize);
                    self.len = end.saturating_sub(from).min(STACK_BYTES);
                    std::ptr::copy_nonoverlapping(from as *const u8, to, self.len);
                }
            }
            ResumeThread(thread);
        }
        if self.len == 0 {
            return false;
        }
        // (what points into the stack points into the copy)
        let (len, base) = (self.len, to as usize);
        let moved = |at: &mut u64| {
            let offset = (*at as usize).wrapping_sub(from);
            if offset < len {
                *at = (base + offset) as u64;
            }
        };
        let r = &mut self.registers.0;
        for register in [
            &mut r.Rsp, &mut r.Rbp, &mut r.Rbx, &mut r.Rsi, &mut r.Rdi, &mut r.R12, &mut r.R13, &mut r.R14, &mut r.R15,
        ] {
            moved(register);
        }
        // SAFETY: the buffer's own words, len of its bytes, and it's aligned for them.
        unsafe { std::slice::from_raw_parts_mut(to.cast::<u64>(), len / 8) }.iter_mut().for_each(moved);
        true
    }

    /// Whether an address is a word of the copy.
    fn has(&self, at: u64) -> bool {
        (at as usize).wrapping_sub(self.stack.as_ptr() as usize) < self.len && at % 8 == 0
    }

    /// The frames' addresses, the innermost first.
    fn walk(&mut self) -> Vec<usize> {
        let mut out = Vec::new();
        while out.len() < FRAMES_MAX && self.registers.0.Rip != 0 && self.has(self.registers.0.Rsp) {
            let r = &self.registers.0;
            let (rip, rsp) = (r.Rip, r.Rsp);
            // (backtrace::resolve looks two bytes before an address, for the call a return address is after; the first
            // is where it was)
            out.push(rip as usize + if out.is_empty() { 2 } else { 0 });
            // (a return address can be the first of what's after a call that doesn't return)
            let at = if out.len() == 1 { rip } else { rip - 1 };
            let mut image = 0;
            // SAFETY: what unwinding a frame needs is in the image, the registers, and the stack copied: it reads what
            // the stack pointer and the frame's own register (looked at first) point at, at most a frame from there.
            unsafe {
                let function = RtlLookupFunctionEntry(at, &mut image, std::ptr::null_mut());
                if function.is_null() {
                    // (only the innermost can be such a one; further out it's code that says nothing of itself, and
                    // what's above it on the stack may be anything)
                    if out.len() > 1 {
                        out.pop();
                        break;
                    }
                    // (a function that calls none and saves nothing: its return address is on top)
                    self.registers.0.Rip = *(rsp as *const u64);
                    self.registers.0.Rsp = rsp + 8;
                } else {
                    let unwind = (image + u64::from((*function).Anonymous.UnwindInfoAddress)) as *const u8;
                    if self.register(*unwind.add(3) & 15).is_some_and(|frame| !self.has(frame & !7)) {
                        break;
                    }
                    let (mut handler, mut establisher) = (std::ptr::null_mut(), 0);
                    RtlVirtualUnwind(
                        UNW_FLAG_NHANDLER,
                        image,
                        rip,
                        function,
                        &mut self.registers.0,
                        &mut handler,
                        &mut establisher,
                        std::ptr::null_mut(),
                    );
                }
            }
            if self.registers.0.Rsp <= rsp {
                break; // (each frame's further out)
            }
        }
        out
    }

    /// A frame's own register by its number in the unwind information (0: it has none).
    fn register(&self, number: u8) -> Option<u64> {
        let r = &self.registers.0;
        Some(match number {
            3 => r.Rbx,
            5 => r.Rbp,
            6 => r.Rsi,
            7 => r.Rdi,
            12 => r.R12,
            13 => r.R13,
            14 => r.R14,
            15 => r.R15,
            _ => return None,
        })
    }
}
