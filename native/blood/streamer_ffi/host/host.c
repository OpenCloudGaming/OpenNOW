/* A shell that is not Qt. It uses the streamer library through its public header only, so the same program runs
 * against the Rust and the Blood library, and must print the same. Timings go to stderr. `host trap` needs the
 * library run.sh builds with deliberate faults in it. */
#include "opennow_streamer_ffi.h"
#include <signal.h>
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#ifdef _WIN32
#include "posix_on_windows.h"
#define CLIP "C:/opennow-host-clip.mkv"
#else
#define CLIP "/tmp/opennow-host-clip.mkv"
#include <pthread.h>
#include <unistd.h>
#endif

#define ROOM 64
struct shell {
    pthread_mutex_t lock;
    pthread_cond_t changed;
    char *heard[ROOM];
    int count;
    atomic_long calls;
    atomic_int slow_us;
};

static double now(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (double)t.tv_sec + (double)t.tv_nsec * 1e-9;
}

static void hear(const uint8_t *bytes, size_t length, void *user_data) {
    struct shell *s = user_data;
    atomic_fetch_add(&s->calls, 1);
    if (s->slow_us) usleep((useconds_t)s->slow_us);
    pthread_mutex_lock(&s->lock);
    if (s->count < ROOM) {
        char *text = malloc(length + 1);
        memcpy(text, bytes, length);
        text[length] = 0;
        s->heard[s->count++] = text;
        pthread_cond_broadcast(&s->changed);
    }
    pthread_mutex_unlock(&s->lock);
}

static void forget(struct shell *s) {
    pthread_mutex_lock(&s->lock);
    for (int i = 0; i < s->count; i++) free(s->heard[i]);
    s->count = 0;
    pthread_mutex_unlock(&s->lock);
}

/* Prints the answer that has `id` in it, without the lists that depend on the machine. */
static int answer(struct shell *s, const char *id) {
    struct timespec until;
    clock_gettime(CLOCK_REALTIME, &until);
    until.tv_sec += 5;
    char key[80];
    snprintf(key, sizeof key, "\"id\":\"%s\"", id);
    pthread_mutex_lock(&s->lock);
    int found = -1, waited = 0;
    while (found < 0 && waited == 0) {
        for (int i = 0; i < s->count; i++) if (strstr(s->heard[i], key)) found = i;
        if (found < 0) waited = pthread_cond_timedwait(&s->changed, &s->lock, &until);
    }
    if (found < 0) printf("  no answer to %s\n", id);
    else if (strstr(s->heard[found], "\"capabilities\"")) printf("  %s is ready\n", id);
    else printf("  %s\n", s->heard[found]);
    pthread_mutex_unlock(&s->lock);
    return found >= 0;
}

static OpenNowStreamerConfig config(struct shell *s) {
    OpenNowStreamerConfig c = {0};
    c.abi_version = OPENNOW_STREAMER_FFI_ABI_VERSION;
    c.struct_size = sizeof c;
    c.command_queue_capacity = c.response_queue_capacity = c.event_queue_capacity = 64;
    c.max_command_bytes = 4096;
    c.response_callback = hear;
    c.user_data = s;
    return c;
}

static int send_text(OpenNowStreamer *h, const char *text) { return opennow_streamer_send(h, (const uint8_t *)text, strlen(text)); }

static OpenNowStreamer *make(struct shell *s) {
    OpenNowStreamerConfig c = config(s);
    OpenNowStreamer *h = NULL;
    int status = opennow_streamer_create(&c, &h);
    if (status != 0 || h == NULL) {
        printf("create failed: %d\n", status);
        exit(1);
    }
    return h;
}

