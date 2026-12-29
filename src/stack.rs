use std::cell::Cell;

use corosensei::stack::{DefaultStack, Stack};

use crate::Flow;

// Park suspended Rust frames on demand on the interpreter thread. Only a deeply
// nested shell program pays for another mapping. Each mapping has a guard page.
const SEGMENT_SIZE: usize = 2 * 1024 * 1024;
const MAX_SEGMENTS: usize = 64;
const SWITCH_HEADROOM: usize = 256 * 1024;

#[derive(Clone, Copy)]
struct Budget {
    floor: usize,
    switch_at: usize,
}

impl Budget {
    const UNKNOWN: Self = Self {
        floor: 0,
        switch_at: 0,
    };

    fn for_stack(low: usize, high: usize, limit: usize) -> Self {
        let floor = guarded_floor(low, high, limit);
        Self {
            floor,
            // Also bound native stack consumption when RLIMIT_STACK is unlimited.
            switch_at: floor
                .saturating_add(SWITCH_HEADROOM)
                .max(high.saturating_sub(SEGMENT_SIZE)),
        }
    }
}

pub(crate) fn enter_main() {
    let marker = 0u8;
    MAIN_STACK_ORIGIN.set(std::ptr::from_ref(&marker).addr());
}

thread_local! {
    // Worker threads have independent fixed-size stacks. A fork inherits the
    // current interpreter stack and its cached guard address.
    static MAIN_STACK_ORIGIN: Cell<usize> = const { Cell::new(0) };
    static BUDGET: Cell<Budget> = const { Cell::new(Budget::UNKNOWN) };
    static SEGMENTS: Cell<usize> = const { Cell::new(0) };
    static NATIVE_LIMIT_CHANGED: Cell<bool> = const { Cell::new(false) };
}

fn guarded_floor(low: usize, high: usize, limit: usize) -> usize {
    let usable = high.saturating_sub(low).min(limit);
    high - usable + (usable / 2).min(256 * 1024)
}

#[cold]
fn thread_stack_bounds() -> Option<(usize, usize)> {
    #[cfg(target_os = "macos")]
    let (low, size) = unsafe {
        let thread = libc::pthread_self();
        let size = libc::pthread_get_stacksize_np(thread);
        (
            libc::pthread_get_stackaddr_np(thread)
                .addr()
                .checked_sub(size)?,
            size,
        )
    };
    #[cfg(target_os = "linux")]
    let (low, size) = unsafe {
        let mut attr = std::mem::MaybeUninit::uninit();
        if libc::pthread_getattr_np(libc::pthread_self(), attr.as_mut_ptr()) != 0 {
            return None;
        }
        let mut attr = attr.assume_init();
        let mut low = std::ptr::null_mut();
        let mut size = 0;
        let result = libc::pthread_attr_getstack(&attr, &mut low, &mut size);
        libc::pthread_attr_destroy(&mut attr);
        if result != 0 {
            return None;
        }
        (low.addr(), size)
    };
    (size != 0).then_some((low, low.checked_add(size)?))
}

#[cfg(all(target_os = "linux", target_env = "musl"))]
fn main_stack_bounds() -> Option<(usize, usize)> {
    // musl's pthread_getattr_np reports only the currently mapped main
    // stack. Linux grows this mapping toward the preceding VMA.
    let origin = MAIN_STACK_ORIGIN.get();
    // procfs reports a zero length. Reserve a page for ordinary process
    // maps instead of reading them through a series of tiny buffers.
    use std::io::Read;
    let mut maps = Vec::with_capacity(4096);
    std::fs::File::open("/proc/self/maps")
        .ok()?
        .read_to_end(&mut maps)
        .ok()?;
    let mut previous_end = 0usize;
    for line in maps.split(|&byte| byte == b'\n') {
        let range = std::str::from_utf8(line.split(|&byte| byte == b' ').next()?).ok()?;
        let (low, high) = range.split_once('-')?;
        let low = usize::from_str_radix(low, 16).ok()?;
        let high = usize::from_str_radix(high, 16).ok()?;
        if (low..high).contains(&origin) {
            let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
            let gap = usize::try_from(page).ok()?.saturating_mul(256);
            return Some((previous_end.saturating_add(gap).min(low), high));
        }
        previous_end = high;
    }
    None
}

