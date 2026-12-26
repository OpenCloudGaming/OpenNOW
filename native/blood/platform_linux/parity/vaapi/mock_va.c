/* A libva that decodes nothing and writes every call to standard output, for compare.py. It is
 * preloaded, so it also stands in for the render nodes in MOCK_NODES and sees exported descriptors
 * being closed. Lines that free something start with '-'. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <fcntl.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>
#include <va/va.h>
#include <va/va_drmcommon.h>

enum { CONFIG, CONTEXT, SURFACE, BUFFER, KINDS };
static const char *const names[] = {"config", "context", "surface", "buffer"};
#define MOST 100000
static unsigned char live[KINDS][MOST];
static unsigned next_id[KINDS];
static int node_of[1024], export_of[1024], exports, calls;
static unsigned shown_by[1024];

static void say(const char *format, ...) {
    char line[65536];
    va_list arguments;
    va_start(arguments, format);
    int size = vsnprintf(line, sizeof(line) - 1, format, arguments);
    va_end(arguments);
    line[size++] = '\n';
    if (write(1, line, size) != size) _exit(9);
}

static int setting(const char *name) {
    const char *value = getenv(name);
    return value ? atoi(value) : 0;
}

/* With MOCK_FAIL_NAME=N, the N'th call of that name since vaInitialize fails and later ones work. */
static VAStatus outcome(const char *name) {
    static char wanted[64];
    snprintf(wanted, sizeof(wanted), "MOCK_FAIL_%s", name);
    return setting(wanted) && ++calls == setting(wanted) ? VA_STATUS_ERROR_HW_BUSY : VA_STATUS_SUCCESS;
}

/* Configs and contexts reuse ids. The others count up, so a trace shows what was mixed up. */
static unsigned make(int kind) {
    unsigned id = 1;
    if (kind == CONFIG || kind == CONTEXT)
        while (live[kind][id]) id++;
    else
        id = next_id[kind] + 1;
    if (id >= MOST) _exit(8);
    if (id > next_id[kind]) next_id[kind] = id;
    live[kind][id] = 1;
    return id;
}

static void use(int kind, unsigned id) {
    if (id >= MOST || !live[kind][id]) say("BAD %s %u is not alive", names[kind], id);
}

static VAStatus destroy(int kind, unsigned id) {
    use(kind, id);
    if (id < MOST) live[kind][id] = 0;
    say("- %s %u", names[kind], id);
    return VA_STATUS_SUCCESS;
}

/* The port uses surfaces again, where Rust makes one for every picture. So a trace calls a surface by the
 * number of the picture last started on it. A surface used again too early then shows as a wrong reference. */
static unsigned picture_on[MOST], pictures;
static unsigned called(unsigned surface) { return surface < MOST ? picture_on[surface] : surface; }

static int open_node(const char *path, int flags, int mode) {
    static int (*real)(const char *, int, ...);
    if (!real) real = dlsym(RTLD_NEXT, "open");
    if (strncmp(path, "/dev/dri/renderD", 16)) return real(path, flags, mode);
    if (!getenv("MOCK_NODES") || !strstr(getenv("MOCK_NODES"), path + 16)) return real("/nonexistent", flags);
    int fd = real("/dev/null", flags);
    node_of[fd] = atoi(path + 16);
    say("open %s access %d cloexec %d", path, flags & O_ACCMODE, !!(flags & O_CLOEXEC));
    return fd;
}

int open(const char *path, int flags, ...) {
    va_list arguments;
    va_start(arguments, flags);
    int mode = va_arg(arguments, int);
    va_end(arguments);
    return open_node(path, flags, mode);
}

int open64(const char *path, int flags, ...) {
    va_list arguments;
    va_start(arguments, flags);
    int mode = va_arg(arguments, int);
    va_end(arguments);
    return open_node(path, flags, mode);
}

int close(int fd) {
    static int (*real)(int);
    if (!real) real = dlsym(RTLD_NEXT, "close");
    if (fd >= 0 && fd < 1024) {
        if (export_of[fd]) say("- export %d", export_of[fd]);
        if (node_of[fd]) say("- node %d", node_of[fd]);
        export_of[fd] = node_of[fd] = 0;
    }
    return real(fd);
}

