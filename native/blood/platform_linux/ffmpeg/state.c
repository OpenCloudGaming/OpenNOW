/* What the FFmpeg decoder needs from C. FFmpeg's log callback takes a va_list and no context, and
 * Blood has no process globals, so the last lines each thread logged are kept here. */
#define _GNU_SOURCE
#include <errno.h>
#include <pthread.h>
#include <sched.h>
#include <stdarg.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define LINES 8
#define LINE_BYTES 512
#define AV_LOG_VERBOSE 40

typedef void (*log_callback)(void *, int, const char *, va_list);
typedef int (*format_line)(void *, int, const char *, va_list, char *, int, int *);

static _Atomic(format_line) format;
static _Atomic(int (*)(void)) print_level;
static _Atomic uint32_t seen;

static _Thread_local char lines[LINES][LINE_BYTES];
static _Thread_local unsigned first, count;

static void record(void *context, int level, const char *text, va_list arguments) {
    char line[LINE_BYTES] = {0};
    int prefix = 1;
    if (level > AV_LOG_VERBOSE) return;
    if (atomic_load(&format)(context, level, text, arguments, line, LINE_BYTES, &prefix) < 0) return;
    size_t length = strlen(line);
    while (length && strchr(" \t\r\n\v\f", line[length - 1])) line[--length] = 0;
    if (!length) return;
    if (level <= atomic_load(&print_level)()) fprintf(stderr, "%s\n", line);
    if (count == LINES) {
        first = (first + 1) % LINES;
        count--;
    }
    memcpy(lines[(first + count++) % LINES], line, length + 1);
}

void opennow_linux_ffmpeg_log_install(uint64_t set_callback, uint64_t format_line2, uint64_t get_level) {
    atomic_store(&format, (format_line)(uintptr_t)format_line2);
    atomic_store(&print_level, (int (*)(void))(uintptr_t)get_level);
    ((void (*)(log_callback))(uintptr_t)set_callback)(record);
}

/* Moves this thread's lines to `out`, oldest first with " | " between them, and returns the length.
 * `out` needs LINES * (LINE_BYTES + 3) bytes. */
uint64_t opennow_linux_ffmpeg_log_take(uint8_t *out, uint64_t bytes) {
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
uint32_t opennow_linux_ffmpeg_mark(uint32_t bits) { return atomic_fetch_or(&seen, bits); }

int32_t opennow_linux_ffmpeg_processors(void) {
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

int32_t opennow_linux_ffmpeg_detach(uint64_t entry, uint64_t context) {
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
