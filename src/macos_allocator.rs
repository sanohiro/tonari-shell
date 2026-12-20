use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::{Cell, UnsafeCell};
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

struct Heap;

#[global_allocator]
static HEAP: Heap = Heap;

unsafe extern "C" {
    static mach_task_self_: libc::mach_port_t;
    fn mach_vm_allocate(
        task: libc::mach_port_t,
        address: &mut u64,
        size: u64,
        flags: i32,
    ) -> libc::kern_return_t;
    fn mach_vm_copy(task: libc::mach_port_t, src: u64, size: u64, dst: u64) -> libc::kern_return_t;
}

// Darwin's large malloc reallocations can keep old pages charged to a shell
// after free. Own large page-aligned mappings so deallocation releases them.
pub(crate) const MAPPED_MIN: usize = 2 * 1024 * 1024;

fn mapped(layout: Layout) -> bool {
    layout.size() >= MAPPED_MIN && layout.align() <= unsafe { libc::vm_page_size }
}

// Darwin keeps every page of a freed 16 KiB to 2 MiB block dirty, even after
// its whole segment is empty. Parsing a large sourced file creates several such
// transient buffers. While that parse runs, map blocks of this range directly
// and record them, so their pages return on free wherever it happens.
const TRANSIENT_MIN: usize = 64 * 1024;
const TRANSIENT_SLOTS: usize = 64;
static TRANSIENT: [AtomicUsize; TRANSIENT_SLOTS] = [const { AtomicUsize::new(0) }; TRANSIENT_SLOTS];
static TRANSIENT_LIVE: AtomicUsize = AtomicUsize::new(0);
thread_local! { static TRANSIENT_SCOPE: Cell<u32> = const { Cell::new(0) }; }

pub(crate) struct TransientPages(bool);

impl TransientPages {
    pub(crate) fn active() -> bool {
        TRANSIENT_SCOPE
            .try_with(|depth| depth.get() != 0)
            .unwrap_or(false)
    }

    pub(crate) fn buffer(bytes: usize) -> Self {
        Self::enter(transient_size(bytes))
    }

    pub(crate) fn enter(active: bool) -> Self {
        if active {
            TRANSIENT_SCOPE.with(|depth| depth.set(depth.get() + 1));
        }
        Self(active)
    }
}

impl Drop for TransientPages {
    fn drop(&mut self) {
        if self.0 {
            TRANSIENT_SCOPE.with(|depth| depth.set(depth.get() - 1));
        }
    }
}

fn transient_size(size: usize) -> bool {
    (TRANSIENT_MIN..MAPPED_MIN).contains(&size)
}

// Keep the thread-local read out of line. Inlined, LLVM hoists Darwin's
// TLV lookup call above the size test, onto every small allocation.
#[cold]
#[inline(never)]
fn transient_scope_active(layout: Layout) -> bool {
    layout.align() <= unsafe { libc::vm_page_size } && TransientPages::active()
}

#[inline(always)]
fn transient_scope(layout: Layout) -> bool {
    transient_size(layout.size()) && transient_scope_active(layout)
}

// Word expansion, parsing and function calls release and immediately request
// the same small blocks. Darwin's malloc and free cost several times a push
// or pop here, and a thread-local lookup is itself a call on this platform.
// One bounded process-wide cache sits behind a try-lock: the interpreter
// thread takes it uncontended, and a thread that loses the race, or a child
// forked while another thread held it, uses malloc directly.
const QUANTUM: usize = 16;
const CLASSES: usize = 512 / QUANTUM;
const DEPTH: usize = 16;

struct Cache {
    busy: AtomicBool,
    used: UnsafeCell<[u8; CLASSES]>,
    blocks: UnsafeCell<[[*mut u8; DEPTH]; CLASSES]>,
}

unsafe impl Sync for Cache {}

static CACHE: Cache = Cache {
    busy: AtomicBool::new(false),
    used: UnsafeCell::new([0; CLASSES]),
    blocks: UnsafeCell::new([[ptr::null_mut(); DEPTH]; CLASSES]),
};

