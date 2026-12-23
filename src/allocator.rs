use std::alloc::{GlobalAlloc, Layout};
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicUsize, Ordering};

const ARENA_SIZE: usize = 2 * 1024 * 1024; // 2 MiB in .bss (demand-paged by kernel)

/// Compile-time opt-in allocation statistics:
/// `OMNIFETCH_ALLOC_STATS=1 cargo +nightly build --release ...`
/// When the env var is absent at compile time this is `false`, the
/// counters below are never touched, and the checks fold away, so a
/// normal release build pays nothing. `main` prints the counters to
/// stderr at exit when enabled.
pub const STATS_ENABLED: bool = match option_env!("OMNIFETCH_ALLOC_STATS") {
    Some(value) => !value.is_empty() && !(value.len() == 1 && value.as_bytes()[0] == b'0'),
    None => false,
};

static STAT_ALLOCS: AtomicUsize = AtomicUsize::new(0);
static STAT_FALLBACKS: AtomicUsize = AtomicUsize::new(0);
static STAT_FALLBACK_BYTES: AtomicUsize = AtomicUsize::new(0);

/// (alloc calls, arena high-water bytes, fallback calls, fallback bytes)
pub fn stats(alloc: &BumpAllocator) -> (usize, usize, usize, usize) {
    (
        STAT_ALLOCS.load(Ordering::Relaxed),
        alloc.offset.load(Ordering::Relaxed).min(ARENA_SIZE),
        STAT_FALLBACKS.load(Ordering::Relaxed),
        STAT_FALLBACK_BYTES.load(Ordering::Relaxed),
    )
}

#[repr(align(64))]
#[allow(dead_code)]
struct Arena([u8; ARENA_SIZE]);

static mut ARENA: Arena = Arena([0; ARENA_SIZE]);

#[repr(align(64))]
pub struct BumpAllocator {
    offset: AtomicUsize,
}

impl BumpAllocator {
    pub const fn new() -> Self {
        Self {
            offset: AtomicUsize::new(0),
        }
    }

    #[inline(always)]
    fn arena_range() -> (usize, usize) {
        let start = core::ptr::addr_of!(ARENA) as usize;
        (start, start + ARENA_SIZE)
    }

    #[inline(always)]
    fn in_arena(ptr: *mut u8) -> bool {
        let addr = ptr as usize;
        let (start, end) = Self::arena_range();
        addr >= start && addr < end
    }
}

#[inline(never)]
unsafe fn fallback_alloc(layout: Layout) -> *mut u8 {
    if STATS_ENABLED {
        STAT_FALLBACKS.fetch_add(1, Ordering::Relaxed);
        STAT_FALLBACK_BYTES.fetch_add(layout.size(), Ordering::Relaxed);
    }
    let align = layout.align();
    let size = layout.size().max(1);
    if align <= 16 {
        unsafe { libc::malloc(size) as *mut u8 }
    } else {
        let mut ptr: *mut libc::c_void = ptr::null_mut();
        if unsafe { libc::posix_memalign(&mut ptr, align, size) } == 0 {
            ptr as *mut u8
        } else {
            ptr::null_mut()
        }
    }
}

