/* The os_sync calls Blood's runtime waits and wakes with. macOS 14.4 added them. On a system that has
 * them these forward to it. Below 14.4 they use the private libSystem calls that the C++ library and
 * Rust's older parking code relied on before, which do the same waits. */
#include <dlfcn.h>
#include <errno.h>
#include <stddef.h>
#include <stdint.h>

#define HIDDEN __attribute__((visibility("hidden")))
#define SHARED 1u
#define MACH_CLOCK 32u

extern int __ulock_wait2(uint32_t operation, void *address, uint64_t value, uint64_t timeout_ns, uint64_t value2);
extern int __ulock_wake(uint32_t operation, void *address, uint64_t wake_value);

static int (*system_wait)(void *, uint64_t, size_t, uint32_t);
static int (*system_wait_timeout)(void *, uint64_t, size_t, uint32_t, uint32_t, uint64_t);
static int (*system_wake_any)(void *, size_t, uint32_t);
static int (*system_wake_all)(void *, size_t, uint32_t);

/* Runs before the program can start a thread, so the pointers never change under a caller. */
__attribute__((constructor)) static void find_system_calls(void) {
#ifndef OPENNOW_OS_SYNC_PRIVATE
    void *system = dlopen("/usr/lib/libSystem.B.dylib", RTLD_LAZY | RTLD_NOLOAD);
    if (!system) return;
    void *wait = dlsym(system, "os_sync_wait_on_address");
    void *wait_timeout = dlsym(system, "os_sync_wait_on_address_with_timeout");
    void *wake_any = dlsym(system, "os_sync_wake_by_address_any");
    void *wake_all = dlsym(system, "os_sync_wake_by_address_all");
    if (!wait || !wait_timeout || !wake_any || !wake_all) return;
    system_wait = (int (*)(void *, uint64_t, size_t, uint32_t))wait;
    system_wait_timeout = (int (*)(void *, uint64_t, size_t, uint32_t, uint32_t, uint64_t))wait_timeout;
    system_wake_any = (int (*)(void *, size_t, uint32_t))wake_any;
    system_wake_all = (int (*)(void *, size_t, uint32_t))wake_all;
#endif
}

HIDDEN int opennow_os_sync_is_system(void) { return system_wait != NULL; }

static uint32_t operation(size_t size, uint32_t flags) {
    if (size == 4) return flags & SHARED ? 3 : 1;
    return flags & SHARED ? 6 : 5;
}

static int refuse(void) { errno = EINVAL; return -1; }

static int bad(const void *address, size_t size) { return !address || (size != 4 && size != 8); }

HIDDEN int os_sync_wait_on_address(void *address, uint64_t value, size_t size, uint32_t flags) {
    if (system_wait) return system_wait(address, value, size, flags);
    if (bad(address, size)) return refuse();
    return __ulock_wait2(operation(size, flags), address, value, 0, 0);
}

HIDDEN int os_sync_wait_on_address_with_timeout(void *address, uint64_t value, size_t size, uint32_t flags, uint32_t clock, uint64_t timeout_ns) {
    if (system_wait_timeout) return system_wait_timeout(address, value, size, flags, clock, timeout_ns);
    if (bad(address, size) || clock != MACH_CLOCK || !timeout_ns) return refuse();
    return __ulock_wait2(operation(size, flags), address, value, timeout_ns, 0);
}

HIDDEN int os_sync_wake_by_address_any(void *address, size_t size, uint32_t flags) {
    if (system_wake_any) return system_wake_any(address, size, flags);
    if (bad(address, size)) return refuse();
    return __ulock_wake(operation(size, flags), address, 0);
}

HIDDEN int os_sync_wake_by_address_all(void *address, size_t size, uint32_t flags) {
    if (system_wake_all) return system_wake_all(address, size, flags);
    if (bad(address, size)) return refuse();
    return __ulock_wake(operation(size, flags) | 0x100, address, 0);
}
