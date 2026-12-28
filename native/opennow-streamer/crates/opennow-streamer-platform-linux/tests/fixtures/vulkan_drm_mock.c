// Checks that FFmpeg gives a picture back to its pool once its DMA-BUF mapping is gone. n9.0.3 kept it, and
// the next picture waited for a lock its own thread held (patches/common/0003). It took a GPU that decodes
// video and exports DMA-BUFs to see that, so this program adds the missing extensions to any Vulkan device:
// images are linear, exported files are empty, and semaphores of other processes count as signalled.
//
// Build and run with run_vulkan_drm_mock.py.
#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <linux/dma-buf.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/syscall.h>
#include <unistd.h>

#include <libavutil/hwcontext.h>
#include <libavutil/hwcontext_vulkan.h>

#define CHECK(ok) \
    do { if (!(ok)) { fprintf(stderr, "%s:%d: %s\n", __FILE__, __LINE__, #ok); exit(1); } } while (0)

enum { MAX_SEMAPHORES = 4096, MAX_INFOS = 64 };

static PFN_vkGetInstanceProcAddr instance_proc;
static PFN_vkGetDeviceProcAddr device_proc;
static VkInstance instance;
static VkDevice device;
static VkSemaphore binary[MAX_SEMAPHORES];
static int binaries;

#define REAL(name) ((PFN_##name)device_proc(device, #name))
#define REAL_INSTANCE(name) ((PFN_##name)instance_proc(instance, #name))

static int empty_file(void) { return open("/dev/null", O_RDWR | O_CLOEXEC); }

int ioctl(int fd, unsigned long request, ...)
{
    va_list arguments;
    va_start(arguments, request);
    void *argument = va_arg(arguments, void *);
    va_end(arguments);
    if (request == DMA_BUF_IOCTL_EXPORT_SYNC_FILE) {
        ((struct dma_buf_export_sync_file *)argument)->fd = empty_file();
        return 0;
    }
    if (request == DMA_BUF_IOCTL_IMPORT_SYNC_FILE) return 0;
    return syscall(SYS_ioctl, fd, request, argument);
}

static VKAPI_ATTR void VKAPI_CALL format_properties(VkPhysicalDevice physical, VkFormat format, VkFormatProperties2 *out)
{
    REAL_INSTANCE(vkGetPhysicalDeviceFormatProperties2)(physical, format, out);
    for (VkBaseOutStructure *next = out->pNext; next; next = next->pNext) {
        if (next->sType != VK_STRUCTURE_TYPE_DRM_FORMAT_MODIFIER_PROPERTIES_LIST_EXT) continue;
        VkDrmFormatModifierPropertiesListEXT *list = (void *)next;
        if (list->pDrmFormatModifierProperties)
            list->pDrmFormatModifierProperties[0] = (VkDrmFormatModifierPropertiesEXT) {
                .drmFormatModifierPlaneCount = 1,
                .drmFormatModifierTilingFeatures = out->formatProperties.linearTilingFeatures,
            };
        list->drmFormatModifierCount = 1;
    }
}

/// Like a GPU, this device cannot copy from the host into the layout a decoder writes.
static VKAPI_ATTR void VKAPI_CALL device_properties(VkPhysicalDevice physical, VkPhysicalDeviceProperties2 *out)
{
    REAL_INSTANCE(vkGetPhysicalDeviceProperties2)(physical, out);
    for (VkBaseOutStructure *next = out->pNext; next; next = next->pNext) {
        if (next->sType != VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_HOST_IMAGE_COPY_PROPERTIES_EXT) continue;
        VkPhysicalDeviceHostImageCopyPropertiesEXT *copy = (void *)next;
        for (uint32_t i = 0; copy->pCopyDstLayouts && i < copy->copyDstLayoutCount; i++)
            if (copy->pCopyDstLayouts[i] == VK_IMAGE_LAYOUT_VIDEO_DECODE_DST_KHR)
                copy->pCopyDstLayouts[i] = VK_IMAGE_LAYOUT_GENERAL;
    }
}

static VKAPI_ATTR VkResult VKAPI_CALL image_format_properties(
    VkPhysicalDevice physical, const VkPhysicalDeviceImageFormatInfo2 *info, VkImageFormatProperties2 *out)
{
    if (info->tiling == VK_IMAGE_TILING_DRM_FORMAT_MODIFIER_EXT) return VK_ERROR_FORMAT_NOT_SUPPORTED;
    return REAL_INSTANCE(vkGetPhysicalDeviceImageFormatProperties2)(physical, info, out);
}

static VKAPI_ATTR VkResult VKAPI_CALL create_image(
    VkDevice owner, const VkImageCreateInfo *info, const VkAllocationCallbacks *allocator, VkImage *out)
{
    VkImageCreateInfo linear = *info;
    linear.pNext = NULL;
    linear.tiling = VK_IMAGE_TILING_LINEAR;
    linear.usage &= ~VK_IMAGE_USAGE_VIDEO_DECODE_DST_BIT_KHR;
    return REAL(vkCreateImage)(owner, &linear, allocator, out);
}

static VKAPI_ATTR VkResult VKAPI_CALL image_modifier(
    VkDevice owner, VkImage image, VkImageDrmFormatModifierPropertiesEXT *out)
{
    out->drmFormatModifier = 0;
    return VK_SUCCESS;
}

static VKAPI_ATTR void VKAPI_CALL image_layout(
    VkDevice owner, VkImage image, const VkImageSubresource *part, VkSubresourceLayout *out)
{
    REAL(vkGetImageSubresourceLayout)(owner, image, &(VkImageSubresource) { .aspectMask = VK_IMAGE_ASPECT_COLOR_BIT }, out);
}

static VKAPI_ATTR VkResult VKAPI_CALL export_memory(VkDevice owner, const VkMemoryGetFdInfoKHR *info, int *out)
{
    *out = empty_file();
    return VK_SUCCESS;
}

static VKAPI_ATTR VkResult VKAPI_CALL export_semaphore(VkDevice owner, const VkSemaphoreGetFdInfoKHR *info, int *out)
{
    *out = empty_file();
    return VK_SUCCESS;
}

static VKAPI_ATTR VkResult VKAPI_CALL import_semaphore(VkDevice owner, const VkImportSemaphoreFdInfoKHR *info)
{
    close(info->fd);
    return VK_SUCCESS;
}

static VKAPI_ATTR VkResult VKAPI_CALL create_semaphore(
    VkDevice owner, const VkSemaphoreCreateInfo *info, const VkAllocationCallbacks *allocator, VkSemaphore *out)
{
    const VkSemaphoreTypeCreateInfo *type = info->pNext;
    if (type && type->semaphoreType == VK_SEMAPHORE_TYPE_TIMELINE)
        return REAL(vkCreateSemaphore)(owner, info, allocator, out);
    VkSemaphoreCreateInfo plain = { .sType = VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO };
    VkResult result = REAL(vkCreateSemaphore)(owner, &plain, allocator, out);
    CHECK(binaries < MAX_SEMAPHORES);
    binary[binaries++] = *out;
    return result;
}

static VKAPI_ATTR void VKAPI_CALL destroy_semaphore(
    VkDevice owner, VkSemaphore semaphore, const VkAllocationCallbacks *allocator)
{
    for (int i = 0; i < binaries; i++)
        if (binary[i] == semaphore) binary[i--] = binary[--binaries];
    REAL(vkDestroySemaphore)(owner, semaphore, allocator);
}

static uint32_t timelines(const VkSemaphoreSubmitInfo *in, uint32_t count, VkSemaphoreSubmitInfo *out)
{
    uint32_t kept = 0;
    CHECK(count <= MAX_INFOS);
    for (uint32_t i = 0; i < count; i++) {
        int found = 0;
        for (int j = 0; j < binaries; j++) found |= binary[j] == in[i].semaphore;
        if (!found) out[kept++] = in[i];
    }
    return kept;
}

static VKAPI_ATTR VkResult VKAPI_CALL submit(VkQueue queue, uint32_t count, const VkSubmitInfo2 *info, VkFence fence)
{
    CHECK(count == 1);
    VkSemaphoreSubmitInfo waits[MAX_INFOS], signals[MAX_INFOS];
    VkSubmitInfo2 real = *info;
    real.waitSemaphoreInfoCount = timelines(info->pWaitSemaphoreInfos, info->waitSemaphoreInfoCount, waits);
    real.signalSemaphoreInfoCount = timelines(info->pSignalSemaphoreInfos, info->signalSemaphoreInfoCount, signals);
    real.pWaitSemaphoreInfos = waits;
    real.pSignalSemaphoreInfos = signals;
    return REAL(vkQueueSubmit2)(queue, 1, &real, fence);
}

static PFN_vkVoidFunction replacement(const char *name)
{
    static const struct { const char *name; void *function; } table[] = {
        { "vkGetPhysicalDeviceFormatProperties2", format_properties },
        { "vkGetPhysicalDeviceProperties2", device_properties },
        { "vkGetPhysicalDeviceImageFormatProperties2", image_format_properties },
        { "vkCreateImage", create_image },
        { "vkGetImageDrmFormatModifierPropertiesEXT", image_modifier },
        { "vkGetImageSubresourceLayout", image_layout },
        { "vkGetMemoryFdKHR", export_memory },
        { "vkGetSemaphoreFdKHR", export_semaphore },
        { "vkImportSemaphoreFdKHR", import_semaphore },
        { "vkCreateSemaphore", create_semaphore },
        { "vkDestroySemaphore", destroy_semaphore },
        { "vkQueueSubmit2", submit },
    };
    for (size_t i = 0; i < sizeof(table) / sizeof(table[0]); i++)
        if (!strcmp(name, table[i].name)) return (PFN_vkVoidFunction)table[i].function;
    return NULL;
}

static VKAPI_ATTR PFN_vkVoidFunction VKAPI_CALL mock_device_proc(VkDevice owner, const char *name)
{
    PFN_vkVoidFunction found = replacement(name);
    return found ? found : device_proc(owner, name);
}

static VKAPI_ATTR PFN_vkVoidFunction VKAPI_CALL mock_instance_proc(VkInstance owner, const char *name)
{
    if (!strcmp(name, "vkGetDeviceProcAddr")) return (PFN_vkVoidFunction)mock_device_proc;
    PFN_vkVoidFunction found = replacement(name);
    return found ? found : instance_proc(owner, name);
}

/// FFmpeg's own device again, with the extensions that map pictures to DMA-BUFs.
static AVBufferRef *mock_device(const AVVulkanDeviceContext *real)
{
    static const char *const added[] = {
        VK_KHR_EXTERNAL_MEMORY_FD_EXTENSION_NAME, VK_EXT_EXTERNAL_MEMORY_DMA_BUF_EXTENSION_NAME,
        VK_EXT_IMAGE_DRM_FORMAT_MODIFIER_EXTENSION_NAME, VK_KHR_EXTERNAL_SEMAPHORE_FD_EXTENSION_NAME,
    };
    enum { ADDED = sizeof(added) / sizeof(added[0]) };
    instance_proc = real->get_proc_addr;
    instance = real->inst;
    device = real->act_dev;
    device_proc = REAL_INSTANCE(vkGetDeviceProcAddr);

    AVBufferRef *buffer = av_hwdevice_ctx_alloc(AV_HWDEVICE_TYPE_VULKAN);
    CHECK(buffer);
    AVVulkanDeviceContext *mock = ((AVHWDeviceContext *)buffer->data)->hwctx;
    const char **names = calloc(real->nb_enabled_dev_extensions + ADDED, sizeof(*names));
    CHECK(names);
    memcpy(names, real->enabled_dev_extensions, real->nb_enabled_dev_extensions * sizeof(*names));
    memcpy(names + real->nb_enabled_dev_extensions, added, sizeof(added));
    mock->get_proc_addr = mock_instance_proc;
    mock->inst = real->inst;
    mock->phys_dev = real->phys_dev;
    mock->act_dev = real->act_dev;
    mock->device_features = real->device_features;
    mock->enabled_inst_extensions = real->enabled_inst_extensions;
    mock->nb_enabled_inst_extensions = real->nb_enabled_inst_extensions;
    mock->enabled_dev_extensions = names;
    mock->nb_enabled_dev_extensions = real->nb_enabled_dev_extensions + ADDED;
    memcpy(mock->qf, real->qf, sizeof(mock->qf));
    mock->nb_qf = real->nb_qf;
    CHECK(av_hwdevice_ctx_init(buffer) >= 0);
    return buffer;
}

static AVFrame *picture(AVBufferRef *frames)
{
    AVFrame *frame = av_frame_alloc();
    CHECK(frame && av_hwframe_get_buffer(frames, frame, 0) >= 0);
    return frame;
}

static void map_and_unmap(const AVFrame *frame)
{
    AVFrame *mapping = av_frame_alloc();
    CHECK(mapping);
    mapping->format = AV_PIX_FMT_DRM_PRIME;
    CHECK(av_hwframe_map(mapping, frame, AV_HWFRAME_MAP_READ) >= 0);
    av_frame_free(&mapping);
}

int main(void)
{
    AVBufferRef *real = NULL;
    CHECK(av_hwdevice_ctx_create(&real, AV_HWDEVICE_TYPE_VULKAN, NULL, NULL, 0) >= 0);
    AVBufferRef *mock = mock_device(((AVHWDeviceContext *)real->data)->hwctx);

    AVBufferRef *frames = av_hwframe_ctx_alloc(mock);
    CHECK(frames);
    AVHWFramesContext *context = (AVHWFramesContext *)frames->data;
    uint64_t modifier = 0;
    VkImageDrmFormatModifierListCreateInfoEXT modifiers = {
        .sType = VK_STRUCTURE_TYPE_IMAGE_DRM_FORMAT_MODIFIER_LIST_CREATE_INFO_EXT,
        .drmFormatModifierCount = 1,
        .pDrmFormatModifiers = &modifier,
    };
    context->format = AV_PIX_FMT_VULKAN;
    context->sw_format = AV_PIX_FMT_BGRA;
    context->width = context->height = 64;
    AVVulkanFramesContext *vulkan = context->hwctx;
    vulkan->tiling = VK_IMAGE_TILING_DRM_FORMAT_MODIFIER_EXT;
    vulkan->create_pnext = &modifiers;
    // New pictures of a decoder change their layout in a command, which is where the old FFmpeg hung.
    vulkan->usage = VK_IMAGE_USAGE_VIDEO_DECODE_DST_BIT_KHR;
    CHECK(av_hwframe_ctx_init(frames) >= 0);

    AVFrame *held[8];
    for (int i = 0; i < 8; i++) {
        AVFrame *first = picture(frames);
        const uint8_t *image = first->data[0];
        map_and_unmap(first);
        av_frame_free(&first);
        held[i] = picture(frames);
        CHECK(held[i]->data[0] == image);
    }
    for (int i = 0; i < 8; i++) av_frame_free(&held[i]);
    CHECK(av_buffer_get_ref_count(frames) == 1);
    av_buffer_unref(&frames);
    av_buffer_unref(&mock);
    av_buffer_unref(&real);
    puts("pictures return to the pool after their mapping is gone");
    return 0;
}