impl Cache {
    #[inline(always)]
    fn take(&self, class: usize) -> *mut u8 {
        if self.busy.swap(true, Ordering::Acquire) {
            return ptr::null_mut();
        }
        let block = unsafe {
            let used = &mut (*self.used.get())[class];
            if *used == 0 {
                ptr::null_mut()
            } else {
                *used -= 1;
                (*self.blocks.get())[class][*used as usize]
            }
        };
        self.busy.store(false, Ordering::Release);
        block
    }

    #[inline(always)]
    fn put(&self, class: usize, block: *mut u8) -> bool {
        if self.busy.swap(true, Ordering::Acquire) {
            return false;
        }
        let kept = unsafe {
            let used = &mut (*self.used.get())[class];
            if *used as usize == DEPTH {
                false
            } else {
                (*self.blocks.get())[class][*used as usize] = block;
                *used += 1;
                true
            }
        };
        self.busy.store(false, Ordering::Release);
        kept
    }
}

// Darwin's malloc rounds these sizes to the same 16-byte steps, so a class
// reserves no more than the request did.
#[inline(always)]
fn class(layout: Layout) -> Option<usize> {
    (layout.size() <= CLASSES * QUANTUM && layout.align() <= QUANTUM)
        .then(|| layout.size().saturating_sub(1) / QUANTUM)
}

// Every block of a class has the class size, whichever thread requested it.
#[inline(always)]
fn rounded(class: usize) -> Layout {
    unsafe { Layout::from_size_align_unchecked((class + 1) * QUANTUM, QUANTUM) }
}

fn transient_slot(addr: usize) -> Option<&'static AtomicUsize> {
    if TRANSIENT_LIVE.load(Ordering::Relaxed) == 0 {
        return None;
    }
    TRANSIENT
        .iter()
        .find(|slot| slot.load(Ordering::Relaxed) == addr)
}

fn map_pages(size: usize) -> *mut u8 {
    let page = unsafe {
        libc::mmap(
            ptr::null_mut(),
            size,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_PRIVATE | libc::MAP_ANON,
            -1,
            0,
        )
    };
    if page == libc::MAP_FAILED {
        ptr::null_mut()
    } else {
        page.cast()
    }
}

