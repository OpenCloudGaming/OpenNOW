/* State that lives as long as the process, and threads nobody joins. Blood has neither. */
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <windows.h>

enum { SLOTS = 3 };

static SRWLOCK locks[SLOTS] = {SRWLOCK_INIT, SRWLOCK_INIT, SRWLOCK_INIT};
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

struct job {
    void (*entry)(uint64_t);
    uint64_t context;
};

/* Gives the worker's place back even when Blood traps, because a trap in a DLL returns to here. */
static DWORD WINAPI run_worker(void *address) {
    struct job job = *(struct job *)address;
    free(address);
    job.entry(job.context);
    InterlockedDecrement(&workers);
    return 0;
}

/* Runs `entry(context)` on a new thread. Returns its handle, or 0 with the reason in GetLastError. */
uint64_t on_windows_worker_start(uint64_t entry, uint64_t context) {
    struct job *job = malloc(sizeof *job);
    if (!job) {
        SetLastError(ERROR_NOT_ENOUGH_MEMORY);
        return 0;
    }
    job->entry = (void (*)(uint64_t))(uintptr_t)entry;
    job->context = context;
    HANDLE thread = CreateThread(NULL, 8 << 20, run_worker, job, STACK_SIZE_PARAM_IS_A_RESERVATION, NULL);
    if (!thread) {
        DWORD error = GetLastError();
        free(job);
        SetLastError(error);
    }
    return (uint64_t)(uintptr_t)thread;
}

int32_t on_windows_report_once(uint32_t bit) {
    return (InterlockedOr(&reported, (LONG)bit) & (LONG)bit) == 0;
}