#[cold]
pub(crate) fn update_stack_budget(soft: libc::rlim_t) {
    if SEGMENTS.get() != 0 {
        NATIVE_LIMIT_CHANGED.set(true);
        return;
    }
    if MAIN_STACK_ORIGIN.get() == 0 {
        return;
    }
    #[cfg(all(target_os = "linux", target_env = "musl"))]
    let bounds = main_stack_bounds().or_else(thread_stack_bounds);
    #[cfg(not(all(target_os = "linux", target_env = "musl")))]
    let bounds = thread_stack_bounds();
    let limit = if soft == libc::RLIM_INFINITY {
        usize::MAX
    } else {
        soft as usize
    };
    set_native_budget(bounds, limit);
}

#[cold]
fn initial_stack_floor() -> usize {
    if MAIN_STACK_ORIGIN.get() == 0 {
        set_native_budget(thread_stack_bounds(), usize::MAX);
    } else {
        let mut limit = std::mem::MaybeUninit::uninit();
        let soft = if unsafe { libc::getrlimit(libc::RLIMIT_STACK, limit.as_mut_ptr()) } == 0 {
            unsafe { limit.assume_init() }.rlim_cur
        } else {
            libc::RLIM_INFINITY
        };
        update_stack_budget(soft);
    }
    BUDGET.get().floor
}

pub(crate) fn stack_budget_exceeded() -> bool {
    let marker = 0u8;
    stack_budget_exceeded_at(std::ptr::from_ref(&marker).addr())
}

pub(crate) fn has_parser_headroom() -> bool {
    let marker = 0u8;
    !stack_budget_exceeded_at(
        std::ptr::from_ref(&marker)
            .addr()
            .saturating_sub(SEGMENT_SIZE),
    )
}

#[inline]
pub(crate) fn stack_budget_exceeded_at(here: usize) -> bool {
    let floor = BUDGET.get().floor;
    here <= if floor == 0 {
        initial_stack_floor()
    } else {
        floor
    }
}

fn set_native_budget(bounds: Option<(usize, usize)>, limit: usize) {
    BUDGET.set(bounds.map_or(
        Budget {
            floor: usize::MAX,
            switch_at: 0,
        },
        |(low, high)| Budget::for_stack(low, high, limit),
    ));
}

// First entry is cheap. The existing recursion guards discover the real stack
// on the first recursive operation, before it calls back into the evaluator.
#[inline]
pub(crate) fn needs_segment() -> bool {
    let marker = 0u8;
    let here = std::ptr::from_ref(&marker).addr();
    let budget = BUDGET.get();
    here <= budget.switch_at && here > budget.floor
}

struct SuspendedStack {
    budget: Budget,
    depth: usize,
}

impl Drop for SuspendedStack {
    fn drop(&mut self) {
        // A successful ulimit on another segment invalidates the suspended
        // native budget. Rediscover it after control returns to that stack.
        let invalid = self.depth == 0 && NATIVE_LIMIT_CHANGED.replace(false);
        BUDGET.set(if invalid {
            Budget::UNKNOWN
        } else {
            self.budget
        });
        SEGMENTS.set(self.depth);
    }
}

#[cold]
#[inline(never)]
pub(crate) fn on_segment(run: impl FnOnce() -> Flow) -> Flow {
    let depth = SEGMENTS.get();
    if depth >= MAX_SEGMENTS {
        diagnostic!("shell evaluation stack budget exhausted");
        return Flow::Unwind(1);
    }
    let stack = match DefaultStack::new(SEGMENT_SIZE) {
        Ok(stack) => stack,
        Err(error) => {
            diagnostic!("cannot allocate shell evaluation stack: {error}");
            return Flow::Unwind(1);
        }
    };
    // limit() includes the guard page. Only SEGMENT_SIZE bytes are writable.
    let high = stack.base().get();
    let budget = Budget::for_stack(high - SEGMENT_SIZE, high, SEGMENT_SIZE);
    corosensei::on_stack(stack, || {
        let _restore = SuspendedStack {
            budget: BUDGET.get(),
            depth,
        };
        BUDGET.set(budget);
        SEGMENTS.set(depth + 1);
        run()
    })
}

