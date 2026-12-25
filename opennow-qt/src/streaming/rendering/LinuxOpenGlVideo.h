#pragma once

#include <QtGlobal>
#include <QtGui/qtguiglobal.h>

#if defined(Q_OS_LINUX) && QT_CONFIG(opengl) && __has_include(<EGL/eglext.h>)
#define OPENNOW_LINUX_OPENGL_VIDEO 1

#include "opennow_streamer_ffi.h"

#include <QDebug>
#include <QLibrary>
#include <QOffscreenSurface>
#include <QOpenGLContext>
#include <QOpenGLExtraFunctions>
#include <QSize>
#include <QPointer>
#include <array>
#include <utility>
#include <EGL/egl.h>
#include <EGL/eglext.h>

// Owned by the scene-graph render callback. EGL imports borrow the decoder
// surface until the conversion fence completes. QRhi samples the RGBA target
// on the same context after the conversion.
class LinuxOpenGlVideo final
{
public:
    static bool isAvailable()
    {
        QOpenGLContext context;
        if (!context.create()) return false;
        QOffscreenSurface surface;
        surface.setFormat(context.format());
        surface.create();
        if (!surface.isValid() || !context.makeCurrent(&surface)) return false;
        LinuxOpenGlVideo probe;
        const bool available = probe.initializeInterop();
        context.doneCurrent();
        return available;
    }

    bool initialize()
    {
        if (!initializeInterop()) return false;
        qInfo("Linux OpenGL video renderer: %s", m_gl->glGetString(GL_RENDERER));
        return createProgram();
    }

    OpenNowStreamerStatus convert(OpenNowStreamerFrame *&frame,
        const OpenNowStreamerFrameInfo &info, OpenNowStreamerRecordedFrame &recorded)
    {
        Flight *free = nullptr;
        for (auto &flight : m_flights) {
            if (flight.fence) {
                const auto status = m_gl->glClientWaitSync(flight.fence, 0, 0);
                if (status == GL_WAIT_FAILED) return OPENNOW_STREAMER_GRAPHICS_UNAVAILABLE;
                if (status == GL_ALREADY_SIGNALED || status == GL_CONDITION_SATISFIED)
                    release(flight);
            }
            if (!flight.fence) free = &flight;
        }
        if (!free) return OPENNOW_STREAMER_NO_FRAME;

        OpenNowStreamerNv12DmaBuf descriptor{};
        const auto status = opennow_streamer_frame_nv12_dmabuf_v1(frame, &descriptor);
        if (status != OPENNOW_STREAMER_OK) return status;
        const QSize size(int(info.width), int(info.height));
        if (size.isEmpty() || info.width > 16384 || info.height > 16384)
            return OPENNOW_STREAMER_GRAPHICS_UNSUPPORTED;

        m_gl->glGenTextures(2, free->planes.data());
        const QSize chroma((size.width() + 1) / 2, (size.height() + 1) / 2);
        constexpr EGLAttrib drmR8 = 0x20203852;   // DRM fourcc "R8  "
        constexpr EGLAttrib drmGr88 = 0x38385247; // DRM fourcc "GR88"
        if (!importPlane(free->planes[0], descriptor.planes[0], size, drmR8)
                || !importPlane(free->planes[1], descriptor.planes[1], chroma, drmGr88)) {
            release(*free);
            return OPENNOW_STREAMER_GRAPHICS_UNSUPPORTED;
        }

        GLint drawFramebuffer = 0;
        m_gl->glGetIntegerv(GL_DRAW_FRAMEBUFFER_BINDING, &drawFramebuffer);
        m_gl->glBindFramebuffer(GL_DRAW_FRAMEBUFFER, m_fbo);
        if (size != m_size) {
            GLuint target = 0;
            m_gl->glGenTextures(1, &target);
            m_gl->glBindTexture(GL_TEXTURE_2D, target);
            GLint unpackBuffer = 0;
            m_gl->glGetIntegerv(GL_PIXEL_UNPACK_BUFFER_BINDING, &unpackBuffer);
            m_gl->glBindBuffer(GL_PIXEL_UNPACK_BUFFER, 0);
            m_gl->glTexImage2D(GL_TEXTURE_2D, 0, GL_RGBA8, size.width(), size.height(), 0,
                               GL_RGBA, GL_UNSIGNED_BYTE, nullptr);
            m_gl->glBindBuffer(GL_PIXEL_UNPACK_BUFFER, GLuint(unpackBuffer));
            m_gl->glFramebufferTexture2D(GL_DRAW_FRAMEBUFFER, GL_COLOR_ATTACHMENT0,
                                         GL_TEXTURE_2D, target, 0);
            if (m_gl->glCheckFramebufferStatus(GL_DRAW_FRAMEBUFFER) != GL_FRAMEBUFFER_COMPLETE) {
                m_gl->glDeleteTextures(1, &target);
                m_gl->glBindFramebuffer(GL_DRAW_FRAMEBUFFER, GLuint(drawFramebuffer));
                release(*free);
                return OPENNOW_STREAMER_GRAPHICS_UNAVAILABLE;
            }
            m_gl->glDeleteTextures(1, &m_target);
            m_target = target;
            m_size = size;
        }
        draw(*free, descriptor);
        m_gl->glBindFramebuffer(GL_DRAW_FRAMEBUFFER, GLuint(drawFramebuffer));
        free->frame = std::exchange(frame, nullptr);
        free->fence = m_gl->glFenceSync(GL_SYNC_GPU_COMMANDS_COMPLETE, 0);
        if (!free->fence) {
            m_gl->glFinish();
            release(*free);
            return OPENNOW_STREAMER_GRAPHICS_UNAVAILABLE;
        }

        recorded.resource = m_target;
        recorded.graphics_api = OPENNOW_STREAMER_GRAPHICS_API_OPENGL;
        recorded.texture_format = OPENNOW_STREAMER_TEXTURE_FORMAT_RGBA8;
        recorded.color_space = OPENNOW_STREAMER_COLOR_SPACE_SDR709;
        recorded.width = info.width;
        recorded.height = info.height;
        recorded.presentation_time_ns = info.presentation_time_ns;
        return OPENNOW_STREAMER_OK;
    }

