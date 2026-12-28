#include "streaming/rendering/WaylandHdrOutput.h"

#include <QGuiApplication>
#include <QMutex>
#include <QMutexLocker>
#include <QPlatformSurfaceEvent>
#include <QPointer>
#include <QScreen>
#include <QThread>
#include <QTimer>
#include <QWindow>
#include <cmath>
#include <vector>

#ifdef OPENNOW_WAYLAND_HDR
#include <QtGui/qguiapplication_platform.h>
#include <qpa/qplatformnativeinterface.h>
#include <unistd.h>
#include <wayland-client.h>
#include "color-management-v1-client-protocol.h"
#endif

struct WaylandHdrOutput::Private
{
    WaylandHdrOutput *q = nullptr;
    QPointer<QWindow> window;
    QPointer<QScreen> observedScreen;
    std::vector<QMetaObject::Connection> windowConnections;
    std::vector<QMetaObject::Connection> screenConnections;
    mutable QMutex mutex;
    State snapshot;
    quint64 generation = 0;
    bool queued = false;
    bool surfaceAlive = false;

    void invalidate()
    {
        observedScreen = eligibleScreen();
        ++generation;
        q->publish({});
        schedule();
    }

    void windowGeometryChanged()
    {
        if (eligibleScreen() != observedScreen) invalidate();
    }

    void schedule()
    {
        if (queued) return;
        queued = true;
        QTimer::singleShot(0, q, [this] {
            queued = false;
            refresh();
        });
    }

    QScreen *eligibleScreen() const
    {
        if (!window || !surfaceAlive || !window->isVisible()) return nullptr;
        auto *screen = window->screen();
        const QRect frame = window->frameGeometry();
        if (!screen || frame.isEmpty() || !screen->geometry().contains(frame)) return nullptr;
        if (!QGuiApplication::screens().contains(screen)) return nullptr;
        return screen;
    }

    void watchScreens()
    {
        for (const auto &connection : screenConnections) QObject::disconnect(connection);
        screenConnections.clear();
        for (auto *screen : QGuiApplication::screens()) {
            screenConnections.push_back(QObject::connect(screen, &QScreen::geometryChanged,
                q, [this] { invalidate(); }));
            screenConnections.push_back(QObject::connect(screen, &QScreen::physicalDotsPerInchChanged,
                q, [this] { invalidate(); }));
        }
        invalidate();
    }

#ifdef OPENNOW_WAYLAND_HDR
    wl_registry *registry = nullptr;
    wl_callback *sync = nullptr;
    wp_color_manager_v1 *manager = nullptr;
    wp_color_management_output_v1 *output = nullptr;
    wl_output *nativeOutput = nullptr;
    QPointer<QScreen> outputScreen;
    uint32_t managerName = 0;
    bool registryReady = false;
    bool managerReady = false;
    wp_image_description_v1 *description = nullptr;
    wp_image_description_info_v1 *information = nullptr;
    QTimer requestTimeout;
    quint64 requestGeneration = 0;
    Description metadata;

    static wl_display *display()
    {
        auto *native = qGuiApp->nativeInterface<QNativeInterface::QWaylandApplication>();
        return native ? native->display() : nullptr;
    }

    static wl_output *screenOutput(QScreen *screen)
    {
        auto *native = QGuiApplication::platformNativeInterface();
        return native && screen
            ? static_cast<wl_output *>(native->nativeResourceForScreen("output", screen)) : nullptr;
    }

    void clearOutput()
    {
        if (output) wp_color_management_output_v1_destroy(output);
        output = nullptr;
        nativeOutput = nullptr;
        outputScreen = nullptr;
    }

    void clearRequest()
    {
        requestTimeout.stop();
        if (information) wp_image_description_info_v1_destroy(information);
        if (description) wp_image_description_v1_destroy(description);
        information = nullptr;
        description = nullptr;
    }

    void finishRequest(bool complete)
    {
        const bool current = requestGeneration == generation;
        metadata.complete = complete;
        const bool validOutput = current && output && eligibleScreen() == outputScreen
            && screenOutput(outputScreen) == nativeOutput;
        const State result = validOutput ? stateForDescription(metadata) : State{};
        clearRequest();
        if (current) q->publish(result);
        else schedule();
    }

