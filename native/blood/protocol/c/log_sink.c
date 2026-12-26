/* Process-wide log state. Blood has no process globals and does not let a package keep a shared
 * handle in C, so the open file, its lock, the repeat counts and the bounded trace queue live here.
 * What a line says is decided in log.blood. */
#ifndef _WIN32
#define _POSIX_C_SOURCE 200809L
#endif
#include <errno.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#ifdef _WIN32
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
typedef HANDLE file_t;
typedef SRWLOCK lock_t;
typedef CONDITION_VARIABLE cond_t;
#define NO_FILE INVALID_HANDLE_VALUE
#define LOCK_INIT SRWLOCK_INIT
#define COND_INIT CONDITION_VARIABLE_INIT
static void lock(lock_t *l) { AcquireSRWLockExclusive(l); }
static void unlock(lock_t *l) { ReleaseSRWLockExclusive(l); }
static void cond_wait(cond_t *c, lock_t *l) { SleepConditionVariableSRW(c, l, INFINITE, 0); }
static void cond_wake(cond_t *c) { WakeConditionVariable(c); }
#else
#include <fcntl.h>
#include <pthread.h>
#include <signal.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>
typedef int file_t;
typedef pthread_mutex_t lock_t;
typedef pthread_cond_t cond_t;
#define NO_FILE (-1)
#define LOCK_INIT PTHREAD_MUTEX_INITIALIZER
#define COND_INIT PTHREAD_COND_INITIALIZER
static void lock(lock_t *l) { pthread_mutex_lock(l); }
static void unlock(lock_t *l) { pthread_mutex_unlock(l); }
static void cond_wait(cond_t *c, lock_t *l) { pthread_cond_wait(c, l); }
static void cond_wake(cond_t *c) { pthread_cond_signal(c); }
#endif

/* The Qt shell's rotation limit for native-streamer.log. */
#define MAX_LOG_BYTES (2u * 1024u * 1024u)
#define QUEUE_LINES 64
#define MAX_KEYS 256
#define COPY_CHUNK 65536

static lock_t sink_lock = LOCK_INIT;
static file_t sink_file = NO_FILE;
static char *sink_path;
static uint64_t sink_bytes;

static lock_t keys_lock = LOCK_INIT;
static struct { char *key; uint64_t count; } keys[MAX_KEYS];
static size_t key_count;

struct line { char *text; size_t len; };
static lock_t queue_lock = LOCK_INIT;
static cond_t queue_ready = COND_INIT;
static struct line queue[QUEUE_LINES];
static size_t queue_head, queue_len;
static uint64_t queue_dropped;
static int worker_state; /* 0 not started, 1 running, -1 could not start */

static char *copy_text(const uint8_t *text, size_t len) {
    char *out = malloc(len + 1);
    if (!out) return NULL;
    memcpy(out, text, len);
    out[len] = 0;
    return out;
}

static char *join_text(const char *a, const char *b) {
    size_t n = strlen(a), m = strlen(b);
    char *out = malloc(n + m + 1);
    if (!out) return NULL;
    memcpy(out, a, n);
    memcpy(out + n, b, m + 1);
    return out;
}