VADisplay vaGetDisplayDRM(int fd) { return (VADisplay)(uintptr_t)node_of[fd]; }
static int node(VADisplay display) { return (int)(uintptr_t)display; }

VAStatus vaInitialize(VADisplay display, int *major, int *minor) {
    *major = 1;
    *minor = 20;
    calls = 0;
    say("initialize %d", node(display));
    return node(display) == setting("MOCK_DEAD") ? VA_STATUS_ERROR_UNKNOWN : outcome("INITIALIZE");
}

VAStatus vaTerminate(VADisplay display) {
    say("- display %d", node(display));
    for (int kind = 0; kind < KINDS; kind++)
        for (unsigned id = 1; id <= next_id[kind]; id++)
            if (live[kind][id]) say("BAD %s %u outlives the display", names[kind], id);
    memset(live, 0, sizeof(live));
    return VA_STATUS_SUCCESS;
}

const char *vaErrorStr(VAStatus status) {
    return status == VA_STATUS_ERROR_HW_BUSY ? "HW busy now" : status == VA_STATUS_ERROR_RESOLUTION_NOT_SUPPORTED
        ? "the requested resolution is not supported" : "unknown libva error / description missing";
}

const char *vaQueryVendorString(VADisplay display) { return setting("MOCK_NO_VENDOR") ? NULL : "OpenNOW mock VA-API"; }
int vaMaxNumProfiles(VADisplay display) { return 4; }
int vaMaxNumEntrypoints(VADisplay display) { return 3; }

VAStatus vaQueryConfigProfiles(VADisplay display, VAProfile *list, int *count) {
    list[0] = VAProfileMPEG2Main;
    list[1] = node(display) == setting("MOCK_NO_PROFILE") ? VAProfileHEVCMain : VAProfileH264Main;
    *count = 2;
    say("profiles");
    return outcome("PROFILES");
}

VAStatus vaQueryConfigEntrypoints(VADisplay display, VAProfile profile, VAEntrypoint *list, int *count) {
    list[0] = node(display) == setting("MOCK_NO_DECODE") ? VAEntrypointEncSlice : VAEntrypointVLD;
    *count = 1;
    say("entrypoints %d", profile);
    return outcome("ENTRYPOINTS");
}

VAStatus vaCreateConfig(VADisplay display, VAProfile profile, VAEntrypoint entrypoint, VAConfigAttrib *list, int count, VAConfigID *id) {
    say("config %d %d %d: %d %u", profile, entrypoint, count, list->type, list->value);
    VAStatus status = outcome("CONFIG");
    if (!status) *id = make(CONFIG);
    return status;
}

VAStatus vaDestroyConfig(VADisplay display, VAConfigID id) { return destroy(CONFIG, id); }

VAStatus vaCreateContext(VADisplay display, VAConfigID config, int width, int height, int flags, VASurfaceID *targets, int count, VAContextID *id) {
    use(CONFIG, config);
    say("context %u %dx%d flags %d targets %d", config, width, height, flags, count);
    VAStatus status = width <= setting("MOCK_SMALLEST") || node(display) == setting("MOCK_NO_CONTEXT")
        ? VA_STATUS_ERROR_RESOLUTION_NOT_SUPPORTED : outcome("CONTEXT");
    if (!status) *id = make(CONTEXT);
    return status;
}

VAStatus vaDestroyContext(VADisplay display, VAContextID id) { return destroy(CONTEXT, id); }

VAStatus vaCreateSurfaces(VADisplay display, unsigned format, unsigned width, unsigned height, VASurfaceID *ids, unsigned count, VASurfaceAttrib *list, unsigned attributes) {
    char text[256] = "";
    for (unsigned i = 0; i < attributes; i++)
        sprintf(text + strlen(text), " %d/%u/%d/%d", list[i].type, list[i].flags, list[i].value.type, list[i].value.value.i);
    say("surfaces %u of %ux%u format %u%s", count, width, height, format, text);
    VAStatus status = outcome("SURFACES");
    for (unsigned i = 0; !status && i < count; i++) ids[i] = make(SURFACE);
    return status;
}

