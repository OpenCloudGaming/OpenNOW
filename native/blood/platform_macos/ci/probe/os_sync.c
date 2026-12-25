/* macOS 14.4 added os_sync_*. These are the same waits through the older libSystem calls. */
#include <errno.h>
#include <mach/mach_time.h>
#include <stddef.h>
#include <stdint.h>
extern int __ulock_wait2(uint32_t operation, void *address, uint64_t value, uint64_t timeout_ns, uint64_t value2);
extern int __ulock_wake(uint32_t operation, void *address, uint64_t wake_value);
static uint32_t operation(size_t size, uint32_t flags) {
    if (size == 4) return flags & 1 ? 3 : 1;
    return flags & 1 ? 6 : 5;
}
static int bad(void *address, size_t size) { return !address || (size != 4 && size != 8); }
int os_sync_wait_on_address(void *address, uint64_t value, size_t size, uint32_t flags) {
    if (bad(address, size)) { errno = EINVAL; return -1; }
    return __ulock_wait2(operation(size, flags), address, value, 0, 0);
}
int os_sync_wait_on_address_with_timeout(void *address, uint64_t value, size_t size, uint32_t flags, uint32_t clock, uint64_t timeout_ns) {
    if (bad(address, size) || clock != 32 || !timeout_ns) { errno = EINVAL; return -1; }
    return __ulock_wait2(operation(size, flags), address, value, timeout_ns, 0);
}
int os_sync_wake_by_address_any(void *address, size_t size, uint32_t flags) {
    if (bad(address, size)) { errno = EINVAL; return -1; }
    return __ulock_wake(operation(size, flags), address, 0);
}
int os_sync_wake_by_address_all(void *address, size_t size, uint32_t flags) {
    if (bad(address, size)) { errno = EINVAL; return -1; }
    return __ulock_wake(operation(size, flags) | 0x100, address, 0);
}