    static std::array<double, 8> chromaticities(int32_t r_x, int32_t r_y, int32_t g_x,
        int32_t g_y, int32_t b_x, int32_t b_y, int32_t w_x, int32_t w_y)
    {
        constexpr double scale = 1'000'000.0;
        return {double(r_x) / scale, double(r_y) / scale, double(g_x) / scale,
            double(g_y) / scale, double(b_x) / scale, double(b_y) / scale,
            double(w_x) / scale, double(w_y) / scale};
    }

    static void informationDone(void *data, wp_image_description_info_v1 *)
    {
        static_cast<Private *>(data)->finishRequest(true);
    }

    static void descriptionFailed(void *data, wp_image_description_v1 *, uint32_t, const char *)
    {
        static_cast<Private *>(data)->finishRequest(false);
    }

    static void descriptionReady(void *data, wp_image_description_v1 *, uint32_t)
    {
        auto *d = static_cast<Private *>(data);
        if (d->requestGeneration != d->generation) {
            d->finishRequest(false);
            return;
        }
        d->metadata.ready = true;
        static const wp_image_description_info_v1_listener listener{
            informationDone,
            [](void *data, wp_image_description_info_v1 *, int32_t fd, uint32_t) {
                close(fd);
                static_cast<Private *>(data)->metadata.icc = true;
            },
            [](void *data, wp_image_description_info_v1 *, int32_t r_x, int32_t r_y,
               int32_t g_x, int32_t g_y, int32_t b_x, int32_t b_y, int32_t w_x, int32_t w_y) {
                auto *d = static_cast<Private *>(data);
                d->metadata.primaries = true;
                d->metadata.primariesValue =
                    chromaticities(r_x, r_y, g_x, g_y, b_x, b_y, w_x, w_y);
            },
            [](void *, wp_image_description_info_v1 *, uint32_t) {},
            [](void *data, wp_image_description_info_v1 *, uint32_t) {
                static_cast<Private *>(data)->metadata.power = true;
            },
            [](void *data, wp_image_description_info_v1 *, uint32_t tf) {
                auto &value = static_cast<Private *>(data)->metadata;
                value.pq = tf == WP_COLOR_MANAGER_V1_TRANSFER_FUNCTION_ST2084_PQ;
                value.gamma22 = tf == WP_COLOR_MANAGER_V1_TRANSFER_FUNCTION_GAMMA22;
            },
            [](void *data, wp_image_description_info_v1 *, uint32_t min, uint32_t max, uint32_t ref) {
                auto *d = static_cast<Private *>(data);
                d->metadata.luminances = true;
                d->metadata.minimum = double(min) / 10000.0;
                d->metadata.maximum = max;
                d->metadata.white = ref;
            },
            [](void *data, wp_image_description_info_v1 *, int32_t r_x, int32_t r_y,
               int32_t g_x, int32_t g_y, int32_t b_x, int32_t b_y, int32_t w_x, int32_t w_y) {
                auto *d = static_cast<Private *>(data);
                d->metadata.targetPrimaries = true;
                d->metadata.targetPrimariesValue =
                    chromaticities(r_x, r_y, g_x, g_y, b_x, b_y, w_x, w_y);
            },
            [](void *data, wp_image_description_info_v1 *, uint32_t min, uint32_t max) {
                auto *d = static_cast<Private *>(data);
                d->metadata.targetLuminance = true;
                d->metadata.targetMinimum = double(min) / 10000.0;
                d->metadata.targetMaximum = max;
            },
            [](void *, wp_image_description_info_v1 *, uint32_t) {},
            [](void *, wp_image_description_info_v1 *, uint32_t) {}
        };
        d->information = wp_image_description_v1_get_information(d->description);
        wp_image_description_info_v1_add_listener(d->information, &listener, d);
        wl_display_flush(display());
    }

