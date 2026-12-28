/* The shell of streaming.py: it owns the streamer library as Qt does, on a Vulkan device of the library's own.
 * Lines on stdin are commands for the library, or orders for this program when they start with '!'. Every answer
 * and event goes to stdout. Times are CLOCK_MONOTONIC nanoseconds. */
#include "opennow_streamer_ffi.h"
#include <dirent.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/resource.h>
#include <time.h>
#include <vulkan/vulkan.h>

#define ROOM 200000
static OpenNowStreamer *streamer;
static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER, output = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t changed = PTHREAD_COND_INITIALIZER;
static uint64_t shown, shown_at;
static struct { uint32_t picture; uint64_t at; } pictures[ROOM];
static size_t picture_count;
static uint64_t keys[ROOM];
static uint32_t imports = OPENNOW_STREAMER_GRAPHICS_CAP_VULKAN_DMABUF_IMPORT | OPENNOW_STREAMER_GRAPHICS_CAP_VULKAN_DMABUF_BUFFER_IMPORT;

static uint64_t now(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return (uint64_t)t.tv_sec * 1000000000u + (uint64_t)t.tv_nsec;
}

static void hear(const uint8_t *bytes, size_t length, void *user_data) {
    (void)user_data;
    pthread_mutex_lock(&output);
    fwrite(bytes, 1, length, stdout);
    putchar('\n');
    fflush(stdout);
    pthread_mutex_unlock(&output);
}

static void see(void *user_data) {
    (void)user_data;
    uint64_t at = now();
    pthread_mutex_lock(&lock);
    shown++;
    shown_at = at;
    pthread_cond_signal(&changed);
    pthread_mutex_unlock(&lock);
}

/* Qt's render thread: it gives the library the device, then takes the newest picture whenever one is announced. */
static void *render(void *raw) {
    OpenNowStreamerVulkanDeviceInfo *d = raw;
    OpenNowStreamerGraphicsContext context = {
        .version = OPENNOW_STREAMER_GRAPHICS_CONTEXT_VERSION, .struct_size = sizeof context, .graphics_api = OPENNOW_STREAMER_GRAPHICS_API_VULKAN,
        .instance = d->instance, .physical_device = d->physical_device, .device = d->device, .queue = d->graphics_queue, .queue_family_index = d->graphics_queue_family_index,
        .enabled_capabilities = imports,
    };
    printf("!graphics %d\n", opennow_streamer_set_graphics_context(streamer, &context));
    fflush(stdout);
    uint64_t taken = 0;
    OpenNowStreamerFrame *held = NULL;
    for (;;) {
        pthread_mutex_lock(&lock);
        while (shown == taken) pthread_cond_wait(&changed, &lock);
        taken = shown;
        uint64_t at = shown_at;
        pthread_mutex_unlock(&lock);
        OpenNowStreamerFrame *frame = NULL;
        OpenNowStreamerFrameInfo info;
        if (opennow_streamer_acquire_latest_frame(streamer, &frame, &info) != OPENNOW_STREAMER_OK) continue;
        if (picture_count < ROOM) {
            pictures[picture_count].picture = info.sender_frame_index;
            pictures[picture_count++].at = at;
        }
        if (held) opennow_streamer_release_frame(held);
        held = frame;
    }
    return NULL;
}

/* The library makes a device only where the GPU can decode. Elsewhere Qt brings its own, and so does this. */
static int own_device(OpenNowStreamerVulkanDeviceInfo *d) {
    const char *extensions[] = {"VK_KHR_external_memory_fd", "VK_EXT_external_memory_dma_buf", "VK_EXT_image_drm_format_modifier", "VK_EXT_queue_family_foreign"};
    VkApplicationInfo application = {.sType = VK_STRUCTURE_TYPE_APPLICATION_INFO, .apiVersion = VK_API_VERSION_1_2};
    VkInstanceCreateInfo wanted = {.sType = VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO, .pApplicationInfo = &application};
    float priority = 1;
    VkDeviceQueueCreateInfo queue = {.sType = VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO, .queueCount = 1, .pQueuePriorities = &priority};
    VkDeviceCreateInfo device = {.sType = VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO, .queueCreateInfoCount = 1, .pQueueCreateInfos = &queue, .enabledExtensionCount = 4, .ppEnabledExtensionNames = extensions};
    uint32_t one = 1;
    if (vkCreateInstance(&wanted, NULL, (VkInstance *)&d->instance) || vkEnumeratePhysicalDevices(d->instance, &one, (VkPhysicalDevice *)&d->physical_device) < 0 || one == 0) return 1;
    if (vkCreateDevice(d->physical_device, &device, NULL, (VkDevice *)&d->device)) {
        /* A software device cannot import what a video decoder makes, which only matters for hardware decoding. */
        imports = device.enabledExtensionCount = 0;
        if (vkCreateDevice(d->physical_device, &device, NULL, (VkDevice *)&d->device)) return 1;
    }
    vkGetDeviceQueue(d->device, 0, 0, (VkQueue *)&d->graphics_queue);
    return 0;
}

