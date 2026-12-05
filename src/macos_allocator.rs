use std::alloc::{GlobalAlloc, Layout, System};
use std::ptr;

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

unsafe impl GlobalAlloc for Heap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if !mapped(layout) {
            return unsafe { System.alloc(layout) };
        }
        let page = unsafe {
            libc::mmap(
                ptr::null_mut(),
                layout.size(),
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

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if mapped(layout) {
            unsafe { self.alloc(layout) }
        } else {
            unsafe { System.alloc_zeroed(layout) }
        }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if mapped(layout) {
            unsafe { libc::munmap(ptr.cast(), layout.size()) };
        } else {
            unsafe { System.dealloc(ptr, layout) };
        }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        let next_layout = unsafe { Layout::from_size_align_unchecked(size, layout.align()) };
        if !mapped(layout) && !mapped(next_layout) {
            return unsafe { System.realloc(ptr, layout, size) };
        }
        if mapped(layout) && mapped(next_layout) {
            let page = unsafe { libc::vm_page_size };
            let old_end = layout.size().next_multiple_of(page);
            let new_end = size.next_multiple_of(page);
            if old_end == new_end {
                return ptr;
            }
            if new_end < old_end {
                unsafe {
                    libc::munmap(ptr.wrapping_add(new_end).cast(), old_end - new_end);
                }
                return ptr;
            }
            // Fixed without VM_FLAGS_OVERWRITE succeeds only if the adjacent
            // pages are free. Failure leaves both the allocation and its neighbors intact.
            let mut tail = (ptr.addr() + old_end) as u64;
            if unsafe {
                mach_vm_allocate(mach_task_self_, &mut tail, (new_end - old_end) as u64, 0)
            } == 0
            {
                return ptr;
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
