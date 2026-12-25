#ifndef OPENNOW_STREAMER_FFI_H
#define OPENNOW_STREAMER_FFI_H

#include <stddef.h>
#include <stdbool.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define OPENNOW_STREAMER_FFI_ABI_VERSION 18u
#define OPENNOW_STREAMER_FRAME_TIMING_CAPTURE 1u
#define OPENNOW_STREAMER_FRAME_TIMING_PACED 2u
#define OPENNOW_STREAMER_FRAME_TIMING_PRESENTATION 4u

#define OPENNOW_STREAMER_PRESENTATION_VERSION 1u
#define OPENNOW_STREAMER_PRESENTATION_QT_QUEUED 1u
#define OPENNOW_STREAMER_PRESENTATION_PRESENT_RETURN 2u
#define OPENNOW_STREAMER_PRESENTATION_PLATFORM_PRESENTED 3u
#define OPENNOW_STREAMER_PRESENTATION_RENDER_DURATION 1u
#define OPENNOW_STREAMER_PRESENTATION_COMPLETION_DURATION 2u
#define OPENNOW_STREAMER_PRESENTATION_VSYNC_INTERVAL 4u
#define OPENNOW_STREAMER_PRESENTATION_COMPLETION_AGE 8u
#define OPENNOW_STREAMER_PRESENTATION_REQUIRED_FIELDS 15u
#define OPENNOW_STREAMER_GENERIC_HID_VERSION 1u
#define OPENNOW_STREAMER_EVENT_SESSION_TIMER "session-timer"
#define OPENNOW_STREAMER_EVENT_TEXT_INPUT_ERROR "text-input-error"
#define OPENNOW_STREAMER_TERMINATION_SOURCE_SERVER "nvst-server"
#define OPENNOW_STREAMER_TIMER_IDLE_WARNING 4u
#define OPENNOW_STREAMER_TIMER_IDLE_EXPIRY 5u
#define OPENNOW_STREAMER_MAX_TEXT_BYTES 65536u
#define OPENNOW_STREAMER_VULKAN_DEVICE_INFO_VERSION 1u
#define OPENNOW_STREAMER_GRAPHICS_CONTEXT_VERSION 3u
#define OPENNOW_STREAMER_RENDER_COMMAND_VERSION 3u

#define OPENNOW_STREAMER_GRAPHICS_API_D3D11 1u
#define OPENNOW_STREAMER_GRAPHICS_API_VULKAN 2u
#define OPENNOW_STREAMER_GRAPHICS_API_METAL 3u
#define OPENNOW_STREAMER_GRAPHICS_API_OPENGL 4u
#define OPENNOW_STREAMER_GRAPHICS_CAP_VULKAN_DMABUF_IMPORT 1u
#define OPENNOW_STREAMER_GRAPHICS_CAP_VULKAN_DMABUF_BUFFER_IMPORT 2u

#define OPENNOW_STREAMER_TEXTURE_FORMAT_RGBA8 1u
#define OPENNOW_STREAMER_TEXTURE_FORMAT_RGB10A2 2u
#define OPENNOW_STREAMER_TEXTURE_FORMAT_RGBA16F 3u

#define OPENNOW_STREAMER_COLOR_SPACE_SDR709 0u
#define OPENNOW_STREAMER_COLOR_SPACE_PQ2020 1u
#define OPENNOW_STREAMER_COLOR_SPACE_HLG2020 2u

#define OPENNOW_STREAMER_LOCAL_ACTION_GUIDE 1u
#define OPENNOW_STREAMER_LOCAL_ACTION_SCREENSHOT 2u
#define OPENNOW_STREAMER_LOCAL_ACTION_RECORDING_TOGGLE 3u

typedef struct OpenNowStreamer OpenNowStreamer;
typedef struct OpenNowStreamerFrame OpenNowStreamerFrame;
typedef struct OpenNowStreamerVulkanDevice OpenNowStreamerVulkanDevice;

typedef struct OpenNowGenericHidInterface {
    uint32_t version;
    size_t struct_size;
    uint8_t slot;
    uint8_t interface_number;
    uint16_t reserved;
    uint64_t incarnation;
    uint16_t vendor;
    uint16_t product;
    uint16_t revision;
    uint16_t reserved2;
    const uint8_t *descriptor;
    size_t descriptor_len;
} OpenNowGenericHidInterface;