VAStatus vaDestroySurfaces(VADisplay display, VASurfaceID *ids, int count) {
    for (int i = 0; i < count; i++) destroy(SURFACE, ids[i]);
    return VA_STATUS_SUCCESS;
}

/* Text of the buffer being described. Without MOCK_FULL only its hash is written. */
static char text[1 << 20];
static size_t used;
static void put(const char *format, ...) {
    va_list arguments;
    va_start(arguments, format);
    used += vsnprintf(text + used, sizeof(text) - used, format, arguments);
    va_end(arguments);
}

#define LIST(field) do { put(" " #field); \
    for (size_t i = 0; i < sizeof(p->field) / sizeof(*p->field); i++) put(" %lld", (long long)p->field[i]); } while (0)
#define ONE(field) put(" " #field " %lld", (long long)p->field)

static void picture(const VAPictureH264 *p) {
    put(" [%u %u %u %d %d", called(p->picture_id), p->frame_idx, p->flags, p->TopFieldOrderCnt, p->BottomFieldOrderCnt);
    LIST(va_reserved);
    put("]");
}

static void picture_parameters(const VAPictureParameterBufferH264 *p) {
    if (p->CurrPic.picture_id < MOST) picture_on[p->CurrPic.picture_id] = ++pictures;
    picture(&p->CurrPic);
    for (int i = 0; i < 16; i++) picture(&p->ReferenceFrames[i]);
    ONE(picture_width_in_mbs_minus1); ONE(picture_height_in_mbs_minus1); ONE(bit_depth_luma_minus8);
    ONE(bit_depth_chroma_minus8); ONE(num_ref_frames); ONE(seq_fields.value); ONE(pic_init_qp_minus26);
    ONE(pic_init_qs_minus26); ONE(chroma_qp_index_offset); ONE(second_chroma_qp_index_offset); ONE(pic_fields.value);
    ONE(frame_num);
    LIST(va_reserved);
}

static void slice_parameters(const VASliceParameterBufferH264 *p) {
    ONE(slice_data_size); ONE(slice_data_offset); ONE(slice_data_flag); ONE(slice_data_bit_offset); ONE(first_mb_in_slice);
    ONE(slice_type); ONE(direct_spatial_mv_pred_flag); ONE(num_ref_idx_l0_active_minus1); ONE(num_ref_idx_l1_active_minus1);
    ONE(cabac_init_idc); ONE(slice_qp_delta); ONE(disable_deblocking_filter_idc); ONE(slice_alpha_c0_offset_div2);
    ONE(slice_beta_offset_div2);
    for (int i = 0; i < 32; i++) { picture(&p->RefPicList0[i]); picture(&p->RefPicList1[i]); }
    ONE(luma_log2_weight_denom); ONE(chroma_log2_weight_denom);
    ONE(luma_weight_l0_flag); LIST(luma_weight_l0); LIST(luma_offset_l0);
    ONE(chroma_weight_l0_flag); ONE(luma_weight_l1_flag); LIST(luma_weight_l1); LIST(luma_offset_l1); ONE(chroma_weight_l1_flag);
    for (int i = 0; i < 32; i++)
        for (int j = 0; j < 2; j++)
            put(" %d %d %d %d", p->chroma_weight_l0[i][j], p->chroma_offset_l0[i][j], p->chroma_weight_l1[i][j], p->chroma_offset_l1[i][j]);
    LIST(va_reserved);
}

static void matrix(const VAIQMatrixBufferH264 *p) {
    const uint8_t *all = &p->ScalingList4x4[0][0];
    for (int i = 0; i < 6 * 16; i++) put(" %u", all[i]);
    all = &p->ScalingList8x8[0][0];
    for (int i = 0; i < 2 * 64; i++) put(" %u", all[i]);
    LIST(va_reserved);
}

