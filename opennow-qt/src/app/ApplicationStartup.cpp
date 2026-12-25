#include "app/AppController.h"
#include "app/ApplicationIcon.h"
#include "app/platform/GraphicsDeviceSelection.h"
#include "app/platform/WindowTheme.h"
#include "acceptance/AcceptanceSession.h"
#include "acceptance/FixtureNetwork.h"
#include "app/ApplicationStartup.h"
#include "app/platform/MacAwdlController.h"
#include "input/ControllerInput.h"
#include "input/SteamLayoutLibrary.h"
#include "input/SteamLayoutSearch.h"
#include "core/CoreClient.h"
#include "input/InputModeTracker.h"
#include "input/SonySnapshotWire.h"
#include "input/WindowWheelRegion.h"
#include "localization/Localization.h"
#include "streaming/rendering/LinuxVulkanGraphics.h"
#include "streaming/rendering/LinuxOpenGlVideo.h"
#include "streaming/rendering/HdrOutput.h"
#include "streaming/rendering/HdrChromeEffect.h"
#include "streaming/rendering/FrameGenerationBenchmark.h"
#include "streaming/rendering/StreamPresentation.h"
#ifdef OPENNOW_EMBEDDED_STREAMER
#include "streaming/NativeStreamRuntime.h"
#endif
#include "app/SingleInstance.h"
#include "streaming/StreamVideoItem.h"
#include "media/ThumbnailGenerator.h"

#include <limits>
#include <memory>
#include <QGuiApplication>
#include <QIcon>
#include <QElapsedTimer>
#include <QTimer>
#include <QFont>
#include <QFontDatabase>
#include <QQmlApplicationEngine>
#include <QQmlContext>
#include <QQuickStyle>
#include <QDir>
#include <QFileInfo>
#include <QQuickWindow>
#include <QSGRendererInterface>
#include <QFileOpenEvent>
#include <QProcess>
#include <QPointer>

#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <optional>
#include <thread>

#ifdef Q_OS_WIN
#include "diagnostics/WindowsCrashDiagnostics.h"
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#endif

using namespace Qt::StringLiterals;

namespace {
constexpr auto TeardownDeadline = std::chrono::seconds(10);

void armTeardownDeadline(int exitCode)
{
    std::thread([exitCode] {
        std::this_thread::sleep_for(TeardownDeadline);
        qWarning("OpenNOW did not finish shutting down within %d seconds; terminating",
                 int(TeardownDeadline.count()));
#ifdef Q_OS_WIN
        TerminateProcess(GetCurrentProcess(), UINT(exitCode));
#endif
        std::_Exit(exitCode);
    }).detach();
}

class FileOpenFilter final : public QObject
{
public:
    explicit FileOpenFilter(AppController *controller)
        : m_controller(controller)
    {
    }

protected:
    bool eventFilter(QObject *watched, QEvent *event) override
    {
        if (event->type() != QEvent::FileOpen) {
            return QObject::eventFilter(watched, event);
        }
        const auto *openEvent = static_cast<QFileOpenEvent *>(event);
        if (!openEvent->url().isValid()) return false;
        const auto handled = m_controller->handleArguments(
            {QCoreApplication::applicationFilePath(), openEvent->url().toString()});
        if (handled) m_controller->activateWindow();
        return handled;
    }

private:
    AppController *m_controller;
};
}