static void layouts(OpenNowStreamer *h, struct shell *s) {
    puts("every struct is as large as the header says");
    OpenNowStreamerConfig c = config(s);
    OpenNowStreamer *other = (OpenNowStreamer *)1;
    c.struct_size = sizeof c - 1;
    printf("  config %d", opennow_streamer_create(&c, &other));
    printf(" cleared %d\n", other == NULL);
#define SIZED(name, type, set, call) do { \
        type v; memset(&v, 0, sizeof v); v.version = 1; v.struct_size = sizeof v; set; \
        int whole = call; v.struct_size = sizeof v - 1; int cut = call; v.struct_size = sizeof v; v.version = 9; \
        printf("  %s %d %d %d\n", name, whole, cut, call); \
    } while (0)
    SIZED("presentation config", OpenNowStreamerPresentationConfig, (void)0, opennow_streamer_get_presentation_config(h, &v));
    SIZED("presentation sample", OpenNowStreamerPresentationSample, (void)0, opennow_streamer_submit_presentation_sample(h, &v));
    SIZED("graphics context", OpenNowStreamerGraphicsContext, v.version = 3, opennow_streamer_set_graphics_context(h, &v));
    SIZED("sony snapshot", OpenNowSonySnapshot, v.incarnation = 4, opennow_streamer_submit_sony_snapshot(h, &v));
    SIZED("hid interface", OpenNowGenericHidInterface, (v.incarnation = 4, v.vendor = 0x044f, v.product = 0x0402), opennow_streamer_replace_generic_hid_inventory(h, &v, 1));
    SIZED("hid report", OpenNowGenericHidReport, v.incarnation = 4, opennow_streamer_submit_generic_hid_report(h, &v));
    SIZED("hid output", OpenNowGenericHidOutput, (void)0, opennow_streamer_take_generic_hid_output(h, &v));
    SIZED("hid admissions", OpenNowGenericHidAdmissions, (void)0, opennow_streamer_get_generic_hid_admissions(h, &v));
    OpenNowGenericHidAdmissions a = {.version = 1, .struct_size = sizeof a};
    int status = opennow_streamer_get_generic_hid_admissions(h, &a);
    printf("  one device: %d count %zu incarnation %llu\n", status, a.count, (unsigned long long)a.devices[0].incarnation);
    OpenNowSdlDeviceClaim claims[2] = {{.slot = 0, .incarnation = 5, .vendor = 0x054c, .product = 0x05c4}, {.slot = 1, .incarnation = 6, .vendor = 0x054c, .product = 0x0ce6}};
    printf("  claims %d", opennow_streamer_replace_sdl_device_claims(h, claims, 2));
    claims[1].slot = 0;
    printf(" doubled %d\n", opennow_streamer_replace_sdl_device_claims(h, claims, 2));
    struct { OpenNowStreamerFrameInfo info; uint64_t guard; } framed;
    memset(&framed, 0x5a, sizeof framed);
    OpenNowStreamerFrame *frame = (OpenNowStreamerFrame *)1;
    printf("  frame %d", opennow_streamer_acquire_latest_frame(h, &frame, &framed.info));
    printf(" cleared %d %d kept %d\n", frame == NULL, framed.info.sender_presentation_time_us == 0, framed.guard == 0x5a5a5a5a5a5a5a5aULL);
}

static void commands(OpenNowStreamer *h, struct shell *s) {
    puts("commands");
    static const char *asks[][2] = {
        {"hello", "{\"id\":\"hello\",\"type\":\"hello\",\"protocolVersion\":8}"},
        {"old", "{\"id\":\"old\",\"type\":\"hello\",\"protocolVersion\":3}"},
        {"mute", "{\"id\":\"mute\",\"type\":\"setAudioMuted\",\"muted\":true}"},
        {"bare", "{\"id\":\"bare\",\"type\":\"setAudioMuted\"}"},
        {"odd", "{\"id\":\"odd\",\"type\":\"no-such-command\"}"},
        {"start", "{\"id\":\"start\",\"type\":\"start\"}"},
        {"clip", "{\"id\":\"clip\",\"type\":\"clip-save\",\"outputPath\":\"" CLIP "\"}"},
        {"stop", "{\"id\":\"stop\",\"type\":\"stop\"}"},
    };
    for (size_t i = 0; i < sizeof asks / sizeof *asks; i++) {
        printf("  %s %d\n", asks[i][0], send_text(h, asks[i][1]));
        answer(s, asks[i][0]);
    }
}

struct hammer { OpenNowStreamer *handle; long count[256]; };

static void *hammer(void *raw) {
    struct hammer *work = raw;
    for (int i = 0; i < 20000; i++) {
        work->count[opennow_streamer_submit_key(work->handle, 0x57, 0, i & 1) & 255]++;
        work->count[opennow_streamer_submit_gamepad(work->handle, 1, 0x0101, (uint16_t)i, 0, 0, 0, 0, 0, 0) & 255]++;
        if (i % 20 == 0) work->count[send_text(work->handle, "{\"id\":\"h\",\"type\":\"stop\"}") & 255]++;
    }
    return NULL;
}

static void threads(OpenNowStreamer *h) {
    puts("four threads at once");
    struct hammer work[4] = {{0}};
    pthread_t ids[4];
    for (int i = 0; i < 4; i++) { work[i].handle = h; pthread_create(&ids[i], NULL, hammer, &work[i]); }
    long good = 0, odd = 0;
    for (int i = 0; i < 4; i++) {
        pthread_join(ids[i], NULL);
        for (int k = 0; k < 256; k++) if (k == OPENNOW_STREAMER_OK || k == OPENNOW_STREAMER_QUEUE_FULL) good += work[i].count[k]; else odd += work[i].count[k];
    }
    printf("  ok or full %ld, anything else %ld\n", good, odd);
}

static int by_time(const void *a, const void *b) { double x = *(const double *)a, y = *(const double *)b; return (x > y) - (x < y); }