typedef struct OpenNowGenericHidReport {
    uint32_t version;
    size_t struct_size;
    uint8_t slot;
    uint8_t interface_number;
    uint8_t operation;
    uint8_t error;
    uint64_t incarnation;
    const uint8_t *bytes;
    size_t byte_count;
} OpenNowGenericHidReport;

typedef struct OpenNowGenericHidOutput {
    uint32_t version;
    size_t struct_size;
    uint8_t slot;
    uint8_t interface_number;
    uint8_t operation;
    uint8_t reserved;
    uint64_t incarnation;
    size_t byte_count;
    uint8_t bytes[256];
} OpenNowGenericHidOutput;

typedef enum OpenNowGenericHidAdmissionState {
    OPENNOW_GENERIC_HID_PENDING = 0,
    OPENNOW_GENERIC_HID_ADMITTED = 1,
    OPENNOW_GENERIC_HID_DECLINED = 2
} OpenNowGenericHidAdmissionState;

typedef struct OpenNowGenericHidAdmission {
    uint8_t slot;
    uint8_t admission;
    uint8_t reserved[6];
    uint64_t incarnation;
} OpenNowGenericHidAdmission;

typedef struct OpenNowGenericHidAdmissions {
    uint32_t version;
    size_t struct_size;
    size_t count;
    OpenNowGenericHidAdmission devices[8];
} OpenNowGenericHidAdmissions;

typedef struct OpenNowStreamerVulkanDeviceInfo {
    uint32_t version;
    size_t struct_size;
    void *instance;
    void *physical_device;
    void *device;
    void *graphics_queue;
    uint32_t graphics_queue_family_index;
    uint32_t graphics_queue_index;
    uint32_t api_version;
} OpenNowStreamerVulkanDeviceInfo;

typedef void (*OpenNowStreamerCallback)(
    const uint8_t *bytes,
    size_t length,
    void *user_data);

typedef void (*OpenNowStreamerFrameAvailableCallback)(void *user_data);

typedef void (*OpenNowStreamerCursorCallback)(
    const uint8_t *start_id,
    size_t start_id_length,
    const uint8_t *bytes,
    size_t length,
    void *user_data);

typedef struct OpenNowStreamerConfig {
    uint32_t abi_version;
    size_t struct_size;
    size_t command_queue_capacity;
    size_t response_queue_capacity;
    size_t event_queue_capacity;
    size_t max_command_bytes;
    OpenNowStreamerCallback response_callback;
    OpenNowStreamerCallback event_callback;
    OpenNowStreamerFrameAvailableCallback frame_available_callback;
    OpenNowStreamerCursorCallback cursor_callback;
    void *user_data;
    const OpenNowStreamerVulkanDevice *vulkan_device;
    /* Packed Windows LUID bits. Zero selects the system default adapter. */
    uint64_t windows_adapter_luid;
} OpenNowStreamerConfig;

/*
 * Borrowed native objects from one live QRhi. The shell retains ownership.
 *
 * D3D11: device is ID3D11Device and queue is its immediate ID3D11DeviceContext.
 * Vulkan: instance, physical_device, device, queue, and queue_family_index are required.
 * enabled_capabilities describes support enabled on this logical device, not advertised by its
 * physical device. DMA-BUF import requires Vulkan 1.1 and enabled external-memory/fd/dma_buf/
 * drm_format_modifier extensions with their prerequisites. DMA-BUF buffer import instead requires
 * Vulkan 1.1 and enabled external-memory-fd, dma_buf, and queue_family_foreign extensions.
 * The image and buffer capability bits are independent. Unknown bits are rejected.
 * Metal: device is id<MTLDevice> and queue is id<MTLCommandQueue>.
 */
typedef struct OpenNowStreamerGraphicsContext {
    uint32_t version;
    size_t struct_size;
    uint32_t graphics_api;
    void *instance;
    void *physical_device;
    void *device;
    void *queue;
    uint32_t queue_family_index;
    uint32_t enabled_capabilities;
} OpenNowStreamerGraphicsContext;

/*
 * One shell-owned in-flight slot and the current QRhi native command buffer.
 * record_frame writes conversion/synchronization commands into this command stream; it never
 * creates, commits, submits, or waits for another command buffer.
 * Sharpness is 0..15 (default 10), denoise is 0..20 (default 0); both apply before MetalFX.
 */