    void reset()
    {
        // The owner drains QRhi first. If the context was lost, its GL objects
        // are already invalid and only decoder tokens need releasing.
        const bool current = m_gl && m_context && QOpenGLContext::currentContext() == m_context;
        if (current) {
            for (auto &flight : m_flights) release(flight);
            m_gl->glDeleteTextures(1, &m_target);
            m_gl->glDeleteFramebuffers(1, &m_fbo);
            m_gl->glDeleteVertexArrays(1, &m_vao);
            if (m_program) m_gl->glDeleteProgram(m_program);
        } else {
            for (auto &flight : m_flights) {
                if (flight.frame) opennow_streamer_release_frame(flight.frame);
                flight = {};
            }
        }
        m_context = nullptr;
        m_gl = nullptr;
        m_target = m_fbo = m_vao = m_program = 0;
        m_size = {};
    }

private:
    struct Flight {
        GLsync fence = nullptr;
        std::array<GLuint, 2> planes{};
        OpenNowStreamerFrame *frame = nullptr;
    };
    using ImageTarget = void (QOPENGLF_APIENTRYP)(GLenum, void *);

    bool initializeInterop()
    {
        m_context = QOpenGLContext::currentContext();
        if (!m_context) return false;
        m_gl = m_context->extraFunctions();
        const auto currentDisplay = resolve<decltype(&eglGetCurrentDisplay)>("eglGetCurrentDisplay");
        const auto queryString = resolve<decltype(&eglQueryString)>("eglQueryString");
        m_createImage = resolve<PFNEGLCREATEIMAGEPROC>("eglCreateImage");
        m_destroyImage = resolve<PFNEGLDESTROYIMAGEPROC>("eglDestroyImage");
        m_imageTarget = reinterpret_cast<ImageTarget>(
            m_context->getProcAddress("glEGLImageTargetTexture2DOES"));
        if (!currentDisplay || !queryString || !m_createImage || !m_destroyImage || !m_imageTarget)
            return false;
        m_display = currentDisplay();
        const auto *extensions = m_display != EGL_NO_DISPLAY
            ? queryString(m_display, EGL_EXTENSIONS) : nullptr;
        const auto available = QByteArray(extensions).split(' ');
        m_modifiers = available.contains("EGL_EXT_image_dma_buf_import_modifiers");
        const auto *renderer = reinterpret_cast<const char *>(m_gl->glGetString(GL_RENDERER));
        if (!available.contains("EGL_EXT_image_dma_buf_import") || !renderer
                || QByteArray(renderer).contains("llvmpipe") || QByteArray(renderer).contains("softpipe"))
            return false;
        const auto version = m_context->format().version();
        return version >= (m_context->isOpenGLES() ? std::pair{3, 0} : std::pair{3, 3});
    }

