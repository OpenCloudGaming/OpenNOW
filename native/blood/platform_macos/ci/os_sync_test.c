/* Checks that os_sync.c behaves like the calls it stands in for. Prints which calls it used. */
#include "../os/os_sync.c"
#include <pthread.h>
#include <stdatomic.h>
#include <stdio.h>
#include <unistd.h>

#define CHECK(what) do { if (!(what)) { printf("failed: %s (errno %d)\n", #what, errno); return 1; } } while (0)

static _Atomic uint32_t word;
static _Atomic uint64_t wide;
static _Atomic int woken;

static void *wait_word(void *flags) {
    while (atomic_load(&word) == 0) os_sync_wait_on_address((void *)&word, 0, 4, (uint32_t)(uintptr_t)flags);
    atomic_fetch_add(&woken, 1);
    return NULL;
}

static void *wait_wide(void *flags) {
    while (atomic_load(&wide) == 1ull << 40) os_sync_wait_on_address((void *)&wide, 1ull << 40, 8, (uint32_t)(uintptr_t)flags);
    atomic_fetch_add(&woken, 1);
    return NULL;
}

int main(void) {
    CHECK(os_sync_wait_on_address(NULL, 0, 4, 0) == -1 && errno == EINVAL);
    CHECK(os_sync_wait_on_address((void *)&word, 0, 3, 0) == -1 && errno == EINVAL);
    CHECK(os_sync_wait_on_address_with_timeout((void *)&word, 0, 4, 0, MACH_CLOCK, 0) == -1 && errno == EINVAL);
    CHECK(os_sync_wait_on_address((void *)&word, 7, 4, 0) >= 0);
    CHECK(os_sync_wait_on_address_with_timeout((void *)&word, 0, 4, 0, MACH_CLOCK, 20000000) == -1 && errno == ETIMEDOUT);
    CHECK(os_sync_wake_by_address_any((void *)&word, 4, 0) == -1 && errno == ENOENT);
    CHECK(os_sync_wake_by_address_all((void *)&word, 4, 0) == -1 && errno == ENOENT);
    for (uintptr_t flags = 0; flags <= SHARED; flags++) {
        pthread_t threads[8];
        atomic_store(&word, 0);
        atomic_store(&wide, 1ull << 40);
        atomic_store(&woken, 0);
        for (int i = 0; i < 8; i++) pthread_create(&threads[i], NULL, i < 4 ? wait_word : wait_wide, (void *)flags);
        usleep(50000);
        CHECK(atomic_load(&woken) == 0);
        atomic_store(&word, 1);
        CHECK(os_sync_wake_by_address_any((void *)&word, 4, (uint32_t)flags) >= 0);
        usleep(50000);
        CHECK(atomic_load(&woken) == 1);
        CHECK(os_sync_wake_by_address_all((void *)&word, 4, (uint32_t)flags) >= 0);
        atomic_store(&wide, 2);
        CHECK(os_sync_wake_by_address_all((void *)&wide, 8, (uint32_t)flags) >= 0);
        for (int i = 0; i < 8; i++) pthread_join(threads[i], NULL);
        CHECK(atomic_load(&woken) == 8);
    }
    puts(opennow_os_sync_is_system() ? "os_sync: system calls" : "os_sync: private calls");
    return 0;
}