// Falls back to malloc when the address space or the record table is exhausted.
fn map_transient(layout: Layout, zeroed: bool) -> *mut u8 {
    let fallback = || unsafe {
        if zeroed {
            System.alloc_zeroed(layout)
        } else {
            System.alloc(layout)
        }
    };
    if TRANSIENT_LIVE.load(Ordering::Relaxed) >= TRANSIENT_SLOTS {
        return fallback();
    }
    let page = map_pages(layout.size());
    if page.is_null() {
        return fallback();
    }
    for slot in &TRANSIENT {
        if slot
            .compare_exchange(0, page.addr(), Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
        {
            TRANSIENT_LIVE.fetch_add(1, Ordering::Relaxed);
            return page;
        }
    }
    unsafe { libc::munmap(page.cast(), layout.size()) };
    fallback()
}

fn forget_transient(slot: &AtomicUsize) {
    slot.store(0, Ordering::Relaxed);
    TRANSIENT_LIVE.fetch_sub(1, Ordering::Relaxed);
}

// Deallocation checks stay in one copy. Allocation keeps its call sites,
// which Darwin's malloc uses to separate allocation types.
unsafe impl GlobalAlloc for Heap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if let Some(i) = class(layout) {
            let block = CACHE.take(i);
            if !block.is_null() {
                return block;
            }
            return unsafe { System.alloc(rounded(i)) };
        }
        if mapped(layout) {
            map_pages(layout.size())
        } else if transient_scope(layout) {
            map_transient(layout, false)
        } else {
            unsafe { System.alloc(layout) }
        }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if let Some(i) = class(layout) {
            let block = CACHE.take(i);
            if !block.is_null() {
                unsafe { block.write_bytes(0, layout.size()) };
                return block;
            }
            return unsafe { System.alloc_zeroed(rounded(i)) };
        }
        if mapped(layout) {
            map_pages(layout.size())
        } else if transient_scope(layout) {
            map_transient(layout, true)
        } else {
            unsafe { System.alloc_zeroed(layout) }
        }
    }

    #[inline(never)]
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if let Some(i) = class(layout) {
            if !CACHE.put(i, ptr) {
                unsafe { System.dealloc(ptr, rounded(i)) };
            }
        } else if mapped(layout) {
            unsafe { libc::munmap(ptr.cast(), layout.size()) };
        } else if transient_size(layout.size())
            && let Some(slot) = transient_slot(ptr.addr())
        {
            forget_transient(slot);
            unsafe { libc::munmap(ptr.cast(), layout.size()) };
        } else {
            unsafe { System.dealloc(ptr, layout) };
        }
    }

    #[inline(never)]
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let next_layout = unsafe { Layout::from_size_align_unchecked(size, layout.align()) };
        match (class(layout), class(next_layout)) {
            (Some(from), Some(to)) if from == to => return ptr,
            (None, None) => {}
            // A cached block must have its class size, so crossing a class
            // boundary in either direction takes a fresh block.
            _ => {
                let next = unsafe { self.alloc(next_layout) };
                if !next.is_null() {
                    unsafe {
                        ptr::copy_nonoverlapping(ptr, next, layout.size().min(size));
                        self.dealloc(ptr, layout);
                    }
                }
                return next;
            }
        }
        let transient = transient_size(layout.size())
            .then(|| transient_slot(ptr.addr()))
            .flatten();
        if !mapped(layout)
            && transient.is_none()
            && !mapped(next_layout)
            && !transient_scope(next_layout)
        {
            return unsafe { System.realloc(ptr, layout, size) };
        }
        if (mapped(layout) || transient.is_some())
            && (mapped(next_layout) || transient.is_some() && transient_size(size))
        {
            // A recorded block that grows past the mapping threshold is then
            // owned by its layout, like any other large mapping.
            let resized = |ptr| {
                if let Some(slot) = transient.filter(|_| mapped(next_layout)) {
                    forget_transient(slot);
                }
                ptr
            };
            let page = unsafe { libc::vm_page_size };
            let old_end = layout.size().next_multiple_of(page);
            let new_end = size.next_multiple_of(page);
            if old_end == new_end {
                return resized(ptr);
            }
            if new_end < old_end {
                unsafe {
                    libc::munmap(ptr.wrapping_add(new_end).cast(), old_end - new_end);
                }
                return resized(ptr);
            }
            // Fixed without VM_FLAGS_OVERWRITE succeeds only if the adjacent
            // pages are free. Failure leaves both the allocation and its neighbors intact.
            let mut tail = (ptr.addr() + old_end) as u64;
            if unsafe {
                mach_vm_allocate(mach_task_self_, &mut tail, (new_end - old_end) as u64, 0)
            } == 0
            {
                return resized(ptr);
            }
        }
        let next = unsafe { self.alloc(next_layout) };
        if !next.is_null() {
            unsafe {
                let count = layout.size().min(size);
                let page = libc::vm_page_size;
                let pages = count & !(page - 1);
                // Whole pages can be copied on write; the unaligned tail still
                // belongs to the source allocation and needs a byte copy.
                let copied = if pages != 0
                    && (ptr.addr() | next.addr()).is_multiple_of(page)
                    && mach_vm_copy(
                        mach_task_self_,
                        ptr.addr() as u64,
                        pages as u64,
                        next.addr() as u64,
                    ) == 0
                {
                    pages
                } else {
                    0
                };
                ptr::copy_nonoverlapping(ptr.add(copied), next.add(copied), count - copied);
                self.dealloc(ptr, layout);
            }
        }
        next
    }
}