static int runApplicationSession(int argc, char *argv[], QString &restartExecutable)
{
#ifdef Q_OS_WIN
    if (!qEnvironmentVariableIsSet("QT_D3D_NO_VBLANK_THREAD"))
        qputenv("QT_D3D_NO_VBLANK_THREAD", "1");
    if (!qEnvironmentVariableIsSet("QT_QPA_UPDATE_IDLE_TIME"))
        qputenv("QT_QPA_UPDATE_IDLE_TIME", "0");
    // Lowering the limit on a live swapchain leaves the spare slot in its waitable object,
    // so every stream frame would still queue for one extra refresh.
    if (!qEnvironmentVariableIsSet("QT_D3D_MAX_FRAME_LATENCY"))
        qputenv("QT_D3D_MAX_FRAME_LATENCY", "1");
    // The first SoundEffect makes Qt keep a silent stream open at the smallest audio period
    // the device offers. Windows holds the processor at boost speed for as long as it runs.
    if (!qEnvironmentVariableIsSet("QT_DISABLE_AUDIO_PREPARE"))
        qputenv("QT_DISABLE_AUDIO_PREPARE", "1");
#endif
    qputenv("QT_TLS_BACKEND", "schannel");
    QElapsedTimer startupTimer;
    startupTimer.start();
    QGuiApplication::setApplicationName(u"OpenNOW"_s);
    QGuiApplication::setOrganizationName(u"OpenCloudGaming"_s);
    QGuiApplication::setOrganizationDomain(u"opennow.app"_s);
    QGuiApplication::setApplicationVersion(QString::fromLatin1(OPENNOW_VERSION));
    for (int index = 1; index < argc; ++index) {
        if (QString::fromLocal8Bit(argv[index]) != u"--request-quit"_s) continue;
        QCoreApplication requestApplication(argc, argv);
        if (requestApplication.arguments().size() != 2) return EXIT_FAILURE;
        const auto result = SingleInstance::requestQuit();
        if (result == EXIT_SUCCESS) std::puts("opennow-quit-complete");
        return result;
    }
#ifdef Q_OS_WIN
    QQuickWindow::setDefaultAlphaBuffer(false);
#else
    QQuickWindow::setDefaultAlphaBuffer(true);
#endif
    QQuickWindow::setTextRenderType(QQuickWindow::QtTextRendering);
#if defined(Q_OS_WIN)
    QQuickWindow::setGraphicsApi(QSGRendererInterface::Direct3D11);
#elif defined(Q_OS_MACOS)
    QQuickWindow::setGraphicsApi(QSGRendererInterface::Metal);
#elif defined(Q_OS_LINUX) || (defined(Q_OS_FREEBSD) && QT_CONFIG(vulkan))
    // FreeBSD keeps Qt's default API when Qt was built without Vulkan, instead of selecting a
    // renderer that does not exist. NO_SOFT_RENDERING still rejects such a build below.
    QQuickWindow::setGraphicsApi(QSGRendererInterface::Vulkan);
#endif
    QQuickStyle::setStyle(u"Basic"_s);

    QGuiApplication application(argc, argv);
#if defined(OPENNOW_LINUX_OPENGL_VIDEO) && !defined(NO_SOFT_RENDERING)
    if (QGuiApplication::platformName() == u"xcb"_s
            || QGuiApplication::platformName().startsWith(u"wayland"_s)) {
        bool hardwareVulkan = false;
#if QT_CONFIG(vulkan) && __has_include(<vulkan/vulkan.h>)
        QVulkanInstance probe;
        if (probe.create()) {
            auto enumerate = reinterpret_cast<PFN_vkEnumeratePhysicalDevices>(
                probe.getInstanceProcAddr("vkEnumeratePhysicalDevices"));
            uint32_t count = 0;
            if (enumerate && enumerate(probe.vkInstance(), &count, nullptr) == VK_SUCCESS) {
                QList<VkPhysicalDevice> devices(count);
                if (enumerate(probe.vkInstance(), &count, devices.data()) == VK_SUCCESS) {
                    for (uint32_t i = 0; i < count; ++i) {
                        VkPhysicalDeviceProperties properties{};
                        probe.functions()->vkGetPhysicalDeviceProperties(devices[i], &properties);
                        if (properties.deviceType != VK_PHYSICAL_DEVICE_TYPE_CPU)
                            hardwareVulkan = true;
                    }
                }
            }
        }
#endif
        if (!hardwareVulkan) {
            if (QGuiApplication::platformName() == u"xcb"_s
                    && !qEnvironmentVariableIsSet("QT_XCB_GL_INTEGRATION"))
                qputenv("QT_XCB_GL_INTEGRATION", "xcb_egl");
            if (LinuxOpenGlVideo::isAvailable()) {
                QQuickWindow::setGraphicsApi(QSGRendererInterface::OpenGL);
                qInfo("Hardware Vulkan unavailable. Using OpenGL for video presentation.");
            }
        }
    }
#endif
#if (defined(Q_OS_LINUX) || defined(Q_OS_FREEBSD)) && defined(NO_SOFT_RENDERING)
#if !QT_CONFIG(vulkan) || !__has_include(<vulkan/vulkan.h>)
    qCritical("NO_SOFT_RENDERING requires a Qt build with Vulkan support.");
    return EXIT_FAILURE;
#endif
#endif
#if defined(Q_OS_FREEBSD) && !(QT_CONFIG(vulkan) && __has_include(<vulkan/vulkan.h>))
    // Embedded video is presented through Qt's Vulkan device and Qt's default OpenGL backend
    // cannot present it, so refuse to start instead of failing every stream session.
    qCritical("OpenNOW on FreeBSD requires a Qt build with Vulkan support. Rebuild Qt (qt6-base) "
              "with Vulkan enabled.");
    return EXIT_FAILURE;
#endif
    const int flyHighSelfTest = application.arguments().indexOf(u"--flyhigh-selftest"_s);
    if (flyHighSelfTest >= 0 && flyHighSelfTest + 1 < application.arguments().size())
        return FrameGenerationBenchmark::flyHighSelfTest(application.arguments().at(flyHighSelfTest + 1));
    QGuiApplication::setDesktopFileName(u"io.github.opencloudgaming.OpenNOW"_s);
#ifndef Q_OS_MACOS
    // On macOS, Cocoa must resolve the bundle's appearance-aware icon.
    QGuiApplication::setWindowIcon(applicationWindowIcon());
#endif
#if (defined(Q_OS_LINUX) || defined(Q_OS_FREEBSD)) && QT_CONFIG(vulkan) && __has_include(<vulkan/vulkan.h>)
    LinuxVulkanGraphics::requestDeviceExtensions();
#endif
    registerStreamVideoItemQmlType();
    qSetMessagePattern(u"%{time yyyy-MM-ddTHH:mm:ss.zzz} %{type} %{category}: %{message}"_s);
    const QStringList bundledFonts = {
        u":/qt/qml/OpenNOW/res/fonts/Nunito-Variable.ttf"_s,
        u":/qt/qml/OpenNOW/res/fonts/IBMPlexMono-Regular.ttf"_s,
        u":/qt/qml/OpenNOW/res/fonts/IBMPlexMono-Medium.ttf"_s,
        u":/qt/qml/OpenNOW/res/fonts/IBMPlexMono-Bold.ttf"_s,
    };
    for (const auto &fontPath : bundledFonts) {
        if (QFontDatabase::addApplicationFont(fontPath) == -1)
            qWarning("Could not load bundled font %s", qUtf8Printable(fontPath));
    }
#ifdef Q_OS_WIN
    // Nunito has no Hangul glyphs. Prefer the bundled Korean face over the
    // Windows system fallback, including when the shell language is not Korean.
    const int koreanFontId = QFontDatabase::addApplicationFont(
        u":/qt/qml/OpenNOW/res/fonts/NotoSansKR-Variable.ttf"_s);
    if (koreanFontId == -1) {
        qWarning("Could not load bundled Noto Sans KR font");
    } else {
        // The variable font also exposes named weight families (Thin, Black,
        // etc.). Use the main family so Qt can match each requested weight.
        QFontDatabase::addApplicationFallbackFontFamily(QChar::Script_Hangul,
                                                       QStringLiteral("Noto Sans KR"));
    }
#endif
    QFont applicationFont(QStringLiteral("Nunito"));
    applicationFont.setHintingPreference(QFont::PreferNoHinting);
    applicationFont.setStyleStrategy(QFont::PreferAntialias);
    application.setFont(applicationFont);
    const auto arguments = application.arguments();
    SingleInstance singleInstance;
    if (!arguments.contains(u"--allow-multiple-instances"_s)) {
        const auto acquisition = singleInstance.acquire(arguments);
        if (acquisition == SingleInstance::Acquisition::Forwarded) return EXIT_SUCCESS;
        if (acquisition == SingleInstance::Acquisition::Failed) return EXIT_FAILURE;
    }
#ifdef Q_OS_WIN
    installWindowsCrashDiagnostics();
    qInfo("OpenNOW %s started (PID %lu)", OPENNOW_VERSION, GetCurrentProcessId());
#endif
    AppController controller;
    QObject::connect(&controller, &AppController::restartRequested, &application, [&] {
        restartExecutable = QCoreApplication::applicationFilePath();
#ifdef Q_OS_LINUX
        const auto appImage = qEnvironmentVariable("APPIMAGE");
        if (!appImage.isEmpty())
            restartExecutable = appImage;
#endif
        application.quit();
    });
    if (!controller.ensureDirectLaunchAssociation())
        qWarning("Could not register the opennow:// direct-launch association");
    FileOpenFilter fileOpenFilter(&controller);
    application.installEventFilter(&fileOpenFilter);
    ControllerInput controllerInput;
    // Acceptance runs must not depend on the layouts this machine's player imported, and never
    // reach Steam: its endpoints are served from fixtures, and every other address is refused.
    const bool smokeTest = arguments.contains(u"--smoke-test"_s);
    std::unique_ptr<FixtureNetwork> fixtureNetwork;
    if (smokeTest) fixtureNetwork = std::make_unique<FixtureNetwork>(FixtureNetwork::steamFixtures());
    SteamLayoutLibrary steamLayouts(nullptr, smokeTest
        ? QDir::tempPath() + u"/opennow-smoke-layouts-%1"_s.arg(QCoreApplication::applicationPid()) : QString(),
        fixtureNetwork.get());
    SteamLayoutSearch steamLayoutSearch(nullptr, fixtureNetwork.get());
    controllerInput.setLayoutProvider([&steamLayouts](const QString &id) { return steamLayouts.config(id); });
    QObject::connect(&steamLayouts, &SteamLayoutLibrary::layoutsChanged,
                     &controllerInput, &ControllerInput::reloadLayouts);
    QObject::connect(&steamLayouts, &SteamLayoutLibrary::overridesChanged,
                     &controllerInput, &ControllerInput::reloadLayouts);
    ThumbnailGenerator thumbnailGenerator;
    Localization localization;
    application.installTranslator(&localization);
    CoreClient coreClient;
    QObject::connect(&controllerInput, &ControllerInput::inputDiagnostic,
                     &coreClient, &CoreClient::logInputDiagnostic);
    const auto coreProgram = AcceptanceSession::coreProgram(arguments);
    GraphicsDeviceSelection graphicsDevices(GraphicsDeviceSelection::detectAdapters(),
#ifdef Q_OS_WIN
                                             CoreClient::graphicsPreference(coreProgram)
#else
                                             QString{}
#endif
    );
    QObject::connect(&localization, &Localization::localeChanged,
                     &graphicsDevices, &GraphicsDeviceSelection::choicesChanged);
#if (defined(Q_OS_LINUX) || defined(Q_OS_FREEBSD)) && QT_CONFIG(vulkan) && __has_include(<vulkan/vulkan.h>)
    NativeStreamRuntime::initializeDiagnostics();
    LinuxVulkanGraphics::Device vulkanDevice;
#ifdef NO_SOFT_RENDERING
    bool graphicsValidationRequired = true;
#endif
    if (QQuickWindow::graphicsApi() == QSGRendererInterface::Vulkan
            && !vulkanDevice.initialize())
        qWarning("Embedded Vulkan Video is unavailable: %s Qt will use its default graphics device.",
                 qUtf8Printable(vulkanDevice.lastError()));
#endif
#ifdef OPENNOW_EMBEDDED_STREAMER
    NativeStreamRuntime nativeStreamRuntime(nullptr,
#if (defined(Q_OS_LINUX) || defined(Q_OS_FREEBSD)) && QT_CONFIG(vulkan) && __has_include(<vulkan/vulkan.h>)
                                           vulkanDevice.handle(),
#else
                                           nullptr,
#endif
                                           graphicsDevices.adapterLuid()
    );
    if (!nativeStreamRuntime.start())
        qWarning("Could not start the embedded streamer runtime: %s",
                 qUtf8Printable(nativeStreamRuntime.lastError()));
    StreamVideoItem::setNativeStreamRuntime(&nativeStreamRuntime);
    controller.setScreenshotCapture([&nativeStreamRuntime] {
        return nativeStreamRuntime.requestScreenshot();
    });
    QObject::connect(&nativeStreamRuntime, &NativeStreamRuntime::screenshotReady,
                     &controller, &AppController::saveStreamScreenshot);
    QObject::connect(&nativeStreamRuntime, &NativeStreamRuntime::controllerRumbleRequested,
                     &controllerInput, &ControllerInput::playRumble);
    QObject::connect(&nativeStreamRuntime, &NativeStreamRuntime::controllerRumbleStopped,
                     &controllerInput, &ControllerInput::stopRumble);
    QObject::connect(
        &controllerInput, &ControllerInput::gamepadSnapshot, &nativeStreamRuntime,
        [&nativeStreamRuntime](quint8 controllerId, quint16 bitmap, quint16 buttons,
                               quint8 leftTrigger, quint8 rightTrigger,
                               qint16 leftStickX, qint16 leftStickY,
                               qint16 rightStickX, qint16 rightStickY) {
            nativeStreamRuntime.submitGamepad(
                controllerId, bitmap, buttons, leftTrigger, rightTrigger,
                leftStickX, leftStickY, rightStickX, rightStickY);
        });
    QObject::connect(&controllerInput, &ControllerInput::localActionRequested,
                     &nativeStreamRuntime, [&nativeStreamRuntime](quint32 action) {
                         nativeStreamRuntime.submitLocalAction(action);
                     });
    QObject::connect(&controllerInput, &ControllerInput::mappedMouseMotion, &nativeStreamRuntime,
                     [&nativeStreamRuntime](qint16 deltaX, qint16 deltaY) {
                         nativeStreamRuntime.submitMouseRelative(deltaX, deltaY);
                     });
    QObject::connect(&controllerInput, &ControllerInput::mappedMouseButton, &nativeStreamRuntime,
                     [&nativeStreamRuntime](quint8 button, bool pressed) {
                         nativeStreamRuntime.submitMouseButton(button, pressed);
                     });
    QObject::connect(&controllerInput, &ControllerInput::mappedMouseAbsolute, &nativeStreamRuntime,
                     [&nativeStreamRuntime](double x, double y) {
                         // A surface 65535 units across is the finest the packet can carry.
                         constexpr auto extent = std::numeric_limits<quint16>::max();
                         nativeStreamRuntime.submitMouseAbsolute(static_cast<quint16>(x * extent),
                                                                 static_cast<quint16>(y * extent), extent, extent);
                     });
    QObject::connect(&controllerInput, &ControllerInput::mappedMouseWheel, &nativeStreamRuntime,
                     [&nativeStreamRuntime](qint16 deltaX, qint16 deltaY) {
                         nativeStreamRuntime.submitMouseWheel(deltaX, deltaY);
                     });
    QObject::connect(&controllerInput, &ControllerInput::mappedKey, &nativeStreamRuntime,
                     [&nativeStreamRuntime](quint16 virtualKey, bool pressed) {
                         nativeStreamRuntime.submitKey(virtualKey, 0, pressed);
                     });
    QObject::connect(&controllerInput, &ControllerInput::deviceClaimsChanged,
                     &nativeStreamRuntime, [&controllerInput, &nativeStreamRuntime] {
                         nativeStreamRuntime.replaceSdlDeviceClaims(controllerInput.deviceClaims());
                     });
    QObject::connect(
        &controllerInput, &ControllerInput::sonySnapshot, &nativeStreamRuntime,
        [&nativeStreamRuntime](const ControllerInput::SonySnapshot &snapshot) {
            nativeStreamRuntime.submitSonySnapshot(openNowWireSonySnapshot(snapshot));
        });
    nativeStreamRuntime.replaceSdlDeviceClaims(controllerInput.deviceClaims());
    QObject::connect(&controllerInput, &ControllerInput::genericDeviceClaimsChanged,
                     &nativeStreamRuntime, [&controllerInput, &nativeStreamRuntime] {
                         nativeStreamRuntime.replaceGenericHidInventory(controllerInput.genericHidClaims());
                     });
    QObject::connect(&controllerInput, &ControllerInput::genericHidReport,
                     &nativeStreamRuntime, [&nativeStreamRuntime](const GenericHidReport &report) {
                         nativeStreamRuntime.submitGenericHidReport(report);
                     });
    QObject::connect(&nativeStreamRuntime, &NativeStreamRuntime::genericHidOutputRequested,
                     &controllerInput, &ControllerInput::handleGenericHidOutput);
    QObject::connect(&nativeStreamRuntime, &NativeStreamRuntime::genericHidOutputStopped,
                     &controllerInput, &ControllerInput::stopGenericHidOutput);
    QObject::connect(&nativeStreamRuntime, &NativeStreamRuntime::genericHidAdmissionChanged,
                     &controllerInput, &ControllerInput::setGenericHidAdmission);
    QObject::connect(&nativeStreamRuntime, &NativeStreamRuntime::genericHidAdmissionsReset,
                     &controllerInput, &ControllerInput::resetGenericHidAdmissions);
    QObject::connect(&nativeStreamRuntime, &NativeStreamRuntime::runningChanged,
                     &controllerInput, [&controllerInput, &nativeStreamRuntime] {
                         if (!nativeStreamRuntime.running()) return;
                         nativeStreamRuntime.replaceSdlDeviceClaims(controllerInput.deviceClaims());
                         nativeStreamRuntime.replaceGenericHidInventory(controllerInput.genericHidClaims());
                     });
    nativeStreamRuntime.replaceGenericHidInventory(controllerInput.genericHidClaims());
#endif
    InputModeTracker inputModeTracker(&controller);
    application.installEventFilter(&inputModeTracker);
    controller.setControllerCount(controllerInput.controllerCount());
    QObject::connect(&controllerInput, &ControllerInput::controllerCountChanged,
                     &controller, &AppController::setControllerCount);
    QObject::connect(&controllerInput, &ControllerInput::controllerActivity,
                     &controller, [&controller] { controller.setInputMode(u"controller"_s); });

    const auto routeIndex = arguments.indexOf(u"--route"_s);
    if (routeIndex >= 0 && routeIndex + 1 < arguments.size()) {
        controller.navigate(arguments.at(routeIndex + 1));
    }
    const auto overlayIndex = arguments.indexOf(u"--overlay"_s);
    if (overlayIndex >= 0 && overlayIndex + 1 < arguments.size()) {
        controller.showOverlay(arguments.at(overlayIndex + 1));
    }
    if (arguments.contains(u"--reduced-motion"_s)) {
        controller.setReducedMotion(true);
    }

    HdrOutput hdrOutput;
#ifdef OPENNOW_EMBEDDED_STREAMER
    StreamPresentation streamPresentation(&nativeStreamRuntime);
#endif
    QObject::connect(&localization, &Localization::localeChanged, &hdrOutput, &HdrOutput::changed);
    QObject::connect(&hdrOutput, &HdrOutput::changed, &coreClient, [&] {
        coreClient.setNativeHdrSupported(hdrOutput.supported());
        const auto display = hdrOutput.displayData();
        CoreClient::NativeHdrDisplay snapshot;
        snapshot.available = display.available;
        snapshot.minimumNits = display.minimumNits;
        snapshot.maximumNits = display.maximumNits;
        snapshot.maximumFullFrameNits = display.maximumFullFrameNits;
        snapshot.chromaticity = display.chromaticity;
        coreClient.setNativeHdrDisplay(snapshot);
    });
    qmlRegisterType<HdrChromeEffect>("OpenNOW", 1, 0, "HdrChromeEffect");
    qmlRegisterType<WindowTheme>("OpenNOW", 1, 0, "WindowTheme");
    qmlRegisterType<WindowWheelRegion>("OpenNOW", 1, 0, "WindowWheelRegion");
    qmlRegisterType<QTimer>("OpenNOW", 1, 0, "NativeTimer");
    qmlRegisterUncreatableType<MacAwdlController>("OpenNOW", 1, 0, "MacAwdlController",
                                                u"Use the application-owned MacAwdl instance"_s);
    MacAwdlController macAwdl;
    FrameGenerationBenchmark frameGenerationBenchmark(nullptr, graphicsDevices.adapterLuid());
#ifdef OPENNOW_EMBEDDED_STREAMER
    QObject::connect(&nativeStreamRuntime, &NativeStreamRuntime::streamingChanged,
                     &macAwdl, [&] { macAwdl.setStreaming(nativeStreamRuntime.streaming()); });
    macAwdl.setStreaming(nativeStreamRuntime.streaming());
#endif
    std::optional<QQmlApplicationEngine> qmlEngine(std::in_place);
    auto &engine = *qmlEngine;
    engine.setInitialProperties({{u"visible"_s, false}, {u"visibility"_s, QWindow::Hidden}});
    std::optional<AcceptanceSession> acceptance(std::in_place, application, engine, controller,
                                               coreClient, arguments);
    engine.rootContext()->setContextProperty(u"AppController"_s, &controller);
    engine.rootContext()->setContextProperty(u"ControllerInput"_s, &controllerInput);
    engine.rootContext()->setContextProperty(u"SteamLayouts"_s, &steamLayouts);
    engine.rootContext()->setContextProperty(u"SteamLayoutSearch"_s, &steamLayoutSearch);
    engine.rootContext()->setContextProperty(u"ThumbnailGenerator"_s, &thumbnailGenerator);
    engine.rootContext()->setContextProperty(u"I18n"_s, &localization);
    engine.rootContext()->setContextProperty(u"CoreClient"_s, &coreClient);
    engine.rootContext()->setContextProperty(u"GraphicsDevices"_s, &graphicsDevices);
    engine.rootContext()->setContextProperty(u"HdrOutput"_s, &hdrOutput);
    engine.rootContext()->setContextProperty(u"MacAwdl"_s, &macAwdl);
    engine.rootContext()->setContextProperty(u"FrameGenerationBenchmark"_s, &frameGenerationBenchmark);
#ifdef OPENNOW_EMBEDDED_STREAMER
    engine.rootContext()->setContextProperty(u"NativeStreamRuntime"_s,
                                             &nativeStreamRuntime);
#endif
    engine.rootContext()->setContextProperty(
        u"LaunchModeOverride"_s,
        arguments.contains(u"--desktop"_s) ? u"desktop"_s
            : arguments.contains(u"--console"_s) ? u"console"_s : QString{});
    engine.rootContext()->setContextProperty(
        u"QuitAfterSession"_s, arguments.contains(u"--quit-after-session"_s));
    acceptance->configureContext();
    QObject::connect(&localization, &Localization::localeChanged,
                     &engine, &QQmlApplicationEngine::retranslate);
    QObject::connect(&engine, &QQmlApplicationEngine::objectCreationFailed,
                     &application, [] { QCoreApplication::exit(EXIT_FAILURE); },
                     Qt::QueuedConnection);
    engine.loadFromModule(u"OpenNOW"_s, u"Main"_s);
    auto *rootWindow = engine.rootObjects().isEmpty() ? nullptr
        : qobject_cast<QQuickWindow *>(engine.rootObjects().first());
    if (!WindowTheme::prepareWindow(rootWindow)) {
        qCritical("Could not establish window decoration ownership before native surface creation");
        return EXIT_FAILURE;
    }
    if (!graphicsDevices.applyTo(rootWindow)) {
        qCritical("Could not select the graphics adapter before scene-graph initialization");
        return EXIT_FAILURE;
    }
    // Qt's grabWindow path interprets HDR swapchain readback as 8-bit pixels.
    // Only explicit SDR smoke captures bypass HDR negotiation; production and
    // ordinary HDR acceptance workloads retain the native output path.
    if (!AcceptanceSession::sdrCaptureRequested(arguments))
        hdrOutput.attach(rootWindow);
#ifdef OPENNOW_EMBEDDED_STREAMER
    streamPresentation.attach(rootWindow);
#endif
#if (defined(Q_OS_LINUX) || defined(Q_OS_FREEBSD)) && QT_CONFIG(vulkan) && __has_include(<vulkan/vulkan.h>)
#ifdef NO_SOFT_RENDERING
    if (!rootWindow || rootWindow->rendererInterface()->graphicsApi() != QSGRendererInterface::Vulkan) {
        qCritical("NO_SOFT_RENDERING requires the Qt Vulkan scene graph; software and other graphics APIs are forbidden.");
        return EXIT_FAILURE;
    }
    QObject::connect(rootWindow, &QQuickWindow::sceneGraphInitialized, rootWindow, [&graphicsValidationRequired] {
        graphicsValidationRequired = true;
    }, Qt::DirectConnection);
    QObject::connect(rootWindow, &QQuickWindow::beforeRendering, rootWindow,
                     [&vulkanDevice, rootWindow, &graphicsValidationRequired] {
        if (!graphicsValidationRequired) return;
        if (!vulkanDevice.validateHardwareRendering(rootWindow))
            qFatal("Graphics initialization failed: %s", qUtf8Printable(vulkanDevice.lastError()));
        graphicsValidationRequired = false;
    }, Qt::DirectConnection);
    QObject::connect(rootWindow, &QQuickWindow::sceneGraphError, rootWindow,
                     [](QQuickWindow::SceneGraphError, const QString &message) {
        qFatal("NO_SOFT_RENDERING Qt scene-graph initialization failed: %s", qUtf8Printable(message));
    }, Qt::DirectConnection);
#endif
    if (vulkanDevice.handle() && !vulkanDevice.adopt(rootWindow)) {
        qWarning("Could not adopt the embedded Vulkan device: %s",
                 qUtf8Printable(vulkanDevice.lastError()));
        return EXIT_FAILURE;
    }
    if (!vulkanDevice.handle() && rootWindow
            && rootWindow->rendererInterface()->graphicsApi() == QSGRendererInterface::Vulkan
            && !vulkanDevice.adoptFallback(rootWindow)) {
        qWarning("Could not adopt the fallback Vulkan instance: %s", qUtf8Printable(vulkanDevice.lastError()));
        return EXIT_FAILURE;
    }
#endif
    if (acceptance->prepareWindow() != EXIT_SUCCESS) return EXIT_FAILURE;
    if (rootWindow && arguments.contains(u"--fullscreen"_s)) rootWindow->showFullScreen();
    else if (rootWindow && !rootWindow->isVisible()) rootWindow->show();
    const auto qmlReadyMs = startupTimer.elapsed();
    controller.handleArguments(arguments);
    QObject::connect(&controller, &AppController::activationRequested,
                     &engine, [&engine] {
                         if (engine.rootObjects().isEmpty()) return;
                         auto *window = qobject_cast<QQuickWindow *>(engine.rootObjects().first());
                         if (!window) return;
                         if (window->visibility() == QWindow::Minimized)
                             window->setWindowStates(window->windowStates() & ~Qt::WindowMinimized);
                         if (!window->isVisible()) window->show();
                         window->raise();
                         window->requestActivate();
                     });
    QObject::connect(&singleInstance, &SingleInstance::activationRequested,
                     &application, [&controller](const QStringList &forwardedArguments) {
                         controller.activationRequested();
                         controller.handleArguments(forwardedArguments);
                     });
    const QPointer<QQuickWindow> quitWindow(rootWindow);
    QObject::connect(&singleInstance, &SingleInstance::quitRequested,
                     &application, [&controller, quitWindow] {
                         controller.activateWindow();
                         if (quitWindow) QMetaObject::invokeMethod(quitWindow, "requestSessionQuit");
                     });
    QObject::connect(&singleInstance, &SingleInstance::quitRequestAbandoned,
                     &application, [quitWindow] {
                         if (quitWindow) QMetaObject::invokeMethod(quitWindow, "cancelSessionQuit");
                     });
    if (rootWindow)
        QObject::connect(rootWindow, SIGNAL(sessionQuitCancelled()),
                         &singleInstance, SLOT(cancelQuitRequest()));

    if (acceptance->measureStartup(startupTimer, qmlReadyMs) != EXIT_SUCCESS)
        return EXIT_FAILURE;

    if (!coreProgram.isEmpty()) coreClient.start(coreProgram);

    if (acceptance->startWorkload() != EXIT_SUCCESS) return EXIT_FAILURE;

    const auto exitCode = application.exec();
#ifdef Q_OS_WIN
    qInfo("OpenNOW event loop exited with code %d (PID %lu)", exitCode, GetCurrentProcessId());
#endif
    auto *qmlCoreClient = engine.rootContext()->contextProperty(u"CoreClient"_s).value<QObject *>();
    const auto requestedQuitCompleted = rootWindow && rootWindow->property("sessionQuitStopping").toBool()
        && rootWindow->property("applicationCloseConfirmed").toBool()
        && qmlCoreClient && qmlCoreClient->property("allocationsSettled").toBool()
        && engine.singletonInstance<QObject *>(u"OpenNOW"_s, u"ShellStore"_s)->property("sessionWorkIdle").toBool();
    armTeardownDeadline(exitCode);
    coreClient.stop();
    // Let the engine tear down its roots, queued QML work and singletons while
    // the GUI platform, fonts, controllers and native presentation are alive.
    acceptance.reset();
    qmlEngine.reset();
#ifdef OPENNOW_EMBEDDED_STREAMER
    StreamVideoItem::setNativeStreamRuntime(nullptr);
    if (!nativeStreamRuntime.shutdown()) {
        qWarning("Could not complete embedded streamer shutdown: %s",
                 qUtf8Printable(nativeStreamRuntime.lastError()));
        return EXIT_FAILURE;
    }
#endif
    if (exitCode == EXIT_SUCCESS && requestedQuitCompleted) singleInstance.finishQuitRequest();
    return exitCode;
}

int runApplication(int argc, char *argv[])
{
    QString restartExecutable;
    const auto exitCode = runApplicationSession(argc, argv, restartExecutable);
    if (restartExecutable.isEmpty())
        return exitCode;
    if (!QProcess::startDetached(restartExecutable, {}, QFileInfo(restartExecutable).absolutePath())) {
        qCritical("Could not restart OpenNOW. Reopen the application to continue setup.");
        return EXIT_FAILURE;
    }
    return exitCode;
}
