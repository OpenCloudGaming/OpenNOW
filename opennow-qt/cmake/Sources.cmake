# Steam Input layouts and the engine that runs them. ControllerInput uses it, so every target
# that builds ControllerInput links this.
add_library(opennow-steam-input STATIC
    src/input/SteamInputConfig.cpp
    src/input/SteamInputConfig.h
    src/input/SteamInputEngine.cpp
    src/input/SteamInputEngine.h)
target_include_directories(opennow-steam-input PUBLIC src)
target_link_libraries(opennow-steam-input PUBLIC Qt6::Core)

add_library(opennow-generic-hid STATIC
    src/input/GenericHidInput.cpp
    src/input/GenericHidInput.h
    src/input/GenericHidWire.h)
if(CMAKE_SYSTEM_NAME STREQUAL "Linux")
    target_sources(opennow-generic-hid PRIVATE
        src/input/platform/LinuxHidIdentity.cpp
        src/input/platform/LinuxHidIdentity.h)
endif()
target_include_directories(opennow-generic-hid PUBLIC src)
target_link_libraries(opennow-generic-hid PUBLIC Qt6::Core SDL3::SDL3)
if(APPLE)
    target_link_libraries(opennow-generic-hid PRIVATE "-framework IOKit" "-framework CoreFoundation")
elseif(WIN32)
    target_link_libraries(opennow-generic-hid PRIVATE setupapi cfgmgr32 hid)
endif()

set(OPENNOW_STREAM_RUNTIME_SOURCES
    src/streaming/NativeStreamRuntime.cpp
    src/streaming/NativeStreamRuntime.h
)

set(OPENNOW_STREAM_PRESENTATION_SOURCES
    src/streaming/rendering/HdrOutput.cpp
    src/streaming/rendering/HdrOutput.h
    src/streaming/rendering/HdrOutputPass.h
    src/streaming/rendering/HdrChromeEffect.cpp
    src/streaming/rendering/HdrChromeEffect.h
    src/streaming/PhysicalKeyMap.cpp
    src/streaming/PhysicalKeyMap.h
    src/streaming/PhysicalKeyMapData.h
    src/streaming/StreamVideoItem.cpp
    src/streaming/StreamVideoItem.h
    src/streaming/StreamVideoItemInput.cpp
    src/streaming/rendering/LinuxVulkanGraphics.cpp
    src/streaming/rendering/LinuxVulkanGraphics.h
    src/streaming/rendering/LinuxOpenGlVideo.h
    src/streaming/rendering/NativeStreamRenderCallback.cpp
    src/streaming/rendering/NativeStreamRenderCallback.h
    src/streaming/rendering/StreamVideoItemRendering.cpp
    src/streaming/rendering/StreamVideoRenderCallback.h
    src/streaming/rendering/StreamFrameSnapshot.h
    src/streaming/rendering/StreamPresentTimings.h
    src/streaming/rendering/StreamPresentation.cpp
    src/streaming/rendering/StreamPresentation.h
    src/streaming/rendering/StreamPresentationPolicy.h
    src/streaming/rendering/StreamPresentationFeedback.h
    src/streaming/rendering/WindowsPresentationObserver.h
    src/streaming/rendering/StreamVideoTextureRenderer.h
    src/streaming/rendering/StreamFrameInterpolator.cpp
    src/streaming/rendering/StreamFrameInterpolator.h
    src/streaming/rendering/FlyHighNetwork.cpp
    src/streaming/rendering/FlyHighNetwork.h
    src/streaming/rendering/StreamFramePacer.h
    src/streaming/rendering/FrameGenerationBenchmark.cpp
    src/streaming/rendering/FrameGenerationBenchmark.h
    src/streaming/rendering/StreamSenderPacer.h
)

qt_add_executable(opennow-qt
    src/main.cpp
    src/acceptance/AcceptanceProfiler.cpp
    src/acceptance/AcceptanceProfiler.h
    src/acceptance/AcceptanceSession.cpp
    src/acceptance/AcceptanceSession.h
    src/acceptance/AcceptanceCoreClient.h
    src/acceptance/FixtureNetwork.cpp
    src/acceptance/FixtureNetwork.h
    src/acceptance/MotionAcceptance.cpp
    src/acceptance/MotionAcceptance.h
    src/acceptance/SmokeAcceptance.cpp
    src/acceptance/SmokeFixtures.cpp
    src/acceptance/FrameGenerationStatsAcceptance.cpp
    src/acceptance/GpuSettingsAcceptance.cpp
    src/acceptance/StreamExitAcceptance.cpp
    src/acceptance/SessionFullscreenAcceptance.cpp
    src/acceptance/SteamLaunchAcceptance.cpp
    src/acceptance/SessionLaunchAcceptance.cpp
    src/acceptance/ConsoleSessionAcceptance.cpp
    src/app/AppController.cpp
    src/app/AppController.h
    src/app/platform/MacAwdlController.cpp
    src/app/platform/MacAwdlController.h
    src/app/platform/GraphicsDeviceSelection.cpp
    src/app/platform/GraphicsDeviceSelection.h
    src/app/platform/WindowTheme.cpp
    src/app/platform/WindowTheme.h
    src/app/ApplicationStartup.cpp
    src/app/ApplicationStartup.h
    src/app/SingleInstance.cpp
    src/app/SingleInstance.h
    src/core/CoreClient.cpp
    src/core/CoreClient.h
    src/diagnostics/DiagnosticsPaths.h
    src/input/ControllerInput.cpp
    src/input/ControllerInput.h
    src/input/ControllerMapping.h
    src/input/SteamLayoutLibrary.cpp
    src/input/SteamLayoutLibrary.h
    src/input/SteamLayoutSearch.cpp
    src/input/SteamLayoutSearch.h
    src/input/SdlDeviceClaim.h
    src/input/SonySnapshotWire.h
    src/input/InputModeTracker.cpp
    src/input/InputModeTracker.h
    src/input/WindowWheelRegion.cpp
    src/input/WindowWheelRegion.h
    src/localization/Localization.cpp
    src/localization/Localization.h
    src/media/ThumbnailGenerator.cpp
    src/media/ThumbnailGenerator.h
    ${OPENNOW_STREAM_RUNTIME_SOURCES}
    ${OPENNOW_STREAM_PRESENTATION_SOURCES}
)
target_link_libraries(opennow-qt PRIVATE opennow-generic-hid opennow-steam-input)
if(WIN32)
    target_sources(opennow-qt PRIVATE
        src/diagnostics/WindowsCrashDiagnostics.cpp
        src/diagnostics/WindowsCrashDiagnostics.h
    )
endif()
