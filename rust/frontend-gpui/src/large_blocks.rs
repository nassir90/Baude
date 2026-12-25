//! The desktop apps' allocator on macOS: a large block is asked of the system itself and handed back to it as it's
//! freed. The system's malloc keeps every large block freed for as long as the app runs (malloc_zone_pressure_relief
//! doesn't have it let go of them), so a chat of pictures left, or a page of them read and made small, stayed hundreds
//! of megabytes. Smaller blocks are its malloc's as ever.

use std::alloc::{GlobalAlloc, Layout, System};
use std::ptr::{null_mut, slice_from_raw_parts_mut};

/// The least that's asked of the system itself: a picture's file, its pixels, a chat's page. (Each is whole memory pages:
/// smaller ones would waste more of their last.)
const LARGE: usize = 256 * 1024;

/// The most a memory page starts apart, on any Mac: what's asked for aligned more finely than this always is.
const PAGE: usize = 16 * 1024;

pub struct LargeBlocks;

/// Whether a block's the system's own. (Told from its layout alone, the same as it's made and as it's freed.)
fn large(size: usize, align: usize) -> bool {
    size >= LARGE && align <= 4096
}

/// size in whole pages: how much of the system's memory a block has.
fn pages(size: usize) -> usize {
    size.next_multiple_of(PAGE)
}

fn map(size: usize) -> *mut u8 {
    // (a size this near usize's end can't be had)
    if size > isize::MAX as usize - PAGE {
        return null_mut();
    }
    // SAFETY: a new mapping of its own, at no address asked for, touches no memory there is.
    let at = unsafe {
        libc::mmap(null_mut(), pages(size), libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANON, -1, 0)
    };
    if at == libc::MAP_FAILED { null_mut() } else { at.cast() }
}

/// SAFETY: at is a mapping of map's of len bytes, or whole pages at the end of one, that nothing uses any more.
unsafe fn unmap(at: *mut u8, len: usize) {
    // SAFETY: as the caller promises.
    unsafe { libc::munmap(at.cast(), len) };
}

// SAFETY: a block is made, grown and freed by the same one of the two (large, from the layout it was made with, which
// GlobalAlloc's callers give back with it), and each keeps GlobalAlloc's promises: a mapping is aligned to a page, and
// is no one else's till it's unmapped.
unsafe impl GlobalAlloc for LargeBlocks {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if large(layout.size(), layout.align()) {
            return map(layout.size());
        }
        // SAFETY: the caller's own promises.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        // (a new mapping's zeroes)
        if large(layout.size(), layout.align()) {
            return map(layout.size());
        }
        // SAFETY: the caller's own promises.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, at: *mut u8, layout: Layout) {
        if large(layout.size(), layout.align()) {
            // SAFETY: made by map with this size, and freed by its caller.
            return unsafe { unmap(at, pages(layout.size())) };
        }
        // SAFETY: made by System with this layout.
        unsafe { System.dealloc(at, layout) }
    }

    unsafe fn realloc(&self, at: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let (was, is) = (large(layout.size(), layout.align()), large(size, layout.align()));
        if !was && !is {
            // SAFETY: made by System with this layout; the size is the caller's to promise.
            return unsafe { System.realloc(at, layout, size) };
        }
        if was && is && pages(size) <= pages(layout.size()) {
            // (it fits where it is: the pages past its end handed back)
            let (had, has) = (pages(layout.size()), pages(size));
            if has < had {
                // SAFETY: whole pages at its mapping's end, past the size it has now.
                unsafe { unmap(at.add(has), had - has) };
            }
            return at;
        }
        // SAFETY: the new layout's size is the caller's to promise, its alignment the block's own; the two blocks are
        // apart, and both hold what's copied; the old one is freed as it was made.
        unsafe {
            let to = self.alloc(Layout::from_size_align_unchecked(size, layout.align()));
            if !to.is_null() {
                to.copy_from_nonoverlapping(at, layout.size().min(size));
                self.dealloc(at, layout);
            }
            to
        }
    }
}

/// The app's memory as the system counts it (Activity Monitor's), in bytes. 0: it wouldn't say.
pub fn footprint() -> u64 {
    let mut info = std::mem::MaybeUninit::<libc::rusage_info_v2>::zeroed();
    // SAFETY: proc_pid_rusage fills a rusage_info_v2 for RUSAGE_INFO_V2, and it's plain numbers.
    unsafe {
        libc::proc_pid_rusage(libc::getpid(), libc::RUSAGE_INFO_V2, info.as_mut_ptr().cast());
        info.assume_init().ri_phys_footprint
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(size: usize) -> Layout {
        Layout::from_size_align(size, 1).unwrap()
    }

    #[test]
    fn a_block_keeps_whats_in_it_as_it_grows_and_shrinks() {
        let sizes = [100, LARGE - 1, LARGE, LARGE + 1, 3 * LARGE + 5, 40 * LARGE, 2 * LARGE, LARGE + PAGE, LARGE, 7, 9 * LARGE];
        // SAFETY: one block, each time with the size it was last given, read and written within it.
        unsafe {
            let mut at = LargeBlocks.alloc_zeroed(block(sizes[0]));
            let mut had = sizes[0];
            for (n, size) in sizes.into_iter().enumerate() {
                at = LargeBlocks.realloc(at, block(had), size);
                assert!(!at.is_null());
                let held = &mut *slice_from_raw_parts_mut(at, size);
                if n > 0 {
                    let kept = had.min(size);
                    assert!(held[..kept].iter().enumerate().all(|(i, b)| *b == (i * 31 + n - 1) as u8), "{had} made {size}");
                }
                held.iter_mut().enumerate().for_each(|(i, b)| *b = (i * 31 + n) as u8);
                had = size;
            }
            LargeBlocks.dealloc(at, block(had));
            let zeroed = LargeBlocks.alloc_zeroed(block(2 * LARGE));
            assert!((*slice_from_raw_parts_mut(zeroed, 2 * LARGE)).iter().all(|b| *b == 0));
            LargeBlocks.dealloc(zeroed, block(2 * LARGE));
        }
    }

    #[test]
    fn what_cant_be_had_is_refused() {
        // SAFETY: never written to.
        assert!(unsafe { LargeBlocks.alloc(block(isize::MAX as usize)) }.is_null());
    }

    #[test]
    fn whats_freed_goes_back_to_the_system() {
        const MB: usize = 1 << 20;
        let before = footprint();
        // (far more than the other tests running meanwhile have)
        let made: Vec<Vec<u8>> = (0..20).map(|_| vec![1; 20 * MB]).collect();
        assert!(footprint() > before + 200 * MB as u64);
        drop(made);
        assert!(footprint() < before + 200 * MB as u64, "400 MB freed is still held");
    }
}
