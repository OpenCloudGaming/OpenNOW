#include <va/va.h>
#include <va/va_drmcommon.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

VADisplay vaGetDisplayDRM(int fd) {
    char link[64], path[1024];
    snprintf(link, sizeof(link), "/proc/self/fd/%d", fd);
    ssize_t size = readlink(link, path, sizeof(path) - 1);
    if (size < 0) return NULL;
    path[size] = 0;
    char *node = strstr(path, "renderD");
    return node ? (void *)(uintptr_t)atoi(node + 7) : NULL;
}

VAStatus vaInitialize(VADisplay display, int *major, int *minor) {
    *major = 1;
    *minor = 20;
    return VA_STATUS_SUCCESS;
}

VAStatus vaTerminate(VADisplay display) { return VA_STATUS_SUCCESS; }
int vaMaxNumProfiles(VADisplay display) { return 1; }
int vaMaxNumEntrypoints(VADisplay display) { return 1; }

VAStatus vaQueryConfigProfiles(VADisplay display, VAProfile *profiles, int *count) {
    profiles[0] = getenv("MOCK_FIRST_UNSUPPORTED") && (uintptr_t)display == 128
        ? VAProfileMPEG2Main : VAProfileH264Main;
    *count = 1;
    return VA_STATUS_SUCCESS;
}

VAStatus vaQueryConfigEntrypoints(VADisplay display, VAProfile profile, VAEntrypoint *entries, int *count) {
    entries[0] = VAEntrypointVLD;
    *count = 1;
    return VA_STATUS_SUCCESS;
}

VAStatus vaCreateConfig(VADisplay display, VAProfile profile, VAEntrypoint entry,
                        VAConfigAttrib *attributes, int count, VAConfigID *id) {
    *id = 1;
    return VA_STATUS_SUCCESS;
}

VAStatus vaDestroyConfig(VADisplay display, VAConfigID id) { return VA_STATUS_SUCCESS; }

VAStatus vaCreateContext(VADisplay display, VAConfigID config, int width, int height,
                         int flags, VASurfaceID *surfaces, int count, VAContextID *id) {
    fprintf(stderr, "mock context node=%lu width=%d height=%d targets=%d\n",
            (unsigned long)(uintptr_t)display, width, height, count);
    if (count == 0 && (getenv("MOCK_REJECT_TINY")
            || (getenv("MOCK_FIRST_TINY") && (uintptr_t)display == 128))) {
        return VA_STATUS_ERROR_RESOLUTION_NOT_SUPPORTED;
    }
    *id = 1;
    return VA_STATUS_SUCCESS;
}

VAStatus vaDestroyContext(VADisplay display, VAContextID id) { return VA_STATUS_SUCCESS; }

VAStatus vaCreateSurfaces(VADisplay display, unsigned int format, unsigned int width,
                          unsigned int height, VASurfaceID *ids, unsigned int count,
                          VASurfaceAttrib *attributes, unsigned int attribute_count) {
    static VASurfaceID created;
    for (unsigned int index = 0; index < count; index++) ids[index] = ++created;
    return VA_STATUS_SUCCESS;
}

VAStatus vaDestroySurfaces(VADisplay display, VASurfaceID *ids, int count) { return VA_STATUS_SUCCESS; }

VAStatus vaCreateBuffer(VADisplay display, VAContextID context, VABufferType type, unsigned int size,
                        unsigned int count, void *data, VABufferID *id) {
    *id = 1;
    return VA_STATUS_SUCCESS;
}

VAStatus vaDestroyBuffer(VADisplay display, VABufferID id) { return VA_STATUS_SUCCESS; }
VAStatus vaBeginPicture(VADisplay display, VAContextID context, VASurfaceID target) { return VA_STATUS_SUCCESS; }
VAStatus vaRenderPicture(VADisplay display, VAContextID context, VABufferID *buffers, int count) {
    return VA_STATUS_SUCCESS;
}
VAStatus vaEndPicture(VADisplay display, VAContextID context) { return VA_STATUS_SUCCESS; }
VAStatus vaSyncSurface(VADisplay display, VASurfaceID target) { return VA_STATUS_SUCCESS; }

VAStatus vaQuerySurfaceStatus(VADisplay display, VASurfaceID target, VASurfaceStatus *status) {
    *status = VASurfaceReady;
    return VA_STATUS_SUCCESS;
}

VAStatus vaExportSurfaceHandle(VADisplay display, VASurfaceID surface, uint32_t type, uint32_t flags,
                               void *descriptor) {
    VADRMPRIMESurfaceDescriptor *exported = descriptor;
    *exported = (VADRMPRIMESurfaceDescriptor) {
        .fourcc = VA_FOURCC_NV12,
        .width = 64,
        .height = 64,
        .num_objects = 1,
        .objects = { { .fd = open("/proc/self/exe", O_RDONLY | O_CLOEXEC), .size = 64 * 96 } },
        .num_layers = 1,
        .layers = { { .drm_format = VA_FOURCC_NV12, .num_planes = 2, .offset = { 0, 64 * 64 }, .pitch = { 64, 64 } } },
    };
    return VA_STATUS_SUCCESS;
}

const char *vaQueryVendorString(VADisplay display) { return "OpenNOW mock VA-API"; }
const char *vaErrorStr(VAStatus status) {
    return status == VA_STATUS_ERROR_RESOLUTION_NOT_SUPPORTED ? "resolution not supported" : "mock error";
}