typedef struct OpenNowStreamerRecordCommand {
    uint32_t version;
    size_t struct_size;
    void *command_buffer;
    uint32_t frame_slot;
    uint32_t upscale_width;
    uint32_t upscale_height;
    uint32_t upscale_sharpness;
    uint32_t upscale_denoise;
} OpenNowStreamerRecordCommand;

typedef struct OpenNowStreamerFrameInfo {
    uint32_t width;
    uint32_t height;
    uint64_t sequence;
    uint64_t presentation_time_ns;
    uint64_t sender_generation;
    uint64_t sender_scene_epoch;
    uint32_t sender_frame_index;
    uint32_t sender_timing_flags;
    uint32_t sender_capture_time_us;
    uint32_t sender_paced;
    uint64_t sender_presentation_time_us;
} OpenNowStreamerFrameInfo;

/*
 * One GPU texture populated by record_frame. texture_format identifies RGBA8, RGB10A2 or RGBA16F.
 * color_space identifies encoded SDR Rec.709, PQ Rec.2020 or HLG Rec.2020 RGB; it is independent
 * of texture precision. HDR is never published in RGBA8. On D3D
 * and Metal, resource is the native texture pointer encoded as uint64_t and resource_view is zero.
 * On Vulkan, resource is VkImage and resource_view is VkImageView. The producer owns both handles;
 * the frame token retains their backing slot until release.
 */
typedef struct OpenNowStreamerRecordedFrame {
    uint64_t resource;
    uint64_t resource_view;
    uint32_t graphics_api;
    uint32_t texture_format;
    uint32_t color_space;
    uint32_t width;
    uint32_t height;
    uint32_t frame_slot;
    uint64_t generation;
    uint64_t presentation_time_ns;
} OpenNowStreamerRecordedFrame;

typedef struct OpenNowStreamerPresentationConfig {
    uint32_t version;
    size_t struct_size;
    uint64_t generation;
    uint64_t scene_epoch;
    uint32_t active;
    uint32_t fps;
    uint32_t cloud_gsync;
    uint32_t feedback_mode;
    uint32_t sender_pacing;
} OpenNowStreamerPresentationConfig;

typedef struct OpenNowStreamerPresentationSample {
    uint32_t version;
    size_t struct_size;
    uint64_t generation;
    uint64_t scene_epoch;
    uint64_t presentation_time_ns;
    uint64_t render_duration_ns;
    uint64_t render_present_to_complete_ns;
    uint64_t completion_age_ns;
    uint64_t vsync_interval_ns;
    uint32_t completion_kind;
    uint32_t valid_fields;
} OpenNowStreamerPresentationSample;

#define OPENNOW_STREAMER_SDL_MAX_SOURCES 4u
#define OPENNOW_STREAMER_SONY_CONTACTS 2u
#define OPENNOW_STREAMER_SONY_SNAPSHOT_VERSION 1u

typedef struct OpenNowSdlDeviceClaim {
    uint8_t slot;
    uint8_t reserved[7];
    uint64_t incarnation;
    uint16_t vendor;
    uint16_t product;
} OpenNowSdlDeviceClaim;

typedef struct OpenNowSonySnapshot {
    uint32_t version;
    size_t struct_size;
    uint8_t slot;
    uint8_t touchpad_click;
    uint8_t reserved[2];
    uint64_t incarnation;
    uint16_t buttons;
    uint8_t left_trigger;
    uint8_t right_trigger;
    int16_t left_stick_x;
    int16_t left_stick_y;
    int16_t right_stick_x;
    int16_t right_stick_y;
    uint8_t contact_active[OPENNOW_STREAMER_SONY_CONTACTS];
    uint8_t reserved2[2];
    float contact_x[OPENNOW_STREAMER_SONY_CONTACTS];
    float contact_y[OPENNOW_STREAMER_SONY_CONTACTS];
    uint32_t reserved3;
    uint64_t observed_at_us;
} OpenNowSonySnapshot;