#ifdef _WIN32
static wchar_t *wide(const char *path) {
    int n = MultiByteToWideChar(CP_UTF8, 0, path, -1, NULL, 0);
    wchar_t *out = n > 0 ? malloc((size_t)n * sizeof *out) : NULL;
    if (out) MultiByteToWideChar(CP_UTF8, 0, path, -1, out, n);
    return out;
}
static uint64_t last_error(void) { return GetLastError(); }
static file_t open_file(const char *path, bool truncate) {
    wchar_t *w = wide(path);
    if (!w) { SetLastError(ERROR_NOT_ENOUGH_MEMORY); return NO_FILE; }
    /* Truncating the live file needs more than append access. */
    file_t f = CreateFileW(w, truncate ? GENERIC_WRITE : (FILE_GENERIC_WRITE | FILE_WRITE_DATA),
                           FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL,
                           truncate ? CREATE_ALWAYS : OPEN_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    DWORD error = GetLastError();
    free(w);
    SetLastError(error);
    return f;
}
static void close_file(file_t f) { CloseHandle(f); }
static bool file_size(file_t f, uint64_t *out) {
    LARGE_INTEGER n;
    if (!GetFileSizeEx(f, &n)) return false;
    *out = (uint64_t)n.QuadPart;
    return true;
}
static bool path_size(const char *path, uint64_t *out) {
    wchar_t *w = wide(path);
    WIN32_FILE_ATTRIBUTE_DATA data;
    bool ok = w && GetFileAttributesExW(w, GetFileExInfoStandard, &data);
    if (ok) *out = ((uint64_t)data.nFileSizeHigh << 32) | data.nFileSizeLow;
    free(w);
    return ok;
}
static bool write_file(file_t f, const char *data, size_t len) {
    while (len) {
        OVERLAPPED end = {0};
        DWORD wrote = 0;
        end.Offset = end.OffsetHigh = 0xffffffff; /* append */
        if (!WriteFile(f, data, (DWORD)len, &wrote, &end) || !wrote) return false;
        data += wrote;
        len -= wrote;
    }
    return true;
}
static bool empty_file(file_t f) {
    LARGE_INTEGER zero = {0};
    return SetFilePointerEx(f, zero, NULL, FILE_BEGIN) && SetEndOfFile(f);
}
static bool copy_file(const char *from, const char *to) {
    wchar_t *a = wide(from), *b = wide(to);
    bool ok = a && b && CopyFileW(a, b, FALSE);
    free(a);
    free(b);
    return ok;
}
static void move_file(const char *from, const char *to) {
    wchar_t *a = wide(from), *b = wide(to);
    if (a && b) {
        DeleteFileW(b);
        MoveFileExW(a, b, MOVEFILE_REPLACE_EXISTING);
    }
    free(a);
    free(b);
}
static bool make_dir(const char *path) {
    wchar_t *w = wide(path);
    bool ok = w && (CreateDirectoryW(w, NULL) || GetLastError() == ERROR_ALREADY_EXISTS);
    free(w);
    return ok;
}
static bool is_separator(char c) { return c == '/' || c == '\\'; }
uint64_t on_log_unix_ms(void) {
    FILETIME t;
    GetSystemTimeAsFileTime(&t);
    uint64_t ticks = ((uint64_t)t.dwHighDateTime << 32) | t.dwLowDateTime;
    return ticks / 10000 - 11644473600000ull;
}
uint64_t on_log_monotonic_ms(void) { return GetTickCount64(); }
#else
static uint64_t last_error(void) { return (uint64_t)errno; }
static file_t open_file(const char *path, bool truncate) {
    int flags = O_WRONLY | O_CREAT | O_CLOEXEC | (truncate ? O_TRUNC : O_APPEND);
    file_t f;
    do f = open(path, flags, 0666); while (f < 0 && errno == EINTR);
    return f;
}
static void close_file(file_t f) { close(f); }
static bool file_size(file_t f, uint64_t *out) {
    struct stat s;
    if (fstat(f, &s)) return false;
    *out = (uint64_t)s.st_size;
    return true;
}
static bool path_size(const char *path, uint64_t *out) {
    struct stat s;
    if (stat(path, &s)) return false;
    *out = (uint64_t)s.st_size;
    return true;
}
static bool write_file(file_t f, const char *data, size_t len) {
    while (len) {
        ssize_t wrote = write(f, data, len);
        if (wrote < 0 && errno == EINTR) continue;
        if (wrote <= 0) return false;
        data += wrote;
        len -= (size_t)wrote;
    }
    return true;
}
static bool empty_file(file_t f) { return ftruncate(f, 0) == 0; }
static bool copy_file(const char *from, const char *to) {
    int in = open(from, O_RDONLY | O_CLOEXEC);
    if (in < 0) return false;
    file_t out = open_file(to, true);
    char *chunk = out == NO_FILE ? NULL : malloc(COPY_CHUNK);
    bool ok = chunk != NULL;
    while (ok) {
        ssize_t n = read(in, chunk, COPY_CHUNK);
        if (n < 0 && errno == EINTR) continue;
        if (n <= 0) { ok = n == 0; break; }
        ok = write_file(out, chunk, (size_t)n);
    }
    free(chunk);
    if (out != NO_FILE) close_file(out);
    close(in);
    return ok;
}
static void move_file(const char *from, const char *to) {
    unlink(to);
    rename(from, to);
}
static bool make_dir(const char *path) {
    struct stat s;
    return mkdir(path, 0777) == 0 || (stat(path, &s) == 0 && S_ISDIR(s.st_mode));
}
static bool is_separator(char c) { return c == '/'; }
static uint64_t clock_ms(clockid_t id) {
    struct timespec t;
    if (clock_gettime(id, &t)) return 0;
    return (uint64_t)t.tv_sec * 1000 + (uint64_t)t.tv_nsec / 1000000;
}
uint64_t on_log_unix_ms(void) { return clock_ms(CLOCK_REALTIME); }
uint64_t on_log_monotonic_ms(void) { return clock_ms(CLOCK_MONOTONIC); }
#endif

/* Creates every missing folder above the last separator of `path`. */
static bool make_parents(char *path) {
    size_t end = strlen(path);
    while (end && !is_separator(path[end - 1])) end--;
    if (end <= 1) return true;
    for (size_t i = 1; i < end; i++) {
        if (!is_separator(path[i]) || is_separator(path[i - 1])) continue;
#ifdef _WIN32
        if (path[i - 1] == ':') continue;
#endif
        char separator = path[i];
        path[i] = 0;
        /* A folder above may be closed to us and still exist, so only the last one decides. */
        bool ok = make_dir(path);
        path[i] = separator;
        if (!ok && i == end - 1) return false;
    }
    return true;
}

/* 0 when open; otherwise the OS error, with bit 32 set when the folder could not be made. */
uint64_t on_log_open(const uint8_t *text, size_t len) {
    char *path = copy_text(text, len);
    if (!path) return ENOMEM;
    if (!make_parents(path)) {
        uint64_t error = last_error();
        free(path);
        return error | (1ull << 32);
    }
    uint64_t size = 0;
    if (path_size(path, &size) && size > MAX_LOG_BYTES) {
        char *previous = join_text(path, ".previous");
        if (previous) move_file(path, previous);
        free(previous);
    }
    file_t f = open_file(path, false);
    if (f == NO_FILE) {
        uint64_t error = last_error();
        free(path);
        return error ? error : EIO;
    }
    size = 0;
    file_size(f, &size);
    lock(&sink_lock);
    if (sink_file != NO_FILE) close_file(sink_file);
    free(sink_path);
    sink_file = f;
    sink_path = path;
    sink_bytes = size;
    unlock(&sink_lock);
    return 0;
}

/* Copies the open log's path and returns its length, or 0 when there is none. */
size_t on_log_path(uint8_t *out, size_t cap) {
    lock(&sink_lock);
    size_t len = sink_path ? strlen(sink_path) : 0;
    if (len) memcpy(out, sink_path, len < cap ? len : cap);
    unlock(&sink_lock);
    return len;
}

size_t on_log_error_text(uint32_t code, uint8_t *out, size_t cap) {
    char text[512];
#ifdef _WIN32
    wchar_t message[256];
    DWORD n = FormatMessageW(FORMAT_MESSAGE_FROM_SYSTEM | FORMAT_MESSAGE_IGNORE_INSERTS, NULL, code,
                             0, message, 256, NULL);
    while (n && (message[n - 1] == L'\r' || message[n - 1] == L'\n')) n--;
    int len = WideCharToMultiByte(CP_UTF8, 0, message, (int)n, text, (int)sizeof text, NULL, NULL);
#else
    if (strerror_r((int)code, text, sizeof text)) text[0] = 0;
    int len = (int)strlen(text);
#endif
    size_t copied = (size_t)len < cap ? (size_t)len : cap;
    memcpy(out, text, copied);
    return copied;
}

/* `rest` is "LEVEL area message", without a timestamp or a newline. */
static void write_line(const char *rest, size_t len) {
    lock(&sink_lock);
    if (sink_file == NO_FILE) goto out;
    char *line = malloc(len + 32);
    if (!line) goto out;
    size_t at = (size_t)snprintf(line, 32, "%llu ", (unsigned long long)on_log_unix_ms());
    memcpy(line + at, rest, len);
    at += len;
    line[at++] = '\n';
    bool room = sink_bytes + at <= MAX_LOG_BYTES;
    if (!room) {
        /* Copy and empty the file in place: other writers may hold it open on Windows. A log that
         * cannot rotate stops growing. */
        char *previous = join_text(sink_path, ".previous");
        room = previous && copy_file(sink_path, previous) && empty_file(sink_file);
        if (room) sink_bytes = 0;
        free(previous);
    }
    if (room && write_file(sink_file, line, at)) sink_bytes += at;
    free(line);
out:
    unlock(&sink_lock);
}

void on_log_write(const uint8_t *rest, size_t len) { write_line((const char *)rest, len); }

static void drain_queue(void) {
    for (;;) {
        lock(&queue_lock);
        while (!queue_len) cond_wait(&queue_ready, &queue_lock);
        struct line next = queue[queue_head];
        queue_head = (queue_head + 1) % QUEUE_LINES;
        queue_len--;
        unlock(&queue_lock);
        write_line(next.text, next.len);
        free(next.text);
        lock(&queue_lock);
        uint64_t dropped = queue_dropped;
        queue_dropped = 0;
        unlock(&queue_lock);
        if (dropped) {
            char note[80];
            int n = snprintf(note, sizeof note, "WARN diagnostics trace_queue_dropped=%llu",
                             (unsigned long long)dropped);
            write_line(note, (size_t)n);
        }
    }
}

#ifdef _WIN32
static DWORD WINAPI worker(void *unused) {
    (void)unused;
    drain_queue();
    return 0;
}
static bool start_worker(void) {
    HANDLE thread = CreateThread(NULL, 0, worker, NULL, 0, NULL);
    if (!thread) return false;
    typedef HRESULT(WINAPI * describe_t)(HANDLE, PCWSTR);
    describe_t describe =
        (describe_t)(void *)GetProcAddress(GetModuleHandleW(L"kernel32.dll"), "SetThreadDescription");
    if (describe) describe(thread, L"opennow-diagnostics");
    CloseHandle(thread);
    return true;
}
#else
static void *worker(void *unused) {
    (void)unused;
#ifdef __APPLE__
    extern int pthread_setname_np(const char *);
    pthread_setname_np("opennow-diagnostics");
#elif defined(__linux__)
    extern int pthread_setname_np(pthread_t, const char *);
    pthread_setname_np(pthread_self(), "opennow-diagnos"); /* Linux allows 15 characters. */
#endif
    drain_queue();
    return NULL;
}
static bool start_worker(void) {
    pthread_t thread;
    if (pthread_create(&thread, NULL, worker, NULL)) return false;
    pthread_detach(thread);
    return true;
}
#endif

/* Never waits for the disk. A full queue drops the line and counts it. */
void on_log_queue(const uint8_t *rest, size_t len) {
    char *text = copy_text(rest, len);
    lock(&queue_lock);
    if (!worker_state) worker_state = start_worker() ? 1 : -1;
    if (worker_state < 0) {
        free(text);
    } else if (!text || queue_len == QUEUE_LINES) {
        queue_dropped++;
        free(text);
    } else {
        queue[(queue_head + queue_len) % QUEUE_LINES] = (struct line){text, len};
        queue_len++;
        cond_wake(&queue_ready);
    }
    unlock(&queue_lock);
}

#ifdef _WIN32
void on_log_stderr(const uint8_t *text, size_t len) {
    fwrite(text, 1, len, stderr);
    fputc('\n', stderr);
}
#else
static void write_stderr(const char *data, size_t len) {
    while (len > 0) {
        ssize_t wrote = write(STDERR_FILENO, data, len);
        if (wrote < 0 && errno == EINTR) continue;
        if (wrote <= 0) return;
        data += wrote;
        len -= (size_t)wrote;
    }
}

/* The app that loads us may leave SIGPIPE deadly, and losing a log reader must not end it. The signal
 * goes to the writing thread, so it is held there and taken back; one that was already waiting stays. */
void on_log_stderr(const uint8_t *text, size_t len) {
    sigset_t broken, before, waiting;
    sigemptyset(&broken);
    sigaddset(&broken, SIGPIPE);
    sigemptyset(&waiting);
    sigpending(&waiting);
    bool already = sigismember(&waiting, SIGPIPE) == 1;
    if (pthread_sigmask(SIG_BLOCK, &broken, &before) != 0) return;
    char *line = copy_text(text, len);
    if (line) {
        line[len] = '\n';
        write_stderr(line, len + 1);
        free(line);
    }
    sigemptyset(&waiting);
    sigpending(&waiting);
    if (!already && sigismember(&waiting, SIGPIPE) == 1) {
        int taken;
        sigwait(&broken, &taken);
    }
    pthread_sigmask(SIG_SETMASK, &before, NULL);
}
#endif

/* How often `key` has now been seen. Keys are fixed names in the code; past MAX_KEYS a new one
 * reads as a first hit. */
uint64_t on_log_repeat(const uint8_t *key, size_t len) {
    uint64_t count = 1;
    lock(&keys_lock);
    size_t i = 0;
    while (i < key_count && !(strlen(keys[i].key) == len && !memcmp(keys[i].key, key, len))) i++;
    if (i < key_count) {
        count = ++keys[i].count;
    } else if (key_count < MAX_KEYS && (keys[i].key = copy_text(key, len))) {
        keys[i].count = 1;
        key_count++;
    }
    unlock(&keys_lock);
    return count;
}

void on_log_reset(void) {
    lock(&sink_lock);
    if (sink_file != NO_FILE) close_file(sink_file);
    sink_file = NO_FILE;
    free(sink_path);
    sink_path = NULL;
    sink_bytes = 0;
    unlock(&sink_lock);
    lock(&keys_lock);
    while (key_count) free(keys[--key_count].key);
    unlock(&keys_lock);
}