#[cfg(test)]
#[test]
fn stack_limit_respects_the_allocation_and_soft_limit() {
    const MIB: usize = 1024 * 1024;
    let reserve = MIB / 4;
    assert_eq!(
        guarded_floor(15 * MIB, 16 * MIB, 8 * MIB),
        15 * MIB + reserve
    );
    assert_eq!(guarded_floor(8 * MIB, 16 * MIB, MIB), 15 * MIB + reserve);
    assert_eq!(
        guarded_floor(2 * MIB, 32 * MIB, 16 * MIB),
        16 * MIB + reserve
    );
}

#[cfg(test)]
#[test]
fn command_and_expansion_check_the_active_stack() {
    use crate::{Session, execute_program, expansion, parser, word};
    let mut session = Session::default();
    let statements = parser::session_source("{ value=ran; } 2>&1", true, &session).unwrap();
    let status_word = word::Word::Expanded(
        vec![
            word::Part::Text("status=".to_owned()),
            word::Part::Parameter {
                name: "?".into(),
                quoted: true,
            },
        ]
        .into(),
    );
    let _guard = crate::ScopedCell::enter(
        &BUDGET,
        Budget {
            floor: usize::MAX,
            switch_at: 0,
        },
    );
    assert_eq!(
        execute_program(&mut session, statements, 0, false),
        Flow::Unwind(1)
    );
    assert!(parser::check_expansion_stack().is_err());
    assert!(session.get("value").is_none());
    let captured = std::cell::Cell::new(None);
    let mut expansion = expansion::Expansion::new(&mut session, 3, &captured);
    assert_eq!(expansion.scalar(status_word).unwrap(), "status=3");
}

#[cfg(test)]
#[test]
fn recursion_guard_uses_the_worker_stack_bounds() {
    std::thread::Builder::new()
        .stack_size(512 * 1024)
        .spawn(|| {
            let marker = 0u8;
            let here = std::ptr::from_ref(&marker).addr();
            let (low, high) = thread_stack_bounds().unwrap();
            let floor = guarded_floor(low, high, usize::MAX);
            // An OS can reuse a larger cached thread stack. Test the actual
            // boundary, including both sides, rather than the requested size.
            assert!(floor > 0 && floor < here);
            assert!(!stack_budget_exceeded());
            assert!(stack_budget_exceeded_at(floor));
            assert!(!stack_budget_exceeded_at(floor + 1));
        })
        .unwrap()
        .join()
        .unwrap();
}

#[cfg(test)]
mod segments {
    use super::*;

    #[test]
    fn segment_bounds_follow_the_active_stack_and_unwind_in_order() {
        assert!(!stack_budget_exceeded());
        let native = BUDGET.get().floor;
        let result = on_segment(|| {
            let outer = BUDGET.get().floor;
            assert_ne!(outer, native);
            assert!(!stack_budget_exceeded());
            let result = on_segment(|| {
                assert_ne!(BUDGET.get().floor, outer);
                assert!(!stack_budget_exceeded());
                Flow::Return(23)
            });
            assert_eq!(BUDGET.get().floor, outer);
            result
        });
        assert_eq!(result, Flow::Return(23));
        assert_eq!(BUDGET.get().floor, native);
        assert_eq!(SEGMENTS.get(), 0);
    }

    #[test]
    fn budget_exhaustion_does_not_enter_the_next_command() {
        let _depth = crate::ScopedCell::enter(&SEGMENTS, MAX_SEGMENTS);
        assert_eq!(on_segment(|| unreachable!()), Flow::Unwind(1));
    }

    #[test]
    fn stack_limit_changes_are_applied_only_on_return_to_native_execution() {
        assert!(!stack_budget_exceeded());
        on_segment(|| {
            let floor = BUDGET.get().floor;
            on_segment(|| {
                update_stack_budget(1024 * 1024);
                Flow::Continue(0)
            });
            assert_eq!(BUDGET.get().floor, floor);
            Flow::Continue(0)
        });
        assert_eq!(BUDGET.get().floor, 0);
        assert!(!stack_budget_exceeded());
    }
}