static void timings(OpenNowStreamer *h) {
    bool raw = false;
    opennow_streamer_set_capture_active(h, true, false, 0, &raw);
    enum { ROUNDS = 200000 };
    double *took = malloc(ROUNDS * sizeof *took);
    for (int kind = 0; kind < 3; kind++) {
        for (int i = 0; i < ROUNDS; i++) {
            double from = now();
            if (kind == 0) opennow_streamer_submit_mouse_relative(h, 1, -1);
            else if (kind == 1) opennow_streamer_submit_key(h, 0x57, 0, i & 1);
            else opennow_streamer_submit_gamepad(h, 1, 0x0101, (uint16_t)i, 0, 0, 0, 0, 0, 0);
            took[i] = now() - from;
        }
        qsort(took, ROUNDS, sizeof *took, by_time);
        fprintf(stderr, "%s ns: median %.0f p99 %.0f p99.9 %.0f\n", kind == 0 ? "mouse" : kind == 1 ? "key" : "gamepad",
                took[ROUNDS / 2] * 1e9, took[ROUNDS / 100 * 99] * 1e9, took[ROUNDS / 1000 * 999] * 1e9);
    }
    free(took);
    opennow_streamer_set_capture_active(h, false, false, 0, &raw);
}

static void lifetimes(struct shell *s) {
    puts("destroy delivers what was answered, and nothing after it");
    forget(s);
    OpenNowStreamer *h = make(s);
    s->slow_us = 20000;
    for (int i = 0; i < 5; i++) send_text(h, "{\"id\":\"last\",\"type\":\"stop\"}");
    usleep(50000);
    int status = opennow_streamer_destroy(h);
    long then = s->calls;
    usleep(100000);
    printf("  destroy %d, later calls %ld\n", status, s->calls - then);
    s->slow_us = 0;
    double from = now();
    for (int i = 0; i < 200; i++) {
        h = make(s);
        send_text(h, "{\"id\":\"c\",\"type\":\"stop\"}");
        if (opennow_streamer_destroy(h)) puts("  a destroy failed");
    }
    fprintf(stderr, "create and destroy ms: %.2f\n", (now() - from) / 200 * 1e3);
    puts("  200 streamers made and destroyed");
}

/* Whether `status` is what a fault must give. */
static int expect(const char *what, int status, int wanted) {
    printf("  %s: %d%s\n", what, status, status == wanted ? "" : "  WRONG");
    return status != wanted;
}

static int traps(struct shell *s) {
    int wrong = 0;
    puts("a fault inside a call");
    OpenNowStreamer *h = make(s);
    wrong += expect("the call", send_text(h, "{\"id\":\"x\",\"type\":\"fault-call\"}"), OPENNOW_STREAMER_PANIC);
    wrong += expect("the next call", send_text(h, "{\"id\":\"after\",\"type\":\"stop\"}"), OPENNOW_STREAMER_OK);
    wrong += !answer(s, "after");
    wrong += expect("destroy", opennow_streamer_destroy(h), OPENNOW_STREAMER_OK);

    puts("a fault in the engine's thread");
    h = make(s);
    wrong += expect("the command", send_text(h, "{\"id\":\"x\",\"type\":\"fault-engine\"}"), OPENNOW_STREAMER_OK);
    int status = OPENNOW_STREAMER_OK;
    for (int i = 0; i < 500 && status == OPENNOW_STREAMER_OK; i++) { usleep(10000); status = send_text(h, "{\"id\":\"y\",\"type\":\"stop\"}"); }
    wrong += expect("a later command", status, OPENNOW_STREAMER_PANIC);
    double from = now();
    wrong += expect("destroy", opennow_streamer_destroy(h), OPENNOW_STREAMER_OK);
    printf("  destroy took %s\n", now() - from < 2 ? "less than two seconds" : "TOO LONG");

    puts("a fault in a background thread");
    h = make(s);
    wrong += expect("the command", send_text(h, "{\"id\":\"bg\",\"type\":\"fault-thread\"}"), OPENNOW_STREAMER_OK);
    usleep(300000);
    /* The engine learns of it when it joins the thread, as it does when a session ends. */
    wrong += expect("a later command", send_text(h, "{\"id\":\"y\",\"type\":\"stop\"}"), OPENNOW_STREAMER_PANIC);
    wrong += expect("destroy", opennow_streamer_destroy(h), OPENNOW_STREAMER_OK);

    puts("a new streamer after all that");
    forget(s);
    h = make(s);
    send_text(h, "{\"id\":\"fresh\",\"type\":\"hello\",\"protocolVersion\":8}");
    wrong += !answer(s, "fresh");
    wrong += expect("destroy", opennow_streamer_destroy(h), OPENNOW_STREAMER_OK);
    return wrong;
}

int main(int argc, char **argv) {
    static struct shell s = {.lock = PTHREAD_MUTEX_INITIALIZER, .changed = PTHREAD_COND_INITIALIZER};
    setvbuf(stdout, NULL, _IOLBF, BUFSIZ);
#ifdef SIGPIPE
    signal(SIGPIPE, SIG_DFL);
#endif
    if (argc > 2) printf("log file %d\n", opennow_streamer_set_log_file(argv[2]));
    if (argc > 1 && strcmp(argv[1], "trap") == 0) return traps(&s) != 0;
    OpenNowStreamer *h = make(&s);
    layouts(h, &s);
    commands(h, &s);
    threads(h);
    timings(h);
    printf("destroy %d\n", opennow_streamer_destroy(h));
    lifetimes(&s);
    return 0;
}