VAStatus vaCreateBuffer(VADisplay display, VAContextID context, VABufferType type, unsigned size, unsigned count, void *data, VABufferID *id) {
    use(CONTEXT, context);
    used = 0;
    if (type == VAPictureParameterBufferType && size == sizeof(VAPictureParameterBufferH264)) picture_parameters(data);
    else if (type == VAIQMatrixBufferType && size == sizeof(VAIQMatrixBufferH264)) matrix(data);
    else if (type == VASliceParameterBufferType && size == sizeof(VASliceParameterBufferH264)) slice_parameters(data);
    else for (unsigned i = 0; i < size && used < sizeof(text) - 8; i++) put(" %02x", ((uint8_t *)data)[i]);
    if (!setting("MOCK_FULL")) {
        uint64_t hash = 14695981039346656037u;
        for (size_t i = 0; i < used; i++) hash = (hash ^ (uint8_t)text[i]) * 1099511628211u;
        used = sprintf(text, " %016llx", (unsigned long long)hash);
    }
    say("buffer in %u type %d %ux%u%.60000s", context, type, count, size, text);
    VAStatus status = outcome("BUFFER");
    if (!status) *id = make(BUFFER);
    return status;
}

VAStatus vaDestroyBuffer(VADisplay display, VABufferID id) { return destroy(BUFFER, id); }

VAStatus vaBeginPicture(VADisplay display, VAContextID context, VASurfaceID surface) {
    use(CONTEXT, context);
    use(SURFACE, surface);
    for (int fd = 0; fd < 1024; fd++)
        if (export_of[fd] && shown_by[fd] == surface) say("BAD surface %u is still shown", surface);
    say("begin %u %u", context, called(surface));
    return outcome("BEGIN");
}

VAStatus vaRenderPicture(VADisplay display, VAContextID context, VABufferID *ids, int count) {
    char list[8192] = "";
    size_t size = 0;
    use(CONTEXT, context);
    for (int i = 0; i < count; i++) {
        use(BUFFER, ids[i]);
        if (size < sizeof(list) - 16) size += sprintf(list + size, " %u", ids[i]);
    }
    say("render %u%s", context, list);
    return outcome("RENDER");
}

VAStatus vaEndPicture(VADisplay display, VAContextID context) {
    use(CONTEXT, context);
    say("end %u", context);
    return outcome("END");
}

VAStatus vaSyncSurface(VADisplay display, VASurfaceID surface) {
    use(SURFACE, surface);
    say("sync %u", called(surface));
    return outcome("SYNC");
}

VAStatus vaQuerySurfaceStatus(VADisplay display, VASurfaceID surface, VASurfaceStatus *status) {
    say("status %u", called(surface));
    *status = VASurfaceReady;
    return VA_STATUS_SUCCESS;
}

/* MOCK_SHAPE: 1 is two objects, 2 is two layers, 3 is an object without a size. */
VAStatus vaExportSurfaceHandle(VADisplay display, VASurfaceID surface, uint32_t type, uint32_t flags, void *descriptor) {
    use(SURFACE, surface);
    say("export %u %u %u", called(surface), type, flags);
    VAStatus status = outcome("EXPORT");
    if (status) return status;
    VADRMPRIMESurfaceDescriptor *d = descriptor;
    int shape = setting("MOCK_SHAPE");
    memset(d, 0, sizeof(*d));
    d->fourcc = VA_FOURCC_NV12;
    d->num_objects = shape == 1 ? 2 : 1;
    for (unsigned i = 0; i < d->num_objects; i++) {
        int fd = memfd_create("surface", 0);
        export_of[fd] = ++exports;
        shown_by[fd] = surface;
        d->objects[i].fd = fd;
        d->objects[i].size = shape == 3 ? 0 : 100000 + called(surface);
        d->objects[i].drm_format_modifier = 0x0100000000000002 + i;
    }
    d->num_layers = shape == 2 ? 2 : 1;
    for (unsigned i = 0; i < d->num_layers; i++) {
        d->layers[i].drm_format = shape == 2 ? 0x20203852 + i : VA_FOURCC_NV12;
        d->layers[i].num_planes = shape == 2 ? 1 : 2;
        d->layers[i].object_index[1] = shape == 1;
        d->layers[i].offset[0] = i * 50000;
        d->layers[i].offset[1] = shape == 1 ? 0 : 50000;
        d->layers[i].pitch[0] = d->layers[i].pitch[1] = 1280;
    }
    return VA_STATUS_SUCCESS;
}