    template <typename T> T resolve(const char *symbol)
    {
        return reinterpret_cast<T>(m_egl.resolve(symbol));
    }

    void release(Flight &flight)
    {
        if (flight.fence) m_gl->glDeleteSync(flight.fence);
        m_gl->glDeleteTextures(2, flight.planes.data());
        if (flight.frame) opennow_streamer_release_frame(flight.frame);
        flight = {};
    }

    bool importPlane(GLuint texture, const OpenNowStreamerNv12Plane &plane,
                     QSize size, EGLAttrib fourcc)
    {
        // DRM_FORMAT_MOD_INVALID permits the driver to infer the layout.
        constexpr uint64_t invalidModifier = 0x00ffffffffffffffULL;
        const bool explicitModifier = plane.modifier != invalidModifier;
        if (!m_modifiers && explicitModifier && plane.modifier != 0) return false;
        EGLAttrib attributes[] = {
            EGL_WIDTH, size.width(), EGL_HEIGHT, size.height(),
            EGL_LINUX_DRM_FOURCC_EXT, fourcc,
            EGL_DMA_BUF_PLANE0_FD_EXT, plane.fd,
            EGL_DMA_BUF_PLANE0_OFFSET_EXT, plane.offset,
            EGL_DMA_BUF_PLANE0_PITCH_EXT, plane.pitch,
            EGL_NONE, EGL_NONE, EGL_NONE, EGL_NONE, EGL_NONE
        };
        if (m_modifiers && explicitModifier) {
            attributes[12] = EGL_DMA_BUF_PLANE0_MODIFIER_LO_EXT;
            attributes[13] = uint32_t(plane.modifier);
            attributes[14] = EGL_DMA_BUF_PLANE0_MODIFIER_HI_EXT;
            attributes[15] = uint32_t(plane.modifier >> 32);
        }
        const auto image = m_createImage(m_display, EGL_NO_CONTEXT,
                                         EGL_LINUX_DMA_BUF_EXT, nullptr, attributes);
        if (image == EGL_NO_IMAGE) {
            const auto error = resolve<decltype(&eglGetError)>("eglGetError");
            qWarning("EGL video import failed: fourcc=%x offset=%d pitch=%d modifier=%llx error=%x",
                     unsigned(fourcc), plane.offset, plane.pitch,
                     static_cast<unsigned long long>(plane.modifier), error ? error() : 0);
            return false;
        }
        m_gl->glBindTexture(GL_TEXTURE_2D, texture);
        m_imageTarget(GL_TEXTURE_2D, image);
        m_destroyImage(m_display, image);
        m_gl->glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
        m_gl->glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);
        m_gl->glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
        m_gl->glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
        return m_gl->glGetError() == GL_NO_ERROR;
    }

    bool createProgram()
    {
        const auto prefix = m_context->isOpenGLES() ? "#version 300 es\nprecision highp float;\n"
                                                    : "#version 330 core\n";
        const char *vertex = R"(
            out vec2 uv;
            void main() {
                uv = vec2((gl_VertexID << 1) & 2, gl_VertexID & 2);
                gl_Position = vec4(uv * 2.0 - 1.0, 0.0, 1.0);
            })";
        const char *fragment = R"(
            in vec2 uv;
            out vec4 pixel;
            uniform sampler2D luma;
            uniform sampler2D chroma;
            uniform vec2 chromaOffset;
            uniform vec2 coefficients;
            uniform bool fullRange;
            void main() {
                float y = texture(luma, uv).r;
                vec2 c = texture(chroma, uv + chromaOffset).rg - vec2(128.0 / 255.0);
                if (!fullRange) {
                    y = (y - 16.0 / 255.0) * (255.0 / 219.0);
                    c *= 255.0 / 224.0;
                }
                float r = y + 2.0 * (1.0 - coefficients.x) * c.y;
                float b = y + 2.0 * (1.0 - coefficients.y) * c.x;
                float g = (y - dot(coefficients, vec2(r, b))) /
                          (1.0 - coefficients.x - coefficients.y);
                pixel = vec4(r, g, b, 1.0);
            })";
        m_program = m_gl->glCreateProgram();
        const auto compile = [&](GLenum type, const char *body) {
            const auto shader = m_gl->glCreateShader(type);
            const char *sources[] = {prefix, body};
            m_gl->glShaderSource(shader, 2, sources, nullptr);
            m_gl->glCompileShader(shader);
            m_gl->glAttachShader(m_program, shader);
            m_gl->glDeleteShader(shader);
        };
        compile(GL_VERTEX_SHADER, vertex);
        compile(GL_FRAGMENT_SHADER, fragment);
        m_gl->glLinkProgram(m_program);
        GLint linked = 0;
        m_gl->glGetProgramiv(m_program, GL_LINK_STATUS, &linked);
        if (!linked) {
            char log[512]{};
            m_gl->glGetProgramInfoLog(m_program, sizeof(log), nullptr, log);
            qWarning("OpenGL video shader link failed: %s", log);
            return false;
        }
        m_gl->glUseProgram(m_program);
        m_gl->glUniform1i(m_gl->glGetUniformLocation(m_program, "luma"), 0);
        m_gl->glUniform1i(m_gl->glGetUniformLocation(m_program, "chroma"), 1);
        m_chromaOffset = m_gl->glGetUniformLocation(m_program, "chromaOffset");
        m_coefficients = m_gl->glGetUniformLocation(m_program, "coefficients");
        m_fullRange = m_gl->glGetUniformLocation(m_program, "fullRange");
        m_gl->glGenFramebuffers(1, &m_fbo);
        m_gl->glGenVertexArrays(1, &m_vao);
        return true;
    }

    void draw(const Flight &flight, const OpenNowStreamerNv12DmaBuf &descriptor)
    {
        constexpr float coefficients[][2] = {{0.299f, 0.114f}, {0.2126f, 0.0722f},
                                              {0.2627f, 0.0593f}};
        m_gl->glUseProgram(m_program);
        m_gl->glUniform2fv(m_coefficients, 1, coefficients[descriptor.matrix]);
        m_gl->glUniform2fv(m_chromaOffset, 1, descriptor.chroma_offset);
        m_gl->glUniform1i(m_fullRange, descriptor.full_range);
        m_gl->glActiveTexture(GL_TEXTURE0);
        m_gl->glBindTexture(GL_TEXTURE_2D, flight.planes[0]);
        m_gl->glBindSampler(0, 0);
        m_gl->glActiveTexture(GL_TEXTURE1);
        m_gl->glBindTexture(GL_TEXTURE_2D, flight.planes[1]);
        m_gl->glBindSampler(1, 0);
        m_gl->glDisable(GL_BLEND);
        m_gl->glDisable(GL_CULL_FACE);
        m_gl->glDisable(GL_DEPTH_TEST);
        m_gl->glDisable(GL_STENCIL_TEST);
        m_gl->glDisable(GL_SCISSOR_TEST);
        m_gl->glColorMask(GL_TRUE, GL_TRUE, GL_TRUE, GL_TRUE);
        m_gl->glViewport(0, 0, m_size.width(), m_size.height());
        m_gl->glBindVertexArray(m_vao);
        m_gl->glDrawArrays(GL_TRIANGLES, 0, 3);
        m_gl->glBindVertexArray(0);
        m_gl->glActiveTexture(GL_TEXTURE0);
    }

    QLibrary m_egl{QStringLiteral("EGL"), 1};
    QPointer<QOpenGLContext> m_context;
    QOpenGLExtraFunctions *m_gl = nullptr;
    EGLDisplay m_display = EGL_NO_DISPLAY;
    PFNEGLCREATEIMAGEPROC m_createImage = nullptr;
    PFNEGLDESTROYIMAGEPROC m_destroyImage = nullptr;
    ImageTarget m_imageTarget = nullptr;
    bool m_modifiers = false;
    GLuint m_program = 0, m_fbo = 0, m_vao = 0, m_target = 0;
    GLint m_coefficients = -1, m_chromaOffset = -1, m_fullRange = -1;
    QSize m_size;
    std::array<Flight, 3> m_flights{};
};
#endif
