/* State that lives as long as the process. Blood has no global variables. */
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <windows.h>

enum { SLOTS = 4 };

static SRWLOCK locks[SLOTS] = {SRWLOCK_INIT, SRWLOCK_INIT, SRWLOCK_INIT, SRWLOCK_INIT};
static uint8_t *values[SLOTS];
static uint64_t lengths[SLOTS];
static volatile LONG workers;
static volatile LONG reported;

void on_windows_state_lock(uint32_t slot) { AcquireSRWLockExclusive(&locks[slot]); }
void on_windows_state_unlock(uint32_t slot) { ReleaseSRWLockExclusive(&locks[slot]); }

/* Call load and store with the slot locked. Load returns the full length and copies what fits. */
uint64_t on_windows_state_load(uint32_t slot, uint8_t *out, uint64_t capacity) {
    uint64_t length = lengths[slot];
    if (length && length <= capacity) memcpy(out, values[slot], (size_t)length);
    return length;
}

void on_windows_state_store(uint32_t slot, const uint8_t *value, uint64_t length) {
    uint8_t *copy = length ? malloc((size_t)length) : NULL;
    if (length && !copy) return;
    if (length) memcpy(copy, value, (size_t)length);
    free(values[slot]);
    values[slot] = copy;
    lengths[slot] = length;
}

int32_t on_windows_worker_acquire(int32_t limit) {
    if (InterlockedIncrement(&workers) <= limit) return 1;
    InterlockedDecrement(&workers);
    return 0;
}

void on_windows_worker_release(void) { InterlockedDecrement(&workers); }

int32_t on_windows_report_once(uint32_t bit) {
    return (InterlockedOr(&reported, (LONG)bit) & (LONG)bit) == 0;
}