    static void global(void *data, wl_registry *registry, uint32_t name,
                       const char *interface, uint32_t)
    {
        auto *d = static_cast<Private *>(data);
        if (QByteArrayView(interface) != wp_color_manager_v1_interface.name || d->manager) return;
        static const wp_color_manager_v1_listener listener{
            [](void *, wp_color_manager_v1 *, uint32_t) {},
            [](void *, wp_color_manager_v1 *, uint32_t) {},
            [](void *, wp_color_manager_v1 *, uint32_t) {},
            [](void *, wp_color_manager_v1 *, uint32_t) {},
            [](void *data, wp_color_manager_v1 *) {
                auto *d = static_cast<Private *>(data);
                d->managerReady = true;
                d->invalidate();
            }
        };
        d->managerName = name;
        d->manager = static_cast<wp_color_manager_v1 *>(
            wl_registry_bind(registry, name, &wp_color_manager_v1_interface, 1));
        wp_color_manager_v1_add_listener(d->manager, &listener, d);
        d->invalidate();
    }

    static void globalRemoved(void *data, wl_registry *, uint32_t name)
    {
        auto *d = static_cast<Private *>(data);
        d->invalidate();
        d->clearOutput();
        if (name == d->managerName && d->manager) {
            wp_color_manager_v1_destroy(d->manager);
            d->manager = nullptr;
            d->managerName = 0;
            d->managerReady = false;
        }
    }
#endif

    void refresh()
    {
#ifdef OPENNOW_WAYLAND_HDR
        if (!registryReady || !managerReady || !manager) {
            clearOutput();
            q->publish({});
            return;
        }
        auto *screen = eligibleScreen();
        auto *native = screenOutput(screen);
        if (!native) {
            clearOutput();
            q->publish({});
            return;
        }
        if (outputScreen != screen || nativeOutput != native) {
            clearOutput();
            outputScreen = screen;
            nativeOutput = native;
            static const wp_color_management_output_v1_listener listener{
                [](void *data, wp_color_management_output_v1 *) {
                    static_cast<Private *>(data)->invalidate();
                }
            };
            output = wp_color_manager_v1_get_output(manager, native);
            wp_color_management_output_v1_add_listener(output, &listener, this);
        }
        if (description) return;
        requestGeneration = generation;
        metadata = {};
        static const wp_image_description_v1_listener listener{descriptionFailed, descriptionReady};
        description = wp_color_management_output_v1_get_image_description(output);
        wp_image_description_v1_add_listener(description, &listener, this);
        requestTimeout.start();
        wl_display_flush(display());
#endif
    }
};

WaylandHdrOutput::WaylandHdrOutput(QObject *parent)
    : QObject(parent), d(std::make_unique<Private>())
{
    Q_ASSERT(QThread::currentThread() == qGuiApp->thread());
    d->q = this;
    connect(qGuiApp, &QGuiApplication::screenAdded, this, [this] { d->watchScreens(); });
    connect(qGuiApp, &QGuiApplication::screenRemoved, this, [this] { d->watchScreens(); });
    d->watchScreens();
#ifdef OPENNOW_WAYLAND_HDR
    if (!QGuiApplication::platformName().startsWith(QStringLiteral("wayland"))) return;
    d->requestTimeout.setSingleShot(true);
    d->requestTimeout.setInterval(2500);
    connect(&d->requestTimeout, &QTimer::timeout, this, [this] {
        d->finishRequest(false);
        d->schedule();
    });
    auto *display = Private::display();
    if (!display) return;
    static const wl_registry_listener registryListener{Private::global, Private::globalRemoved};
    static const wl_callback_listener syncListener{
        [](void *data, wl_callback *callback, uint32_t) {
            auto *d = static_cast<Private *>(data);
            wl_callback_destroy(callback);
            d->sync = nullptr;
            d->registryReady = true;
            d->schedule();
        }
    };
    d->registry = wl_display_get_registry(display);
    wl_registry_add_listener(d->registry, &registryListener, d.get());
    d->sync = wl_display_sync(display);
    wl_callback_add_listener(d->sync, &syncListener, d.get());
    wl_display_flush(display);
#endif
}

WaylandHdrOutput::~WaylandHdrOutput()
{
    Q_ASSERT(QThread::currentThread() == thread());
    if (d->window) d->window->removeEventFilter(this);
#ifdef OPENNOW_WAYLAND_HDR
    d->clearRequest();
    d->clearOutput();
    if (d->sync) wl_callback_destroy(d->sync);
    if (d->manager) wp_color_manager_v1_destroy(d->manager);
    if (d->registry) wl_registry_destroy(d->registry);
#endif
}