unsafe impl GlobalAlloc for BumpAllocator {
    #[inline]
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if STATS_ENABLED {
            STAT_ALLOCS.fetch_add(1, Ordering::Relaxed);
        }
        let size = layout.size();
        if size == 0 {
            return NonNull::<u8>::dangling().as_ptr();
        }
        let align_mask = layout.align().saturating_sub(1);
        let (base, _) = Self::arena_range();
        let Some(reserve) = size.checked_add(align_mask) else {
            return unsafe { fallback_alloc(layout) };
        };
        // Never burn arena space for a request that cannot fit: once the offset
        // passes ARENA_SIZE every later allocation would fall back to malloc.
        if reserve > ARENA_SIZE {
            return unsafe { fallback_alloc(layout) };
        }
        let cur = self.offset.load(Ordering::Relaxed);
        if cur.saturating_add(reserve) > ARENA_SIZE {
            return unsafe { fallback_alloc(layout) };
        }
        let cur = self.offset.fetch_add(reserve, Ordering::Relaxed);
        if cur.saturating_add(reserve) > ARENA_SIZE {
            return unsafe { fallback_alloc(layout) };
        }
        let aligned_abs = (base + cur + align_mask) & !align_mask;
        aligned_abs as *mut u8
    }

    /// Zeroed allocation without a memset on the arena path.
    ///
    /// Invariant that makes this sound (and why there must only ever be
    /// one `BumpAllocator` instance, the global one in `main.rs`: a
    /// second instance would restart the offset at 0 over dirty bytes):
    /// the arena is a zero-initialised
    /// static (`.bss`) and `offset` is strictly monotonic — it only ever
    /// moves forward via `fetch_add`, `dealloc` never returns arena
    /// space for reuse, and `realloc` copies to a fresh region instead
    /// of extending in place. So every byte handed out from the arena is
    /// being handed out for the first time and still holds its initial
    /// zero. The aligned block also lies entirely inside the reserved
    /// `[cur, cur + size + align_mask)` range, padding included.
    /// Fallback (malloc) memory has no such guarantee and is memset
    /// exactly as the default `GlobalAlloc::alloc_zeroed` would.
    #[inline]
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { self.alloc(layout) };
        if !ptr.is_null() && layout.size() > 0 && !Self::in_arena(ptr) {
            unsafe { ptr::write_bytes(ptr, 0, layout.size()) };
        }
        ptr
    }

    #[inline]
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if layout.size() == 0 || Self::in_arena(ptr) {
            return;
        }
        unsafe { libc::free(ptr as *mut libc::c_void) };
    }

    #[inline]
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if Self::in_arena(ptr) {
            if new_size <= layout.size() {
                return ptr;
            }
            let new_layout = match Layout::from_size_align(new_size, layout.align()) {
                Ok(l) => l,
                Err(_) => return ptr::null_mut(),
            };
            let new_ptr = unsafe { self.alloc(new_layout) };
            if !new_ptr.is_null() {
                unsafe { ptr::copy_nonoverlapping(ptr, new_ptr, layout.size()) };
            }
            return new_ptr;
        }
        if layout.align() <= 16 {
            unsafe { libc::realloc(ptr as *mut libc::c_void, new_size.max(1)) as *mut u8 }
        } else {
            let new_layout = match Layout::from_size_align(new_size, layout.align()) {
                Ok(l) => l,
                Err(_) => return ptr::null_mut(),
            };
            let new_ptr = unsafe { self.alloc(new_layout) };
            if !new_ptr.is_null() {
                unsafe {
                    ptr::copy_nonoverlapping(ptr, new_ptr, layout.size().min(new_size));
                    self.dealloc(ptr, layout);
                }
            }
            new_ptr
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alloc_zeroed_arena_and_fallback_are_zeroed() {
        // Must be the one global instance: a fresh instance would
        // restart the offset over already-used arena bytes.
        let alloc = &crate::GLOBAL_ALLOC;
        // Arena path: small, over-aligned.
        let layout = Layout::from_size_align(257, 64).unwrap();
        let ptr = unsafe { alloc.alloc_zeroed(layout) };
        assert!(!ptr.is_null());
        assert_eq!(ptr as usize % 64, 0);
        assert!(
            unsafe { std::slice::from_raw_parts(ptr, 257) }
                .iter()
                .all(|&b| b == 0)
        );
        // The arena is shared by the whole test process and never
        // reused, so other tests may have exhausted it first; only
        // assert arena placement/monotonicity when we got arena
        // memory. (Monotonic offset is what keeps alloc_zeroed sound.)
        if BumpAllocator::in_arena(ptr) {
            let ptr2 = unsafe { alloc.alloc_zeroed(layout) };
            assert_ne!(ptr, ptr2);
            unsafe { alloc.dealloc(ptr2, layout) };
        }
        unsafe { alloc.dealloc(ptr, layout) };

        // Fallback path: larger than the whole arena, malloc-backed,
        // still zeroed.
        let big = Layout::from_size_align(ARENA_SIZE + 4096, 16).unwrap();
        let ptr = unsafe { alloc.alloc_zeroed(big) };
        assert!(!ptr.is_null());
        assert!(!BumpAllocator::in_arena(ptr));
        assert!(
            unsafe { std::slice::from_raw_parts(ptr, ARENA_SIZE + 4096) }
                .iter()
                .all(|&b| b == 0)
        );
        unsafe { alloc.dealloc(ptr, big) };
    }
}
