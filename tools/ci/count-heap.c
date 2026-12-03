/* Darwin benchmark probe. Each process reports one line on standard error. */
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>

static _Atomic uint64_t allocations, resizes, releases;

static void *count_malloc(size_t n) {
    atomic_fetch_add_explicit(&allocations, 1, memory_order_relaxed);
    return malloc(n);
}

static void *count_calloc(size_t n, size_t size) {
    atomic_fetch_add_explicit(&allocations, 1, memory_order_relaxed);
    return calloc(n, size);
}

static void *count_realloc(void *p, size_t n) {
    atomic_fetch_add_explicit(&resizes, 1, memory_order_relaxed);
    return realloc(p, n);
}

static void count_free(void *p) {
    if (p) atomic_fetch_add_explicit(&releases, 1, memory_order_relaxed);
    free(p);
}

#define INTERPOSE(wrapper, original) \
    __attribute__((used, section("__DATA,__interpose"))) \
    static const struct { const void *replacement, *target; } entry_##original = {wrapper, original}

INTERPOSE(count_malloc, malloc);
INTERPOSE(count_calloc, calloc);
INTERPOSE(count_realloc, realloc);
INTERPOSE(count_free, free);

__attribute__((destructor)) static void report(void) {
    char buf[128];
    int n = snprintf(buf, sizeof buf, "heap %llu %llu %llu\n",
                     (unsigned long long)allocations, (unsigned long long)resizes,
                     (unsigned long long)releases);
    (void)write(STDERR_FILENO, buf, n);
}
