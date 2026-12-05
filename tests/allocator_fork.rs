#![cfg(any(target_os = "macos", all(target_os = "linux", target_env = "musl")))]

#[cfg_attr(target_os = "macos", path = "../src/macos_allocator.rs")]
#[cfg_attr(target_os = "linux", path = "../src/allocator.rs")]
mod allocator;

use std::sync::Barrier;
use std::sync::atomic::{AtomicBool, Ordering};

#[test]
fn aligned_buffers_keep_their_bytes_when_resized_across_heaps() {
    use std::alloc::{Layout, alloc_zeroed, dealloc, realloc};

    let small = Layout::from_size_align(64 * 1024, 8192).unwrap();
    let large = Layout::from_size_align(2 * 1024 * 1024, 8192).unwrap();
    let odd = Layout::from_size_align(large.size() + 16389, large.align()).unwrap();
    for (from, to) in [(small, large), (large, odd), (odd, large), (large, small)] {
        unsafe {
            let ptr = alloc_zeroed(from);
            assert!(!ptr.is_null());
            let keep = from.size().min(to.size());
            let prefix = std::slice::from_raw_parts_mut(ptr, keep);
            assert!(prefix.iter().all(|&b| b == 0));
            prefix.fill(0xab);
            let resized = realloc(ptr, from, to.size());
            assert!(!resized.is_null());
            assert_eq!(resized.align_offset(to.align()), 0);
            assert!(
                std::slice::from_raw_parts(resized, keep)
                    .iter()
                    .all(|&b| b == 0xab)
            );
            dealloc(resized, to);
        }
    }
}

#[test]
fn children_can_allocate_while_parent_threads_use_the_heap() {
    let running = AtomicBool::new(true);
    let ready = Barrier::new(5);
    let passed = std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                ready.wait();
                while running.load(Ordering::Relaxed) {
                    for size in [15, 64, 129, 512, 8192] {
                        std::hint::black_box(vec![1u8; std::hint::black_box(size)]);
                    }
                }
            });
        }
        ready.wait();
        let passed = (0..128).all(|_| {
            let pid = unsafe { libc::fork() };
            if pid == 0 {
                // A lock held by a vanished thread must fail this test promptly.
                unsafe { libc::alarm(3) };
                for size in [16, 31, 96, 256, 512] {
                    std::hint::black_box(vec![42u8; std::hint::black_box(size)]);
                }
                let bytes = vec![42u8; std::hint::black_box(32768)];
                unsafe { libc::_exit(i32::from(std::hint::black_box(bytes)[0] != 42)) };
            }
            let mut status = -1;
            pid > 0 && unsafe { libc::waitpid(pid, &mut status, 0) } == pid && status == 0
        });
        running.store(false, Ordering::Relaxed);
        passed
    });
    assert!(passed);
}

#[test]
fn small_blocks_remain_aligned_and_zeroed_across_classes_and_thread_exit() {
    use std::alloc::{Layout, alloc, alloc_zeroed, dealloc, realloc};
    for align in [1, 2, 8, 16, 32, 4096] {
        for size in [15, 16, 17, 31, 32, 47, 65, 96, 127, 193, 385, 512, 513] {
            let layout = Layout::from_size_align(size, align).unwrap();
            let block = std::thread::spawn(move || unsafe {
                let block = alloc(layout);
                assert!(!block.is_null());
                block.write_bytes(0x9d, size);
                block as usize
            })
            .join()
            .unwrap() as *mut u8;
            unsafe {
                dealloc(block, layout);
                let block = alloc_zeroed(layout);
                assert!(!block.is_null());
                assert_eq!(block.align_offset(align), 0);
                assert!(
                    std::slice::from_raw_parts(block, size)
                        .iter()
                        .all(|&b| b == 0)
                );
                block.write_bytes(0x53, size);
                let mut old = layout;
                let mut block = block;
                for next in [size + 1, 513, 256 * 1024, 16] {
                    block = realloc(block, old, next);
                    assert!(!block.is_null());
                    assert_eq!(block.align_offset(align), 0);
                    assert!(
                        std::slice::from_raw_parts(block, old.size().min(next))
                            .iter()
                            .all(|&b| b == 0x53)
                    );
                    block.write_bytes(0x53, next);
                    old = Layout::from_size_align(next, align).unwrap();
                }
                dealloc(block, old);
            }
        }
    }
}

#[cfg(target_os = "macos")]
#[test]
fn scoped_buffers_survive_slot_exhaustion_and_move_to_another_thread() {
    let mut blocks = Vec::new();
    {
        let _outer = allocator::TransientPages::enter(true);
        let _inner = allocator::TransientPages::buffer(96 * 1024);
        for tag in 0..72u8 {
            blocks.push(vec![tag; 96 * 1024]);
        }
    }
    std::thread::spawn(move || {
        for (tag, mut block) in blocks.into_iter().enumerate() {
            let old_len = block.len();
            let new_len = match tag % 3 {
                0 => 128 * 1024,
                1 => allocator::MAPPED_MIN + 1,
                _ => 2048,
            };
            block.resize(new_len, 0xac);
            block.shrink_to_fit();
            let kept = new_len.min(old_len);
            assert!(block[..kept].iter().all(|&b| b == tag as u8));
            assert!(block[kept..].iter().all(|&b| b == 0xac));
        }
    })
    .join()
    .unwrap();
}