void WaylandHdrOutput::attach(QWindow *window)
{
    Q_ASSERT(QThread::currentThread() == thread());
    if (d->window == window) return;
    if (d->window) d->window->removeEventFilter(this);
    for (const auto &connection : d->windowConnections) disconnect(connection);
    d->windowConnections.clear();
    d->window = window;
    d->surfaceAlive = window && window->handle();
    if (window) {
        window->installEventFilter(this);
        d->windowConnections.push_back(connect(window, &QWindow::screenChanged,
            this, [this] { d->invalidate(); }));
        d->windowConnections.push_back(connect(window, &QWindow::visibleChanged,
            this, [this] { d->invalidate(); }));
        d->windowConnections.push_back(connect(window, &QObject::destroyed, this, [this] {
            d->surfaceAlive = false;
            d->invalidate();
        }));
    }
    d->invalidate();
}

WaylandHdrOutput::State WaylandHdrOutput::state() const
{
    QMutexLocker lock(&d->mutex);
    return d->snapshot;
}

void WaylandHdrOutput::publish(State value)
{
    {
        QMutexLocker lock(&d->mutex);
        const auto &snapshot = d->snapshot;
        if (snapshot.supported == value.supported && snapshot.whiteNits == value.whiteNits
            && snapshot.targetLuminanceProvided == value.targetLuminanceProvided
            && snapshot.minimumNits == value.minimumNits && snapshot.maximumNits == value.maximumNits
            && snapshot.targetMinimumNits == value.targetMinimumNits
            && snapshot.targetMaximumNits == value.targetMaximumNits
            && snapshot.targetPrimaries == value.targetPrimaries)
            return;
        d->snapshot = value;
    }
    emit changed();
}

WaylandHdrOutput::State WaylandHdrOutput::stateForDescription(const Description &value)
{
    // KWin reports gamma 2.2 with headroom above the configured SDR white.
    const bool gammaWithHeadroom = value.gamma22 && value.maximum > value.white;
    if (!value.ready || !value.complete || !value.primaries || (!value.pq && !gammaWithHeadroom)
        || value.power || value.icc || !value.luminances || !std::isfinite(value.white)
        || value.white < 80.0 || !std::isfinite(value.minimum)
        || value.minimum < 0.0 || value.minimum >= value.white || !std::isfinite(value.maximum)
        || value.maximum < value.white || value.maximum > 10000.0)
        return {};
    State state;
    if (value.targetLuminance) {
        if (!std::isfinite(value.targetMinimum) || value.targetMinimum < 0.0
            || value.targetMinimum >= value.white || !std::isfinite(value.targetMaximum)
            || value.targetMaximum <= value.white || value.targetMaximum > 10000.0)
            return {};
        state.targetLuminanceProvided = true;
        state.targetMinimumNits = float(value.targetMinimum);
        state.targetMaximumNits = float(value.targetMaximum);
    } else if (value.maximum <= value.white) {
        return {};
    }
    const auto &primaries = value.targetPrimaries ? value.targetPrimariesValue : value.primariesValue;
    for (double coordinate : primaries)
        if (!std::isfinite(coordinate) || coordinate < 0.0 || coordinate > 1.0) return {};
    state.supported = true;
    state.whiteNits = float(value.white);
    state.minimumNits = float(value.minimum);
    state.maximumNits = float(value.maximum);
    state.targetPrimaries = primaries;
    return state;
}

bool WaylandHdrOutput::eventFilter(QObject *watched, QEvent *event)
{
    if (watched == d->window) {
        switch (event->type()) {
        case QEvent::PlatformSurface:
            d->surfaceAlive = static_cast<QPlatformSurfaceEvent *>(event)->surfaceEventType()
                == QPlatformSurfaceEvent::SurfaceCreated;
            d->invalidate();
            break;
        case QEvent::Move:
        case QEvent::Resize:
            d->windowGeometryChanged();
            break;
        case QEvent::Show:
        case QEvent::Hide:
        case QEvent::WindowStateChange:
        case QEvent::DevicePixelRatioChange:
            d->invalidate();
            break;
        default:
            break;
        }
    }
    return QObject::eventFilter(watched, event);
}
