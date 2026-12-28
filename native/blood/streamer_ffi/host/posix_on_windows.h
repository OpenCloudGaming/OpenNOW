/* The few POSIX calls host.c makes, on Windows. */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdlib.h>
#include <time.h>

typedef SRWLOCK pthread_mutex_t;
typedef CONDITION_VARIABLE pthread_cond_t;
typedef HANDLE pthread_t;
#define PTHREAD_MUTEX_INITIALIZER SRWLOCK_INIT
#define PTHREAD_COND_INITIALIZER CONDITION_VARIABLE_INIT
typedef unsigned useconds_t;
#define CLOCK_REALTIME 0
#define CLOCK_MONOTONIC 1

static inline int clock_gettime(int clock, struct timespec *out) {
    if (clock == CLOCK_REALTIME) return timespec_get(out, TIME_UTC) == TIME_UTC ? 0 : -1;
    LARGE_INTEGER ticks, rate;
    QueryPerformanceCounter(&ticks);
    QueryPerformanceFrequency(&rate);
    out->tv_sec = ticks.QuadPart / rate.QuadPart;
    out->tv_nsec = (long)(ticks.QuadPart % rate.QuadPart * 1000000000 / rate.QuadPart);
    return 0;
}

static inline void usleep(unsigned us) { Sleep((us + 999) / 1000); }
static inline int pthread_mutex_init(pthread_mutex_t *lock, void *unused) { (void)unused; InitializeSRWLock(lock); return 0; }
static inline int pthread_cond_init(pthread_cond_t *changed, void *unused) { (void)unused; InitializeConditionVariable(changed); return 0; }
static inline void pthread_mutex_lock(pthread_mutex_t *lock) { AcquireSRWLockExclusive(lock); }
static inline void pthread_mutex_unlock(pthread_mutex_t *lock) { ReleaseSRWLockExclusive(lock); }
static inline void pthread_cond_broadcast(pthread_cond_t *changed) { WakeAllConditionVariable(changed); }

static inline int pthread_cond_timedwait(pthread_cond_t *changed, pthread_mutex_t *lock, const struct timespec *until) {
    struct timespec now;
    clock_gettime(CLOCK_REALTIME, &now);
    long long ms = (until->tv_sec - now.tv_sec) * 1000LL + (until->tv_nsec - now.tv_nsec) / 1000000;
    return SleepConditionVariableSRW(changed, lock, ms > 0 ? (DWORD)ms : 0, 0) ? 0 : 1;
}

struct started { void *(*run)(void *); void *argument; };

static DWORD WINAPI run_started(void *raw) {
    struct started what = *(struct started *)raw;
    free(raw);
    what.run(what.argument);
    return 0;
}

static inline int pthread_create(pthread_t *thread, void *unused, void *(*run)(void *), void *argument) {
    (void)unused;
    struct started *what = malloc(sizeof *what);
    *what = (struct started){run, argument};
    *thread = CreateThread(NULL, 0, run_started, what, 0, NULL);
    return *thread == NULL;
}

static inline void pthread_join(pthread_t thread, void **unused) {
    (void)unused;
    WaitForSingleObject(thread, INFINITE);
    CloseHandle(thread);
}