typedef enum OpenNowStreamerStatus {
    OPENNOW_STREAMER_OK = 0,
    OPENNOW_STREAMER_NULL_POINTER = 1,
    OPENNOW_STREAMER_INVALID_CONFIG = 2,
    OPENNOW_STREAMER_MESSAGE_TOO_LARGE = 3,
    OPENNOW_STREAMER_QUEUE_FULL = 4,
    OPENNOW_STREAMER_CLOSED = 5,
    OPENNOW_STREAMER_NO_FRAME = 6,
    OPENNOW_STREAMER_GRAPHICS_UNAVAILABLE = 7,
    OPENNOW_STREAMER_WRONG_THREAD = 8,
    OPENNOW_STREAMER_STALE_FRAME = 9,
    OPENNOW_STREAMER_RENDER_FAILED = 10,
    OPENNOW_STREAMER_SCENE_GRAPH_ACTIVE = 11,
    OPENNOW_STREAMER_FRAME_ALREADY_RECORDED = 12,
    OPENNOW_STREAMER_SONY_INACTIVE = 13,
    OPENNOW_STREAMER_SDL_CLAIM_REJECTED = 14,
    OPENNOW_STREAMER_GRAPHICS_UNSUPPORTED = 15,
    OPENNOW_STREAMER_PANIC = 255
} OpenNowStreamerStatus;

OpenNowStreamerStatus opennow_streamer_get_presentation_config(
    const OpenNowStreamer *handle,
    OpenNowStreamerPresentationConfig *output);

OpenNowStreamerStatus opennow_streamer_submit_presentation_sample(
    const OpenNowStreamer *handle,
    const OpenNowStreamerPresentationSample *sample);

OpenNowStreamerStatus opennow_streamer_create(
    const OpenNowStreamerConfig *config,
    OpenNowStreamer **output);

OpenNowStreamerStatus opennow_streamer_vulkan_device_create(
    OpenNowStreamerVulkanDevice **output);

OpenNowStreamerStatus opennow_streamer_vulkan_device_info(
    const OpenNowStreamerVulkanDevice *handle,
    OpenNowStreamerVulkanDeviceInfo *output);

OpenNowStreamerStatus opennow_streamer_vulkan_device_destroy(
    OpenNowStreamerVulkanDevice *handle);

/* Points the embedded file log at a UTF-8 path (rotating past 2 MiB).
 * The Qt shell passes its diagnostics native-streamer.log here so packaged
 * builds log the video pipeline without spawning the legacy child streamer.
 * Additive since ABI v3; safe to call more than once. Never fails streaming. */
OpenNowStreamerStatus opennow_streamer_set_log_file(const char *path);

OpenNowStreamerStatus opennow_streamer_send(
    const OpenNowStreamer *handle,
    const uint8_t *bytes,
    size_t length);

OpenNowStreamerStatus opennow_streamer_submit_key(
    const OpenNowStreamer *handle,
    uint16_t virtual_key,
    uint16_t modifiers,
    bool pressed);

/* Copies nonempty strict UTF-8 without NUL or a terminator (at most MAX_TEXT_BYTES).
 * OK admits the entire paste locally, not a remote delivery acknowledgement.
 * Requires active capture and negotiated session input. One paste may be in flight.
 * Invalid/empty: INVALID_CONFIG; oversize: MESSAGE_TOO_LARGE; null: NULL_POINTER;
 * inactive/unavailable: CLOSED; occupied/full capture queue: QUEUE_FULL.
 * Pending text is discarded when capture or session input becomes unavailable. */
OpenNowStreamerStatus opennow_streamer_submit_text(
    const OpenNowStreamer *handle,
    const uint8_t *text,
    size_t text_len);

OpenNowStreamerStatus opennow_streamer_submit_mouse_relative(
    const OpenNowStreamer *handle,
    int16_t delta_x,
    int16_t delta_y);

OpenNowStreamerStatus opennow_streamer_submit_mouse_absolute(
    const OpenNowStreamer *handle,
    uint16_t x,
    uint16_t y,
    uint16_t width,
    uint16_t height);

OpenNowStreamerStatus opennow_streamer_submit_mouse_button(
    const OpenNowStreamer *handle,
    uint8_t button,
    bool pressed);

OpenNowStreamerStatus opennow_streamer_submit_mouse_wheel(
    const OpenNowStreamer *handle,
    int16_t delta_x,
    int16_t delta_y);