/* CPU time of every thread, as "name nanoseconds", with the whole process first. Finished threads count only there. */
static void usage(void) {
    struct rusage r;
    getrusage(RUSAGE_SELF, &r);
    printf("!usage process=%lld", (long long)(r.ru_utime.tv_sec + r.ru_stime.tv_sec) * 1000000000 + (long long)(r.ru_utime.tv_usec + r.ru_stime.tv_usec) * 1000);
    DIR *folder = opendir("/proc/self/task");
    for (struct dirent *e; folder && (e = readdir(folder));) {
        char path[300], name[64] = "";
        long long spent = 0;
        if (e->d_name[0] == '.') continue;
        snprintf(path, sizeof path, "/proc/self/task/%s/comm", e->d_name);
        FILE *f = fopen(path, "r");
        if (f) { if (fgets(name, sizeof name, f)) name[strcspn(name, "\n")] = 0; fclose(f); }
        snprintf(path, sizeof path, "/proc/self/task/%s/schedstat", e->d_name);
        if ((f = fopen(path, "r"))) { if (fscanf(f, "%lld", &spent) != 1) spent = 0; fclose(f); }
        printf("\t%s#%s=%lld", name, e->d_name, spent);
    }
    if (folder) closedir(folder);
    puts("");
    fflush(stdout);
}

struct typing { int count; long gap_us; };

/* Presses and releases keys at an even pace, noting when each call was made. */
static void *type(void *raw) {
    struct typing *t = raw;
    bool ignored = false;
    printf("!capture %d\n", opennow_streamer_set_capture_active(streamer, true, true, 0, &ignored));
    uint64_t next = now();
    for (int i = 0; i < t->count && i < ROOM; i++, next += (uint64_t)t->gap_us * 1000) {
        struct timespec until = {(time_t)(next / 1000000000u), (long)(next % 1000000000u)};
        clock_nanosleep(CLOCK_MONOTONIC, TIMER_ABSTIME, &until, NULL);
        keys[i] = now();
        if (opennow_streamer_submit_key(streamer, (uint16_t)(0x41 + i / 2 % 26), 0, i % 2 == 0) != OPENNOW_STREAMER_OK) keys[i] = 0;
    }
    pthread_mutex_lock(&output);
    printf("!keys");
    for (int i = 0; i < t->count && i < ROOM; i++) printf(" %llu", (unsigned long long)keys[i]);
    puts("");
    fflush(stdout);
    pthread_mutex_unlock(&output);
    return NULL;
}

int main(int argc, char **argv) {
    static char line[1 << 20];
    OpenNowStreamerVulkanDevice *device = NULL;
    OpenNowStreamerVulkanDeviceInfo info = {.version = OPENNOW_STREAMER_VULKAN_DEVICE_INFO_VERSION, .struct_size = sizeof info};
    if (argc > 1) opennow_streamer_set_log_file(argv[1]);
    if (opennow_streamer_vulkan_device_create(&device) ? own_device(&info) : opennow_streamer_vulkan_device_info(device, &info)) {
        fputs("no Vulkan device\n", stderr);
        return 1;
    }
    OpenNowStreamerConfig c = {
        .abi_version = OPENNOW_STREAMER_FFI_ABI_VERSION, .struct_size = sizeof c, .command_queue_capacity = 64, .response_queue_capacity = 64, .event_queue_capacity = 1024,
        .response_callback = hear, .event_callback = hear, .frame_available_callback = see, .vulkan_device = device,
    };
    if (opennow_streamer_create(&c, &streamer)) return 1;
    pthread_t thread;
    pthread_create(&thread, NULL, render, &info);
    while (fgets(line, sizeof line, stdin)) {
        size_t length = strcspn(line, "\n");
        struct typing order;
        if (line[0] != '!') {
            int status = opennow_streamer_send(streamer, (const uint8_t *)line, length);
            if (status) fprintf(stderr, "send refused: %d\n", status);
        } else if (!strncmp(line, "!usage", 6)) {
            pthread_mutex_lock(&output);
            usage();
            pthread_mutex_unlock(&output);
        } else if (sscanf(line, "!type %d %ld", &order.count, &order.gap_us) == 2) {
            static struct typing kept;
            kept = order;
            pthread_create(&thread, NULL, type, &kept);
        } else if (!strncmp(line, "!pictures", 9)) {
            pthread_mutex_lock(&output);
            printf("!pictures %llu", (unsigned long long)shown);
            for (size_t i = 0; i < picture_count; i++) printf(" %u:%llu", pictures[i].picture, (unsigned long long)pictures[i].at);
            puts("");
            fflush(stdout);
            pthread_mutex_unlock(&output);
        } else break;
    }
    /* The device and the held picture are not taken down in order here, so nothing after the last answer is a measurement. */
    fflush(stdout);
    _Exit(0);
}
