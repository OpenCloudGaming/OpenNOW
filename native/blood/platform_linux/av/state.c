/* What the FFmpeg decoder needs from C, because Blood has no process globals, thread locals or detached
 * threads: the last lines each thread logged, flags for the whole process, and one thread. */
#define _GNU_SOURCE
#include <errno.h>
#include <pthread.h>
#include <sched.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#define LINES 8
#define LINE_BYTES 512

static _Atomic uint64_t functions[2];
static _Atomic uint32_t seen;

static _Thread_local char lines[LINES][LINE_BYTES];
static _Thread_local unsigned first, count;

/* The two FFmpeg functions the log callback calls. FFmpeg gives that callback no context to keep them in. */
void opennow_linux_av_set_log_functions(uint64_t format_line, uint64_t get_level) {
    atomic_store(&functions[0], format_line);
    atomic_store(&functions[1], get_level);
}

uint64_t opennow_linux_av_log_function(uint32_t index) { return atomic_load(&functions[index]); }

/* Keeps the last LINES lines of this thread. */
void opennow_linux_av_log_push(const uint8_t *line, uint64_t bytes) {
    if (bytes >= LINE_BYTES) bytes = LINE_BYTES - 1;
    if (count == LINES) {
        first = (first + 1) % LINES;
        count--;
    }
    char *slot = lines[(first + count++) % LINES];
    memcpy(slot, line, bytes);
    slot[bytes] = 0;
}

/* Moves this thread's lines to `out`, oldest first with " | " between them, and returns the length.
 * `out` needs LINES * (LINE_BYTES + 3) bytes. */
uint64_t opennow_linux_av_log_take(uint8_t *out, uint64_t bytes) {
    uint64_t used = 0;
    for (unsigned i = 0; i < count; i++) {
        const char *line = lines[(first + i) % LINES];
        size_t length = strlen(line), gap = i ? 3 : 0;
        if (used + gap + length > bytes) break;
        memcpy(out + used, " | ", gap);
        memcpy(out + used + gap, line, length);
        used += gap + length;
    }
    first = count = 0;
    return used;
}

/* Sets `bits` for the rest of the process and returns the ones that were set before. */
uint32_t opennow_linux_av_mark(uint32_t bits) { return atomic_fetch_or(&seen, bits); }

int32_t opennow_linux_av_processors(void) {
    cpu_set_t set;
    return sched_getaffinity(0, sizeof set, &set) ? 2 : CPU_COUNT(&set);
}

/* Runs `entry(context)` on a thread nobody joins, which Blood's threads cannot do. Returns 0, or the
 * error when the thread could not start. */
static void *detached(void *job) {
    uint64_t entry = ((uint64_t *)job)[0], context = ((uint64_t *)job)[1];
    free(job);
    ((void (*)(uint64_t))(uintptr_t)entry)(context);
    return NULL;
}

int32_t opennow_linux_av_detach(uint64_t entry, uint64_t context) {
    uint64_t *job = malloc(2 * sizeof *job);
    if (!job) return ENOMEM;
    job[0] = entry;
    job[1] = context;
    pthread_t thread;
    int error = pthread_create(&thread, NULL, detached, job);
    if (error) {
        free(job);
        return error;
    }
    pthread_setname_np(thread, "vulkan-retire");
    pthread_detach(thread);
    return 0;
}