OpenNowStreamerStatus opennow_streamer_submit_gamepad(
    const OpenNowStreamer *handle,
    uint8_t controller_id,
    uint16_t bitmap,
    uint16_t buttons,
    uint8_t left_trigger,
    uint8_t right_trigger,
    int16_t left_stick_x,
    int16_t left_stick_y,
    int16_t right_stick_x,
    int16_t right_stick_y);

OpenNowStreamerStatus opennow_streamer_replace_sdl_device_claims(
    const OpenNowStreamer *handle,
    const OpenNowSdlDeviceClaim *claims,
    size_t claim_count);

OpenNowStreamerStatus opennow_streamer_submit_sony_snapshot(
    const OpenNowStreamer *handle,
    const OpenNowSonySnapshot *snapshot);

OpenNowStreamerStatus opennow_streamer_replace_generic_hid_inventory(
    const OpenNowStreamer *handle,
    const OpenNowGenericHidInterface *interfaces,
    size_t count);

OpenNowStreamerStatus opennow_streamer_submit_generic_hid_report(
    const OpenNowStreamer *handle,
    const OpenNowGenericHidReport *report);

OpenNowStreamerStatus opennow_streamer_take_generic_hid_output(
    const OpenNowStreamer *handle,
    OpenNowGenericHidOutput *output);

OpenNowStreamerStatus opennow_streamer_get_generic_hid_admissions(
    const OpenNowStreamer *handle,
    OpenNowGenericHidAdmissions *admissions);

OpenNowStreamerStatus opennow_streamer_submit_local_action(
    const OpenNowStreamer *handle,
    uint32_t action);

OpenNowStreamerStatus opennow_streamer_set_capture_active(
    const OpenNowStreamer *handle,
    bool active,
    bool relative_mouse,
    uintptr_t window_handle,
    bool *raw_input_active);

OpenNowStreamerStatus opennow_streamer_set_graphics_context(
    const OpenNowStreamer *handle,
    const OpenNowStreamerGraphicsContext *context);

OpenNowStreamerStatus opennow_streamer_acquire_latest_frame(
    const OpenNowStreamer *handle,
    OpenNowStreamerFrame **output,
    OpenNowStreamerFrameInfo *info);

/*
 * Call after QRhi has opened its frame and supplied the native command buffer, but BEFORE
 * QQuickRhiItem begins its render pass. The conversion may open its own offscreen pass or encode
 * barriers, which is invalid inside the item's pass. After this returns, import/sample output's
 * GPU texture in the QQuickRhiItem pass on the same command stream.
 * Keep the frame token live through texture import. The D3D11 token retains a COM reference
 * even if the decoder is reset before the host has imported the resulting texture.
 */
OpenNowStreamerStatus opennow_streamer_record_frame(
    const OpenNowStreamer *handle,
    const OpenNowStreamerFrame *frame,
    const OpenNowStreamerRecordCommand *command,
    OpenNowStreamerRecordedFrame *output);

typedef struct OpenNowStreamerNv12Plane {
    int32_t fd;
    int32_t offset;
    int32_t pitch;
    uint64_t modifier;
} OpenNowStreamerNv12Plane;

typedef struct OpenNowStreamerNv12DmaBuf {
    OpenNowStreamerNv12Plane planes[2];
    uint32_t matrix; /* 0 = BT.601, 1 = BT.709, 2 = BT.2020 */
    uint32_t full_range;
    float chroma_offset[2];
} OpenNowStreamerNv12DmaBuf;

/* Plane FDs are borrowed until frame release. Call on the OpenGL render thread. */
OpenNowStreamerStatus opennow_streamer_frame_nv12_dmabuf_v1(
    const OpenNowStreamerFrame *frame, OpenNowStreamerNv12DmaBuf *output);

OpenNowStreamerStatus opennow_streamer_release_frame(OpenNowStreamerFrame *frame);

/*
 * Call from the render thread on session-generation changes and sceneGraphInvalidated/
 * releaseResources, after submitting/draining native commands and releasing frame tokens and Qt
 * imported wrappers. The borrowed device must still be live. RENDER_FAILED still invalidates the
 * context; WRONG_THREAD does not. Retained decoder/publisher references may outlive this call.
 */
OpenNowStreamerStatus opennow_streamer_scene_graph_shutdown(
    const OpenNowStreamer *handle);

OpenNowStreamerStatus opennow_streamer_destroy(OpenNowStreamer *handle);

#ifdef __cplusplus
}
#endif

#endif
