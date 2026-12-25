include(CTest)
if(BUILD_TESTING)
    qt_add_executable(opennow-windowtheme-tests tests/tst_windowtheme.cpp
        src/app/platform/WindowTheme.cpp src/app/platform/WindowTheme.h)
    target_include_directories(opennow-windowtheme-tests PRIVATE src)
    target_compile_definitions(opennow-windowtheme-tests PRIVATE
        OPENNOW_QML_SOURCE_DIR="${CMAKE_CURRENT_SOURCE_DIR}/qml")
    target_link_libraries(opennow-windowtheme-tests PRIVATE Qt6::Test Qt6::Quick)
    if(WIN32)
        target_link_libraries(opennow-windowtheme-tests PRIVATE dwmapi)
    elseif(CMAKE_SYSTEM_NAME STREQUAL "Linux")
        find_package(Qt6WaylandCompositor QUIET)
        if(TARGET Qt6::WaylandCompositor)
            qt_add_executable(opennow-windowtheme-compositor tests/windowtheme_compositor.cpp)
            target_link_libraries(opennow-windowtheme-compositor PRIVATE Qt6::WaylandCompositor)
            add_dependencies(opennow-windowtheme-tests opennow-windowtheme-compositor)
            target_compile_definitions(opennow-windowtheme-tests PRIVATE
                OPENNOW_WINDOWTHEME_COMPOSITOR="$<TARGET_FILE:opennow-windowtheme-compositor>")
        endif()
    endif()
    add_test(NAME opennow-windowtheme-tests COMMAND opennow-windowtheme-tests -o -,txt)
    set_tests_properties(opennow-windowtheme-tests PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 20)
    qt_add_executable(opennow-applicationicons-tests tests/tst_applicationicons.cpp)
    target_link_libraries(opennow-applicationicons-tests PRIVATE Qt6::Test Qt6::Gui)
    opennow_add_application_icons(opennow-applicationicons-tests)
    add_test(NAME opennow-applicationicons-tests COMMAND opennow-applicationicons-tests -o -,txt)
    set_tests_properties(opennow-applicationicons-tests PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 20)
    qt_add_executable(opennow-graphicsdevices-tests tests/tst_graphicsdeviceselection.cpp
        src/app/platform/GraphicsDeviceSelection.cpp src/app/platform/GraphicsDeviceSelection.h)
    target_include_directories(opennow-graphicsdevices-tests PRIVATE src)
    target_link_libraries(opennow-graphicsdevices-tests PRIVATE Qt6::Test Qt6::Quick)
    if(WIN32)
        target_link_libraries(opennow-graphicsdevices-tests PRIVATE user32 dxgi d3d11)
    endif()
    add_test(NAME opennow-graphicsdevices-tests COMMAND opennow-graphicsdevices-tests -o -,txt
        -o "${CMAKE_CURRENT_BINARY_DIR}/Testing/Temporary/graphics-device-results.xml,junitxml")
    set_tests_properties(opennow-graphicsdevices-tests PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 20)
    qt_add_executable(opennow-macawdl-tests tests/tst_macawdlcontroller.cpp
        src/app/platform/MacAwdlController.cpp src/app/platform/MacAwdlController.h)
    target_include_directories(opennow-macawdl-tests PRIVATE src)
    target_link_libraries(opennow-macawdl-tests PRIVATE Qt6::Core Qt6::Network Qt6::Test)
    add_test(NAME opennow-macawdl-tests COMMAND opennow-macawdl-tests -o -,txt)
    set_tests_properties(opennow-macawdl-tests PROPERTIES TIMEOUT 20)
    qt_add_executable(opennow-waylandhdroutput-tests tests/tst_waylandhdroutput.cpp)
    target_link_libraries(opennow-waylandhdroutput-tests PRIVATE Qt6::Test opennow-platform-hdr)
    add_test(NAME opennow-waylandhdroutput-tests COMMAND opennow-waylandhdroutput-tests -o -,txt)
    set_tests_properties(opennow-waylandhdroutput-tests PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 15)
    qt_add_executable(opennow-windowshdrdisplay-tests
        tests/tst_windowshdrdisplay.cpp
        src/streaming/rendering/WindowsHdrDisplay.cpp)
    target_include_directories(opennow-windowshdrdisplay-tests PRIVATE src)
    target_link_libraries(opennow-windowshdrdisplay-tests PRIVATE Qt6::Test Qt6::Gui)
    if(WIN32)
        target_link_libraries(opennow-windowshdrdisplay-tests PRIVATE dxgi user32)
    endif()
    add_test(NAME opennow-windowshdrdisplay-tests COMMAND opennow-windowshdrdisplay-tests -o -,txt)
    set_tests_properties(opennow-windowshdrdisplay-tests PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 15)
    qt_add_executable(opennow-hdrcolor-tests tests/tst_hdrcolor.cpp
        src/streaming/rendering/HdrChromeEffect.cpp src/streaming/rendering/HdrOutput.cpp)
    target_include_directories(opennow-hdrcolor-tests PRIVATE src)
    target_link_libraries(opennow-hdrcolor-tests PRIVATE Qt6::Test Qt6::GuiPrivate Qt6::Quick Qt6::QuickPrivate opennow-platform-hdr)
    if(APPLE)
        target_sources(opennow-hdrcolor-tests PRIVATE tests/MetalHdrOutputChecks.mm)
        set_property(TARGET opennow-hdrcolor-tests PROPERTY OBJCXX_STANDARD 20)
        set_property(TARGET opennow-hdrcolor-tests PROPERTY OBJCXX_STANDARD_REQUIRED ON)
        target_link_libraries(opennow-hdrcolor-tests PRIVATE "-framework QuartzCore")
    endif()
    if(MSVC)
        if(CMAKE_VERSION VERSION_GREATER_EQUAL 3.25)
            set_property(TARGET opennow-hdrcolor-tests PROPERTY MSVC_DEBUG_INFORMATION_FORMAT Embedded)
        else()
            target_compile_options(opennow-hdrcolor-tests PRIVATE /Zi)
        endif()
        target_link_options(opennow-hdrcolor-tests PRIVATE /DEBUG)
    endif()
    qt_add_shaders(opennow-hdrcolor-tests "opennow-hdrcolor-test-shaders"
        PREFIX "/hdr-test" BASE "tests" FILES tests/hdrcolor_test.vert tests/hdrcolor_test.frag)
    qt_add_shaders(opennow-hdrcolor-tests "opennow-hdroutput-test-shaders"
        PREFIX "/opennow/shaders" BASE "shaders" FILES shaders/framegen.vert shaders/hdroutput.frag)
    qt_add_shaders(opennow-hdrcolor-tests "opennow-hdrchrome-test-shaders"
        BATCHABLE PREFIX "/opennow/shaders" BASE "shaders" FILES ${OPENNOW_CHROME_SHADERS})
    find_package(Qt6 6.8 REQUIRED COMPONENTS QuickTest)
    qt_add_executable(opennow-updatefailure-tests tests/tst_updatefailure.cpp)
    target_link_libraries(opennow-updatefailure-tests PRIVATE Qt6::QuickTest Qt6::Quick)
    add_test(NAME opennow-updatefailure-tests COMMAND opennow-updatefailure-tests
        -input "${CMAKE_CURRENT_SOURCE_DIR}/tests/qml-updater")
    set_tests_properties(opennow-updatefailure-tests PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen;QT_QUICK_BACKEND=software" TIMEOUT 30)
    qt_add_executable(opennow-queueselector-tests tests/tst_queueselector.cpp
        src/input/WindowWheelRegion.cpp src/input/WindowWheelRegion.h)
    target_include_directories(opennow-queueselector-tests PRIVATE src)
    target_link_libraries(opennow-queueselector-tests PRIVATE Qt6::QuickTest Qt6::Quick)
    target_compile_definitions(opennow-queueselector-tests PRIVATE
        OPENNOW_QML_SOURCE_DIR="${CMAKE_CURRENT_SOURCE_DIR}/qml")
    add_test(NAME opennow-queueselector-tests COMMAND opennow-queueselector-tests
        -input "${CMAKE_CURRENT_SOURCE_DIR}/tests/queueselector")
    set_tests_properties(opennow-queueselector-tests PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 30)
    qt_add_resources(opennow-qt "queue-selector-acceptance"
        PREFIX "/acceptance" BASE tests FILES tests/QueueSelectorAcceptance.qml)
    add_test(NAME qml-queue-selector COMMAND opennow-qt
        --smoke-test --allow-multiple-instances --desktop --route home
        --smoke-queue-selector --reduced-motion)
    set_tests_properties(qml-queue-selector PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 15)
    qt_add_executable(opennow-hevchelp-tests tests/tst_hevchelp.cpp)
    target_link_libraries(opennow-hevchelp-tests PRIVATE Qt6::QuickTest Qt6::Quick)
    target_compile_definitions(opennow-hevchelp-tests PRIVATE
        OPENNOW_QML_SOURCE_DIR="${CMAKE_CURRENT_SOURCE_DIR}/qml")
    add_test(NAME opennow-hevchelp-tests COMMAND opennow-hevchelp-tests
        -input "${CMAKE_CURRENT_SOURCE_DIR}/tests/hevchelp")
    set_tests_properties(opennow-hevchelp-tests PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 30)
    qt_add_executable(opennow-tenbitwarning-tests tests/tst_tenbitwarning.cpp)
    target_link_libraries(opennow-tenbitwarning-tests PRIVATE Qt6::QuickTest Qt6::Quick)
    target_compile_definitions(opennow-tenbitwarning-tests PRIVATE
        OPENNOW_QML_SOURCE_DIR="${CMAKE_CURRENT_SOURCE_DIR}/qml")
    add_test(NAME opennow-tenbitwarning-tests COMMAND opennow-tenbitwarning-tests
        -input "${CMAKE_CURRENT_SOURCE_DIR}/tests/tenbitwarning")
    set_tests_properties(opennow-tenbitwarning-tests PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 30)
    qt_add_resources(opennow-qt "ten-bit-warning-acceptance"
        PREFIX "/acceptance" BASE tests FILES tests/TenBitWarningAcceptance.qml)
    foreach(surface desktop console)
        add_test(NAME qml-ten-bit-warning-${surface} COMMAND opennow-qt
            --smoke-test --allow-multiple-instances --${surface} --route settings-streaming
            --smoke-ten-bit-warning --reduced-motion)
        set_tests_properties(qml-ten-bit-warning-${surface} PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 15)
    endforeach()
    qt_add_executable(opennow-consolelayout-tests tests/tst_consolelayout.cpp)
    target_link_libraries(opennow-consolelayout-tests PRIVATE Qt6::QuickTest Qt6::Quick)
    target_compile_definitions(opennow-consolelayout-tests PRIVATE
        OPENNOW_QML_SOURCE_DIR="${CMAKE_CURRENT_SOURCE_DIR}/qml")
    qt_add_resources(opennow-consolelayout-tests "console-layout-test-assets"
        PREFIX "/qt/qml/OpenNOW" FILES ${OPENNOW_CONTROLLER_ICON_FILES}
        res/fonts/Nunito-Variable.ttf
        res/fonts/IBMPlexMono-Regular.ttf res/fonts/IBMPlexMono-Medium.ttf res/fonts/IBMPlexMono-Bold.ttf
        res/icons/nav-home.svg res/icons/nav-library.svg res/icons/nav-friends.svg
        res/icons/nav-settings.svg res/icons/nav-computer.svg
        res/icons/desktop-nav-home.svg res/icons/desktop-nav-home-on-light.svg
        res/icons/desktop-nav-library.svg res/icons/desktop-nav-library-on-light.svg
        res/icons/desktop-nav-store.svg res/icons/desktop-nav-store-on-light.svg
        res/icons/desktop-nav-friends.svg res/icons/desktop-nav-friends-on-light.svg
        res/icons/desktop-nav-settings.svg res/icons/desktop-nav-settings-on-light.svg)
    add_test(NAME opennow-consolelayout-tests COMMAND opennow-consolelayout-tests
        -input "${CMAKE_CURRENT_SOURCE_DIR}/tests/consolelayout")
    set_tests_properties(opennow-consolelayout-tests PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen;QT_QUICK_CONTROLS_STYLE=Basic" TIMEOUT 30)
    qt_add_executable(opennow-consolecontrols-tests tests/tst_consolecontrols.cpp)
    target_link_libraries(opennow-consolecontrols-tests PRIVATE Qt6::QuickTest Qt6::Quick)
    target_compile_definitions(opennow-consolecontrols-tests PRIVATE
        OPENNOW_QML_SOURCE_DIR="${CMAKE_CURRENT_SOURCE_DIR}/qml")
    qt_add_resources(opennow-consolecontrols-tests "console-controls-test-assets"
        PREFIX "/qt/qml/OpenNOW" FILES ${OPENNOW_CONTROLLER_ICON_FILES})
    add_test(NAME opennow-consolecontrols-tests COMMAND opennow-consolecontrols-tests
        -input "${CMAKE_CURRENT_SOURCE_DIR}/tests/consolecontrols")
    set_tests_properties(opennow-consolecontrols-tests PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen;QT_QUICK_CONTROLS_STYLE=Basic" TIMEOUT 45)
    qt_add_executable(opennow-consolelaunch-tests tests/tst_consolelaunch.cpp)
    target_link_libraries(opennow-consolelaunch-tests PRIVATE Qt6::QuickTest Qt6::Quick Qt6::Multimedia)
    target_compile_definitions(opennow-consolelaunch-tests PRIVATE
        OPENNOW_QML_SOURCE_DIR="${CMAKE_CURRENT_SOURCE_DIR}/qml")
    qt_add_resources(opennow-consolelaunch-tests "console-launch-test-assets"
        PREFIX "/qt/qml/OpenNOW" FILES res/sounds/launch-air.wav res/sounds/launch-open.wav)
    add_test(NAME opennow-consolelaunch-tests COMMAND opennow-consolelaunch-tests
        -input "${CMAKE_CURRENT_SOURCE_DIR}/tests/consolelaunch")
    set_tests_properties(opennow-consolelaunch-tests PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen;QT_QUICK_CONTROLS_STYLE=Basic" TIMEOUT 45)
    qt_add_executable(opennow-consolelaunchinput-tests tests/tst_consolelaunchinput.cpp
        src/app/AppController.cpp src/app/AppController.h
        src/input/InputModeTracker.cpp src/input/InputModeTracker.h
        src/input/ControllerInput.cpp src/input/ControllerInput.h)
    target_include_directories(opennow-consolelaunchinput-tests PRIVATE src)
    target_link_libraries(opennow-consolelaunchinput-tests PRIVATE Qt6::Test Qt6::Gui SDL3::SDL3)
    add_test(NAME opennow-consolelaunchinput-tests COMMAND opennow-consolelaunchinput-tests -o -,txt)
    set_tests_properties(opennow-consolelaunchinput-tests PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 30)
    qt_add_resources(opennow-qt "console-launch-acceptance"
        PREFIX "/acceptance" BASE tests FILES tests/ConsoleLaunchAcceptance.qml)
    qt_add_resources(opennow-qt "console-spacing-acceptance"
        PREFIX "/acceptance" BASE tests FILES tests/ConsoleSpacingAcceptance.qml)
    foreach(spacing_route home library settings-account settings-streaming settings-video
            settings-input settings-network settings-themes settings-advanced settings-recording)
        set(spacing_start_route "${spacing_route}")
        set(spacing_args)
        if(spacing_route STREQUAL "settings-recording")
            set(spacing_start_route settings)
            list(APPEND spacing_args --smoke-spacing-recording)
        endif()
        foreach(size "1920x1080" "2560x1440" "1280x800" "960x540")
            string(REPLACE "x" ";" dimensions "${size}")
            list(GET dimensions 0 spacing_width)
            list(GET dimensions 1 spacing_height)
            add_test(NAME qml-console-spacing-${spacing_route}-${size} COMMAND opennow-qt
                --smoke-test --allow-multiple-instances --console --smoke-console-design
                --route ${spacing_start_route} --smoke-console-spacing --reduced-motion ${spacing_args}
                --smoke-width ${spacing_width} --smoke-height ${spacing_height})
            set_tests_properties(qml-console-spacing-${spacing_route}-${size} PROPERTIES
                ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 20)
        endforeach()
    endforeach()
    foreach(motion normal reduced)
        set(console_launch_args)
        if(motion STREQUAL "reduced")
            list(APPEND console_launch_args --reduced-motion)
        endif()
        add_test(NAME qml-console-launch-${motion} COMMAND opennow-qt
            --smoke-test --allow-multiple-instances --console --route home
            --smoke-console-launch ${console_launch_args})
        set_tests_properties(qml-console-launch-${motion} PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 30)
    endforeach()
    qt_add_executable(opennow-onboarding-tests tests/tst_onboarding.cpp)
    target_link_libraries(opennow-onboarding-tests PRIVATE Qt6::QuickTest Qt6::Quick)
    target_compile_definitions(opennow-onboarding-tests PRIVATE
        OPENNOW_QML_SOURCE_DIR="${CMAKE_CURRENT_SOURCE_DIR}/qml")
    add_test(NAME opennow-onboarding-tests COMMAND opennow-onboarding-tests
        -input "${CMAKE_CURRENT_SOURCE_DIR}/tests/onboarding")
    set_tests_properties(opennow-onboarding-tests PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 30)
    qt_add_resources(opennow-qt "onboarding-acceptance"
        PREFIX "/acceptance" BASE tests FILES tests/OnboardingAcceptance.qml tests/OnboardingScrollAcceptance.qml tests/OnboardingAwdlAcceptance.qml tests/OnboardingReplayAcceptance.qml tests/OnboardingUiAcceptance.qml)
    foreach(width 960 1440)
        add_test(NAME "qml-onboarding-replay-${width}" COMMAND opennow-qt
            --smoke-test --allow-multiple-instances --desktop --route settings
            --smoke-onboarding --onboarding-replay-check --smoke-width ${width} --reduced-motion)
        set_tests_properties("qml-onboarding-replay-${width}" PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 30)
    endforeach()
    foreach(width 960 1440)
        foreach(step 0 1 3)
            add_test(NAME "qml-onboarding-layout-${width}-${step}" COMMAND opennow-qt
                --smoke-test --allow-multiple-instances --desktop --route home
                --smoke-onboarding --onboarding-ui-check --onboarding-step ${step}
                --smoke-width ${width} --smoke-height 900 --onboarding-ui-scale 1.25 --reduced-motion)
            set_tests_properties("qml-onboarding-layout-${width}-${step}" PROPERTIES
                ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 30)
        endforeach()
        add_test(NAME "qml-onboarding-resolution-${width}" COMMAND opennow-qt
            --smoke-test --allow-multiple-instances --desktop --route home
            --smoke-onboarding --onboarding-ui-check --onboarding-step 1 --onboarding-resolution-expanded
            --smoke-width ${width} --smoke-height 540 --onboarding-ui-scale 1.25 --reduced-motion)
        set_tests_properties("qml-onboarding-resolution-${width}" PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 30)
    endforeach()
    foreach(width 960 1440)
        if(width EQUAL 960)
            set(awdl_height 540)
            set(awdl_scale 1.25)
        else()
            set(awdl_height 900)
            set(awdl_scale 1)
        endif()
        add_test(NAME "qml-onboarding-awdl-${width}" COMMAND opennow-qt
            --smoke-test --allow-multiple-instances --desktop --route home
            --smoke-onboarding --onboarding-awdl-check --onboarding-step 2
            --smoke-width ${width} --smoke-height ${awdl_height}
            --onboarding-ui-scale ${awdl_scale} --reduced-motion)
        set_tests_properties("qml-onboarding-awdl-${width}" PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 20)
    endforeach()
    add_test(NAME qml-onboarding-awdl-fullscreen COMMAND opennow-qt
        --smoke-test --allow-multiple-instances --desktop --route home
        --smoke-onboarding --onboarding-awdl-check --onboarding-step 2
        --onboarding-awdl-fullscreen --reduced-motion)
    set_tests_properties(qml-onboarding-awdl-fullscreen PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 20)
    add_test(NAME qml-onboarding-login-scroll COMMAND opennow-qt
        --smoke-test --allow-multiple-instances --desktop --route home
        --smoke-onboarding --onboarding-scroll-check --onboarding-login
        --smoke-width 960 --smoke-height 540 --reduced-motion)
    set_tests_properties(qml-onboarding-login-scroll PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 20)
    foreach(step RANGE 0 3)
        add_test(NAME "qml-onboarding-scroll-${step}" COMMAND opennow-qt
            --smoke-test --allow-multiple-instances --desktop --route home
            --smoke-onboarding --onboarding-scroll-check --onboarding-step ${step}
            --smoke-width 960 --smoke-height 540 --onboarding-ui-scale 1.25 --reduced-motion)
        set_tests_properties("qml-onboarding-scroll-${step}" PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 20)
    endforeach()
    foreach(width 960 1440)
        add_test(NAME "qml-onboarding-${width}" COMMAND opennow-qt
            --smoke-test --allow-multiple-instances --desktop --route home
            --smoke-onboarding --smoke-width ${width} --reduced-motion)
        set_tests_properties("qml-onboarding-${width}" PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 20)
        foreach(step RANGE 0 3)
            add_test(NAME "qml-onboarding-render-${width}-${step}" COMMAND opennow-qt
                --smoke-test --allow-multiple-instances --desktop --route home
                --smoke-onboarding --onboarding-step ${step} --smoke-width ${width} --reduced-motion)
            set_tests_properties("qml-onboarding-render-${width}-${step}" PROPERTIES
                ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 20)
        endforeach()
    endforeach()
    qt_add_executable(opennow-streamtoasts-tests tests/tst_streamtoasts.cpp)
    target_link_libraries(opennow-streamtoasts-tests PRIVATE Qt6::QuickTest Qt6::Quick)
    target_compile_definitions(opennow-streamtoasts-tests PRIVATE
        OPENNOW_QML_SOURCE_DIR="${CMAKE_CURRENT_SOURCE_DIR}/qml")
    qt_add_resources(opennow-streamtoasts-tests "stream-toast-test-assets"
        PREFIX "/qt/qml/OpenNOW" FILES ${OPENNOW_CONTROLLER_ICON_FILES})
    add_test(NAME opennow-streamtoasts-tests COMMAND opennow-streamtoasts-tests
        -input "${CMAKE_CURRENT_SOURCE_DIR}/tests/streamtoasts")
    set_tests_properties(opennow-streamtoasts-tests PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 30)
    qt_add_executable(opennow-controllericons-tests tests/tst_controllericons.cpp)
    target_link_libraries(opennow-controllericons-tests PRIVATE Qt6::QuickTest Qt6::Quick)
    target_compile_definitions(opennow-controllericons-tests PRIVATE
        OPENNOW_QML_SOURCE_DIR="${CMAKE_CURRENT_SOURCE_DIR}/qml")
    qt_add_resources(opennow-controllericons-tests "controller-icon-test-assets"
        PREFIX "/qt/qml/OpenNOW" FILES ${OPENNOW_CONTROLLER_ICON_FILES} ${OPENNOW_KEYBOARD_ICON_FILES})
    add_test(NAME opennow-controllericons-tests COMMAND opennow-controllericons-tests
        -input "${CMAKE_CURRENT_SOURCE_DIR}/tests/controllericons")
    set_tests_properties(opennow-controllericons-tests PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 30)
    qt_add_executable(opennow-consoleactions-tests
        tests/tst_consoleactions.cpp src/app/AppController.cpp src/app/AppController.h)
    target_include_directories(opennow-consoleactions-tests PRIVATE src)
    target_link_libraries(opennow-consoleactions-tests PRIVATE Qt6::QuickTest Qt6::Quick)
    target_compile_definitions(opennow-consoleactions-tests PRIVATE
        OPENNOW_QML_SOURCE_DIR="${CMAKE_CURRENT_SOURCE_DIR}/qml"
        OPENNOW_CONSOLE_ACTION_TEST_DIR="${CMAKE_CURRENT_SOURCE_DIR}/tests/consoleactions")
    qt_add_resources(opennow-consoleactions-tests "console-action-test-assets"
        PREFIX "/qt/qml/OpenNOW" FILES ${OPENNOW_CONTROLLER_ICON_FILES} ${OPENNOW_KEYBOARD_ICON_FILES}
        res/fonts/Nunito-Variable.ttf res/icons/nav-home.svg res/icons/nav-library.svg
        res/icons/nav-friends.svg res/icons/nav-settings.svg res/icons/nav-computer.svg
        res/icons/store-steam.svg)
    add_test(NAME opennow-consoleactions-tests COMMAND opennow-consoleactions-tests
        -input "${CMAKE_CURRENT_SOURCE_DIR}/tests/consoleactions")
    set_tests_properties(opennow-consoleactions-tests PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen;QSG_RHI_BACKEND=software;QT_QUICK_CONTROLS_STYLE=Basic" TIMEOUT 30)
    qt_add_executable(opennow-theme-tests tests/tst_theme.cpp)
    target_link_libraries(opennow-theme-tests PRIVATE Qt6::QuickTest Qt6::Quick)
    target_compile_definitions(opennow-theme-tests PRIVATE
        OPENNOW_QML_SOURCE_DIR="${CMAKE_CURRENT_SOURCE_DIR}/qml")
    qt_add_resources(opennow-theme-tests "theme-test-assets"
        PREFIX "/qt/qml/OpenNOW" FILES ${OPENNOW_KEYBOARD_ICON_FILES}
        res/brand/opennow-mark.png res/icons/desktop-play.svg
        res/icons/store-steam.svg res/icons/store-epic.svg res/icons/store-xbox.svg)
    add_test(NAME opennow-theme-tests COMMAND opennow-theme-tests
        -input "${CMAKE_CURRENT_SOURCE_DIR}/tests/theme")
    set_tests_properties(opennow-theme-tests PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 30)
    qt_add_resources(opennow-qt "theme-settings-acceptance"
        PREFIX "/acceptance" BASE tests FILES tests/ThemeSettingsAcceptance.qml)
    qt_add_resources(opennow-qt "pending-settings-client"
        PREFIX "/acceptance" BASE tests FILES tests/PendingSettingsClient.qml)
    qt_add_resources(opennow-qt "gpu-settings-acceptance"
        PREFIX "/acceptance" BASE tests FILES tests/GpuSettingsAcceptance.qml)
    foreach(surface desktop console)
        foreach(count 0 1 2 3)
            add_test(NAME "qml-gpu-settings-${surface}-${count}"
                COMMAND opennow-qt --smoke-test --allow-multiple-instances --${surface}
                    --route settings-video --smoke-gpu-count ${count} --reduced-motion)
            set_tests_properties("qml-gpu-settings-${surface}-${count}" PROPERTIES
                ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 20)
        endforeach()
    endforeach()
    qt_add_resources(opennow-qt "upscaling-acceptance"
        PREFIX "/acceptance" BASE tests FILES tests/UpscalingAcceptance.qml)
    add_test(NAME qml-upscaling
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
            --route settings-streaming --smoke-upscaling --reduced-motion)
    set_tests_properties(qml-upscaling PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 10)
    foreach(width 960 1440)
        foreach(mode dark light)
            set(theme_mode_args)
            if(mode STREQUAL "light")
                list(APPEND theme_mode_args --smoke-light-theme)
            endif()
            add_test(NAME "qml-theme-settings-${width}-${mode}"
                COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
                    --route settings-themes --smoke-theme-settings --reduced-motion
                    --smoke-width ${width} ${theme_mode_args})
            set_tests_properties("qml-theme-settings-${width}-${mode}" PROPERTIES
                ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 15)
        endforeach()
    endforeach()
    qt_add_executable(opennow-framepacer-tests tests/tst_framepacer.cpp)
    target_include_directories(opennow-framepacer-tests PRIVATE src)
    target_link_libraries(opennow-framepacer-tests PRIVATE Qt6::Test)
    add_test(NAME opennow-framepacer-tests COMMAND opennow-framepacer-tests -o -,txt)
    qt_add_executable(opennow-streampresenttimings-tests tests/tst_streampresenttimings.cpp)
    target_include_directories(opennow-streampresenttimings-tests PRIVATE src)
    target_link_libraries(opennow-streampresenttimings-tests PRIVATE Qt6::Test)
    add_test(NAME opennow-streampresenttimings-tests COMMAND opennow-streampresenttimings-tests -o -,txt)
    qt_add_executable(opennow-streampresentation-tests tests/tst_streampresentation.cpp)
    target_include_directories(opennow-streampresentation-tests PRIVATE src)
    target_link_libraries(opennow-streampresentation-tests PRIVATE Qt6::Test)
    add_test(NAME opennow-streampresentation-tests COMMAND opennow-streampresentation-tests -o -,txt)
    qt_add_executable(opennow-streampresentationfeedback-tests tests/tst_streampresentationfeedback.cpp)
    target_include_directories(opennow-streampresentationfeedback-tests PRIVATE src)
    target_link_libraries(opennow-streampresentationfeedback-tests PRIVATE Qt6::Test)
    add_test(NAME opennow-streampresentationfeedback-tests
        COMMAND opennow-streampresentationfeedback-tests -o -,txt)
    qt_add_executable(opennow-senderpacing-tests tests/tst_senderpacing.cpp)
    target_include_directories(opennow-senderpacing-tests PRIVATE src)
    target_link_libraries(opennow-senderpacing-tests PRIVATE Qt6::Test)
    add_test(NAME opennow-senderpacing-tests COMMAND opennow-senderpacing-tests -o -,txt)
    qt_add_executable(opennow-fsrupscaler-tests tests/tst_fsrupscaler.cpp)
    target_include_directories(opennow-fsrupscaler-tests PRIVATE src)
    target_link_libraries(opennow-fsrupscaler-tests PRIVATE Qt6::Test Qt6::Gui Qt6::GuiPrivate)
    qt_add_shaders(opennow-fsrupscaler-tests "opennow-fsr-composition-test-shaders"
        PREFIX "/opennow/shaders" BASE "shaders"
        FILES shaders/framegen.vert shaders/streamvideo.vert shaders/streamvideo.frag)
    opennow_add_fsr_shaders(opennow-fsrupscaler-tests)
    qt_add_executable(opennow-flyhighpolicy-tests
        tests/tst_flyhighpolicy.cpp src/streaming/rendering/FlyHighNetwork.cpp
        src/streaming/rendering/StreamFrameInterpolator.cpp)
    target_include_directories(opennow-flyhighpolicy-tests PRIVATE src)
    target_link_libraries(opennow-flyhighpolicy-tests PRIVATE Qt6::Test Qt6::GuiPrivate)
    target_compile_definitions(opennow-flyhighpolicy-tests PRIVATE
        OPENNOW_QT_SOURCE_DIR="${CMAKE_CURRENT_SOURCE_DIR}")
    add_test(NAME opennow-flyhighpolicy-tests COMMAND opennow-flyhighpolicy-tests -o -,txt)
    set_tests_properties(opennow-flyhighpolicy-tests PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 30)
    qt_add_executable(opennow-frameinterpolator-tests
        tests/tst_frameinterpolator.cpp
        src/streaming/rendering/StreamFrameInterpolator.cpp
        src/streaming/rendering/FlyHighNetwork.cpp)
    target_include_directories(opennow-frameinterpolator-tests PRIVATE src)
    target_link_libraries(opennow-frameinterpolator-tests PRIVATE
        Qt6::Test Qt6::Core Qt6::Gui Qt6::GuiPrivate)
    qt_add_shaders(opennow-frameinterpolator-tests "opennow-framegen-test-shaders"
        PREFIX "/opennow/shaders" BASE "shaders" FILES ${OPENNOW_STREAM_SHADERS})
    if(CMAKE_SYSTEM_NAME STREQUAL "Linux")
        find_program(OPENNOW_XVFB_RUN xvfb-run)
    endif()
    if(OPENNOW_XVFB_RUN)
        add_test(NAME opennow-fsrupscaler-tests
            COMMAND "${OPENNOW_XVFB_RUN}" -a "$<TARGET_FILE:opennow-fsrupscaler-tests>" -o -,txt)
        set_tests_properties(opennow-fsrupscaler-tests PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=xcb")
        add_test(NAME opennow-hdrcolor-tests
            COMMAND "${OPENNOW_XVFB_RUN}" -a "$<TARGET_FILE:opennow-hdrcolor-tests>" -o -,txt)
        set_tests_properties(opennow-hdrcolor-tests PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=xcb")
        add_test(NAME opennow-frameinterpolator-tests
            COMMAND "${OPENNOW_XVFB_RUN}" -a "$<TARGET_FILE:opennow-frameinterpolator-tests>" -o -,txt)
        set_tests_properties(opennow-frameinterpolator-tests PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=xcb")
    else()
        add_test(NAME opennow-fsrupscaler-tests COMMAND opennow-fsrupscaler-tests -o -,txt)
        add_test(NAME opennow-hdrcolor-tests COMMAND opennow-hdrcolor-tests -o -,txt)
        add_test(NAME opennow-frameinterpolator-tests COMMAND opennow-frameinterpolator-tests -o -,txt)
        if(WIN32 OR CMAKE_SYSTEM_NAME STREQUAL "Linux")
            set_tests_properties(opennow-frameinterpolator-tests opennow-fsrupscaler-tests
                PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen")
        endif()
    endif()
    if(WIN32)
        set_tests_properties(opennow-hdrcolor-tests PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=windows;QT_FORCE_STDERR_LOGGING=1")
    endif()
    set_tests_properties(opennow-hdrcolor-tests PROPERTIES TIMEOUT 60)
    set_tests_properties(opennow-frameinterpolator-tests PROPERTIES TIMEOUT 60)
    set_tests_properties(opennow-fsrupscaler-tests PROPERTIES TIMEOUT 60)
    if(WIN32)
        set_tests_properties(opennow-frameinterpolator-tests PROPERTIES
            RUN_SERIAL TRUE TIMEOUT 180)
    endif()
    qt_add_executable(opennow-framegenerationbenchmark-tests
        tests/tst_framegenerationbenchmark.cpp
        src/streaming/rendering/FrameGenerationBenchmark.cpp
        src/streaming/rendering/StreamFrameInterpolator.cpp
        src/streaming/rendering/FlyHighNetwork.cpp)
    target_include_directories(opennow-framegenerationbenchmark-tests PRIVATE src)
    target_link_libraries(opennow-framegenerationbenchmark-tests PRIVATE
        Qt6::Test Qt6::Core Qt6::Gui Qt6::GuiPrivate)
    qt_add_shaders(opennow-framegenerationbenchmark-tests "opennow-framegen-benchmark-test-shaders"
        PREFIX "/opennow/shaders" BASE "shaders" FILES ${OPENNOW_STREAM_SHADERS})
    if(OPENNOW_XVFB_RUN)
        add_test(NAME opennow-framegenerationbenchmark-tests
            COMMAND "${OPENNOW_XVFB_RUN}" -a "$<TARGET_FILE:opennow-framegenerationbenchmark-tests>" -o -,txt
                -o "${CMAKE_CURRENT_BINARY_DIR}/Testing/Temporary/frame-generation-benchmark-results.xml,junitxml")
        set_tests_properties(opennow-framegenerationbenchmark-tests PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=xcb")
    else()
        add_test(NAME opennow-framegenerationbenchmark-tests
            COMMAND opennow-framegenerationbenchmark-tests -o -,txt
                -o "${CMAKE_CURRENT_BINARY_DIR}/Testing/Temporary/frame-generation-benchmark-results.xml,junitxml")
        if(WIN32 OR CMAKE_SYSTEM_NAME STREQUAL "Linux")
            set_tests_properties(opennow-framegenerationbenchmark-tests
                PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen")
        endif()
    endif()
    set_tests_properties(opennow-framegenerationbenchmark-tests PROPERTIES TIMEOUT 120)
    if(WIN32)
        set_tests_properties(opennow-framegenerationbenchmark-tests PROPERTIES RUN_SERIAL TRUE)
    endif()
    qt_add_executable(opennow-streamcolor-tests tests/tst_streamcolor.cpp)
    target_include_directories(opennow-streamcolor-tests PRIVATE src)
    target_link_libraries(opennow-streamcolor-tests PRIVATE
        Qt6::Test Qt6::Core Qt6::Gui Qt6::GuiPrivate)
    qt_add_shaders(opennow-streamcolor-tests "opennow-streamcolor-test-shaders"
        PREFIX "/opennow/shaders" BASE "shaders"
        FILES shaders/streamvideo.vert shaders/streamvideo.frag)
    if(OPENNOW_XVFB_RUN)
        add_test(NAME opennow-streamcolor-tests
            COMMAND "${OPENNOW_XVFB_RUN}" -a "$<TARGET_FILE:opennow-streamcolor-tests>" -o -,txt)
        set_tests_properties(opennow-streamcolor-tests PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=xcb")
    else()
        add_test(NAME opennow-streamcolor-tests COMMAND opennow-streamcolor-tests -o -,txt)
        if(WIN32 OR CMAKE_SYSTEM_NAME STREQUAL "Linux")
            set_tests_properties(opennow-streamcolor-tests PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen")
        endif()
    endif()
    set_tests_properties(opennow-streamcolor-tests PROPERTIES TIMEOUT 60)
    qt_add_resources(opennow-qt "region-ping-acceptance"
        PREFIX "/acceptance" BASE tests FILES tests/CatalogSyncAcceptance.qml tests/LibraryErrorAcceptance.qml tests/OwnershipAcceptance.qml tests/CommandSearchAcceptance.qml tests/GameDetailsLayoutAcceptance.qml tests/PushInvalidationAcceptance.qml
        tests/GameLabelsAcceptance.qml)
    foreach(details_size normal short)
        if(details_size STREQUAL "normal")
            set(details_width 1440)
            set(details_height 900)
        else()
            set(details_width 960)
            set(details_height 540)
        endif()
        foreach(details_scale 1 1.25 1.5)
            foreach(details_state owned unowned)
                add_test(NAME qml-game-details-${details_size}-${details_scale}-${details_state} COMMAND opennow-qt
                    --smoke-test --allow-multiple-instances --desktop --route home --reduced-motion
                    --smoke-game-details-layout --details-${details_state} --details-scale ${details_scale}
                    --smoke-width ${details_width} --smoke-height ${details_height})
                set_tests_properties(qml-game-details-${details_size}-${details_scale}-${details_state} PROPERTIES
                    ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 30)
            endforeach()
        endforeach()
    endforeach()
    foreach(report_motion normal reduced)
        set(report_motion_args)
        if(report_motion STREQUAL "reduced")
            list(APPEND report_motion_args --reduced-motion)
        endif()
        add_test(NAME qml-desktop-session-report-focus-${report_motion} COMMAND opennow-qt
            --smoke-test --allow-multiple-instances --desktop --route home
            --smoke-game-details-layout --details-owned --details-session-report
            --smoke-width 1280 --smoke-height 800 ${report_motion_args})
        set_tests_properties(qml-desktop-session-report-focus-${report_motion} PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 30)
    endforeach()
    add_test(NAME qml-desktop-session-report-compact COMMAND opennow-qt
        --smoke-test --allow-multiple-instances --desktop --route home --reduced-motion
        --smoke-game-details-layout --details-owned --details-session-report
        --smoke-width 960 --smoke-height 540)
    set_tests_properties(qml-desktop-session-report-compact PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 30)
    foreach(labels_width 960 1600)
        if(labels_width EQUAL 960)
            set(labels_height 600)
        else()
            set(labels_height 900)
        endif()
        add_test(NAME qml-game-labels-${labels_width} COMMAND opennow-qt
            --smoke-test --allow-multiple-instances --desktop --route library --smoke-game-labels
            --smoke-width ${labels_width} --smoke-height ${labels_height} --reduced-motion)
        set_tests_properties(qml-game-labels-${labels_width} PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 30)
    endforeach()
    foreach(search_case compact normal scaled-light)
        if(search_case STREQUAL "normal")
            set(search_width 1440)
            set(search_height 900)
        else()
            set(search_width 960)
            set(search_height 720)
        endif()
        add_test(NAME qml-command-search-${search_case} COMMAND opennow-qt
            --smoke-test --allow-multiple-instances --desktop --route home --smoke-command-search
            --search-${search_case} --smoke-width ${search_width} --smoke-height ${search_height} --reduced-motion)
        set_tests_properties(qml-command-search-${search_case} PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 30)
    endforeach()
    foreach(surface desktop console)
        foreach(width 960 1440)
            if(width EQUAL 960)
                set(ownership_height 720)
            else()
                set(ownership_height 900)
            endif()
            foreach(state confirmation error)
                add_test(NAME qml-ownership-${surface}-${width}-${state} COMMAND opennow-qt
                    --smoke-test --allow-multiple-instances --${surface} --route game-detail
                    --smoke-ownership --ownership-${state} --smoke-width ${width} --smoke-height ${ownership_height} --reduced-motion)
                set_tests_properties(qml-ownership-${surface}-${width}-${state} PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 30)
            endforeach()
        endforeach()
    endforeach()
    foreach(width 960 1600)
        if(width EQUAL 960)
            set(library_error_height 540)
        else()
            set(library_error_height 900)
        endif()
        foreach(scale 1 1.5)
            add_test(NAME qml-library-error-${width}-${scale} COMMAND opennow-qt
                --smoke-test --allow-multiple-instances --console --route library
                --smoke-library-error --smoke-width ${width} --smoke-height ${library_error_height} --reduced-motion)
            set_tests_properties(qml-library-error-${width}-${scale} PROPERTIES
                ENVIRONMENT "QT_QPA_PLATFORM=offscreen;QT_SCALE_FACTOR=${scale}" TIMEOUT 15)
        endforeach()
    endforeach()
    foreach(width 960 1440)
        add_test(NAME qml-catalog-sync-${width} COMMAND opennow-qt
            --smoke-test --allow-multiple-instances --desktop --route library
            --smoke-catalog-sync --smoke-width ${width} --smoke-height 900 --reduced-motion)
        set_tests_properties(qml-catalog-sync-${width} PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 30)
        foreach(route settings-account game-detail)
            add_test(NAME qml-catalog-notice-${route}-${width} COMMAND opennow-qt
                --smoke-test --allow-multiple-instances --desktop --route ${route}
                --smoke-catalog-sync --smoke-width ${width} --smoke-height 900 --reduced-motion)
            set_tests_properties(qml-catalog-notice-${route}-${width} PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 30)
        endforeach()
        add_test(NAME qml-push-invalidation-${width} COMMAND opennow-qt
            --smoke-test --allow-multiple-instances --desktop --route library
            --smoke-push-invalidation --smoke-width ${width} --smoke-height 900 --reduced-motion)
        set_tests_properties(qml-push-invalidation-${width} PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 30)
    endforeach()
    qt_add_resources(opennow-qt "store-paging-acceptance"
        PREFIX "/acceptance" BASE tests FILES tests/RegionPingAcceptance.qml tests/RegionChoicesAcceptance.qml tests/RegionDisplayAcceptance.qml tests/StorePagingAcceptance.qml tests/BackendAvailabilityAcceptance.qml tests/StreamRecoveryAcceptance.qml tests/IdleModeAcceptance.qml tests/FrameGenerationAcceptance.qml tests/AudioOutputAcceptance.qml tests/CollectionsAcceptance.qml tests/SteamBigPictureAcceptance.qml tests/PersistentInGameSettingsAcceptance.qml tests/NetworkTestAcceptance.qml tests/SaveBandwidthAcceptance.qml tests/StoreLaunchAcceptance.qml tests/ControllerMetadataAcceptance.qml tests/MicrophoneAcceptance.qml tests/DesktopAntiAfkAcceptance.qml tests/DesktopStreamControllersAcceptance.qml tests/SteamLayoutControlsAcceptance.qml tests/SteamLayoutSearchAcceptance.qml tests/RecordingAcceptance.qml tests/ShortcutsAcceptance.qml tests/ConsoleSettingsAcceptance.qml)
    add_test(NAME qml-account-shortcuts
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop --route home
            --smoke-paper-design --smoke-accounts 4 --smoke-account-shortcuts --reduced-motion)
    set_tests_properties(qml-account-shortcuts PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 15)
    foreach(account_state IN ITEMS launch expired switching pin manage remove many console)
        if(account_state STREQUAL "many")
            set(account_args --desktop --smoke-accounts 8)
        elseif(account_state STREQUAL "console")
            set(account_args --console --smoke-accounts 4)
        else()
            set(account_args --desktop --smoke-accounts 4 --smoke-account-state ${account_state})
        endif()
        add_test(NAME qml-account-picker-${account_state}
            COMMAND opennow-qt --smoke-test --allow-multiple-instances --route accounts
                --smoke-paper-design ${account_args} --reduced-motion
                --screenshot ${CMAKE_CURRENT_BINARY_DIR}/account-picker-${account_state}.png)
        set_tests_properties(qml-account-picker-${account_state} PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 15)
    endforeach()
    add_test(NAME qml-account-switch-confirm-light
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop --route home
            --smoke-accounts 2 --smoke-account-state switch-confirm --smoke-light-theme
            --smoke-account-chrome-check --smoke-width 1440 --smoke-height 900 --reduced-motion
            --screenshot ${CMAKE_CURRENT_BINARY_DIR}/account-switch-confirm-light.png)
    add_test(NAME qml-account-picker-fit-960
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop --route accounts
            --smoke-accounts 8 --smoke-settings-scale 1.25 --smoke-account-chrome-check
            --smoke-width 960 --smoke-height 540 --reduced-motion
            --screenshot ${CMAKE_CURRENT_BINARY_DIR}/account-picker-fit-960.png)
    add_test(NAME qml-account-switcher-fit-960
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop --route home
            --smoke-accounts 8 --smoke-account-state switcher --smoke-settings-scale 1.25
            --smoke-account-chrome-check --smoke-width 960 --smoke-height 540 --reduced-motion
            --screenshot ${CMAKE_CURRENT_BINARY_DIR}/account-switcher-fit-960.png)
    add_test(NAME qml-account-picker-error-960
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop --route accounts
            --smoke-accounts 8 --smoke-account-state switch-error --smoke-settings-scale 1.25
            --smoke-account-chrome-check --smoke-width 960 --smoke-height 540 --reduced-motion
            --screenshot ${CMAKE_CURRENT_BINARY_DIR}/account-picker-error-960.png)
    add_test(NAME qml-settings-rail-fit-1440
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop --route settings
            --smoke-paper-design --smoke-settings-scale 1.25 --smoke-settings-rail-check
            --smoke-width 1440 --smoke-height 900 --reduced-motion
            --screenshot ${CMAKE_CURRENT_BINARY_DIR}/settings-rail-fit-1440.png)
    add_test(NAME qml-settings-rail-fit-1920
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop --route settings
            --smoke-paper-design --smoke-settings-scale 1.25 --smoke-settings-rail-check
            --smoke-width 1920 --smoke-height 1080 --reduced-motion
            --screenshot ${CMAKE_CURRENT_BINARY_DIR}/settings-rail-fit-1920.png)
    set_tests_properties(qml-account-switch-confirm-light qml-account-picker-fit-960 qml-account-switcher-fit-960
        qml-account-picker-error-960 qml-settings-rail-fit-1440 qml-settings-rail-fit-1920
        PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 20)
    add_test(NAME qml-console-settings
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --console
            --route settings-video --smoke-console-settings --reduced-motion)
    set_tests_properties(qml-console-settings PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 15)
    add_test(NAME qml-recording
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
            --route settings --smoke-recording --reduced-motion)
    set_tests_properties(qml-recording PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 10)
    add_test(NAME qml-shortcuts
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
            --route settings --smoke-shortcuts --reduced-motion)
    set_tests_properties(qml-shortcuts PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 10)
    add_test(NAME qml-microphone
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
            --route settings-audio --smoke-microphone --reduced-motion)
    set_tests_properties(qml-microphone PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 10)
    add_test(NAME qml-desktop-anti-afk
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
            --route stream --smoke-desktop-anti-afk --reduced-motion)
    set_tests_properties(qml-desktop-anti-afk PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 10)
    qt_add_resources(opennow-qt flight_controls_acceptance
        PREFIX "/acceptance" BASE tests FILES tests/FlightControlsAcceptance.qml)
    foreach(flight_state connected light-ready empty supported-expanded forwarding-off badges drawer-home drawer-controllers stats-expanded stream-clear)
        set(flight_route settings-input)
        if(flight_state MATCHES "^(drawer-|stats-expanded|stream-clear|badges)")
            set(flight_route stream)
        endif()
        foreach(flight_mode windowed fullscreen)
            set(flight_args --smoke-test --allow-multiple-instances --desktop
                --route ${flight_route} --smoke-flight-controls --flight-state ${flight_state} --reduced-motion)
            if(flight_mode STREQUAL "fullscreen")
                list(APPEND flight_args --flight-fullscreen)
            endif()
            add_test(NAME "qml-flight-controls-${flight_state}-${flight_mode}"
                COMMAND opennow-qt ${flight_args})
            set_tests_properties("qml-flight-controls-${flight_state}-${flight_mode}" PROPERTIES
                ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 20)
        endforeach()
    endforeach()
    add_test(NAME qml-desktop-stream-controllers
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
            --route stream --smoke-stream-controllers --reduced-motion)
    set_tests_properties(qml-desktop-stream-controllers PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 20)
    add_test(NAME qml-steam-layout-controls
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
            --route controllers --smoke-steam-layout-controls --reduced-motion)
    set_tests_properties(qml-steam-layout-controls PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 20)
    add_test(NAME qml-steam-layout-search
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
            --route controllers --smoke-steam-layout-search --reduced-motion)
    set_tests_properties(qml-steam-layout-search PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 30)
    add_test(NAME qml-steam-layout-search-stream
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
            --route stream --smoke-steam-layout-search --reduced-motion)
    set_tests_properties(qml-steam-layout-search-stream PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 30)
    foreach(window_mode windowed fullscreen)
        set(menu_args --smoke-test --allow-multiple-instances --desktop --route stream
            --smoke-stream-controllers --controller-scene main-generation-pointer --reduced-motion)
        if(window_mode STREQUAL "fullscreen")
            list(APPEND menu_args --fullscreen)
        endif()
        add_test(NAME qml-desktop-stream-menu-navigation-${window_mode} COMMAND opennow-qt ${menu_args})
        set_tests_properties(qml-desktop-stream-menu-navigation-${window_mode} PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 20)
    endforeach()
    foreach(surface desktop console)
        set(microphone_settings_route settings-audio)
        set(microphone_overlay desktop-stream-menu)
        if(surface STREQUAL "console")
            set(microphone_settings_route settings-input)
            set(microphone_overlay guide-session)
        endif()
        add_test(NAME qml-microphone-settings-${surface}
            COMMAND opennow-qt --smoke-test --allow-multiple-instances --${surface}
                --route ${microphone_settings_route} --smoke-microphone-supported --reduced-motion)
        add_test(NAME qml-microphone-muted-${surface}
            COMMAND opennow-qt --smoke-test --allow-multiple-instances --${surface}
                --route stream --overlay ${microphone_overlay} --smoke-microphone-muted --reduced-motion)
        set_tests_properties(qml-microphone-settings-${surface} qml-microphone-muted-${surface}
            PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 10)
    endforeach()
    add_test(NAME qml-audio-output
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
            --route settings-audio --smoke-audio-output --reduced-motion)
    set_tests_properties(qml-audio-output PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 10)
    qt_add_resources(opennow-qt "background-stream-acceptance"
        PREFIX "/acceptance" BASE tests FILES tests/BackgroundStreamAcceptance.qml)
    add_test(NAME qml-background-stream
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
            --route settings-audio --smoke-background-stream --reduced-motion)
    set_tests_properties(qml-background-stream PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 10)
    foreach(width 960 1440)
        add_test(NAME "qml-collections-${width}"
            COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
                --route library --smoke-collections --smoke-width ${width} --reduced-motion)
        set_tests_properties("qml-collections-${width}" PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 15)
        add_test(NAME "qml-collections-light-${width}"
            COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
                --route library --smoke-collections --smoke-light-theme --smoke-width ${width} --reduced-motion)
        set_tests_properties("qml-collections-light-${width}" PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 15)
    endforeach()
    add_test(NAME qml-controller-metadata
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
            --route settings-input --smoke-controller-metadata --reduced-motion)
    set_tests_properties(qml-controller-metadata PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 10)
    qt_add_resources(opennow-qt "language-settings-acceptance"
        PREFIX "/acceptance" BASE tests FILES tests/LanguageSettingsAcceptance.qml)
    foreach(surface desktop console)
        foreach(width 900 1400)
            add_test(NAME qml-language-settings-${surface}-${width}
                COMMAND opennow-qt --smoke-test --allow-multiple-instances --${surface}
                    --route settings-input --smoke-language-settings --smoke-width ${width} --reduced-motion)
            set_tests_properties(qml-language-settings-${surface}-${width} PROPERTIES
                ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 15)
        endforeach()
        add_test(NAME qml-language-colors-${surface}
            COMMAND opennow-qt --smoke-test --allow-multiple-instances --${surface}
                --route settings-streaming --smoke-language-settings --language-colors --reduced-motion)
        set_tests_properties(qml-language-colors-${surface} PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 15)
        add_test(NAME qml-language-hdr-invalidation-${surface}
            COMMAND opennow-qt --smoke-test --allow-multiple-instances --${surface}
                --route settings-input --smoke-language-settings --language-hdr-invalidation --reduced-motion)
        set_tests_properties(qml-language-hdr-invalidation-${surface} PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 15)
    endforeach()
    add_test(NAME qml-language-settings-scaled-light
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
            --route settings-input --smoke-language-settings --smoke-light-theme --smoke-width 1400 --reduced-motion)
    set_tests_properties(qml-language-settings-scaled-light PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 15)
    add_test(NAME qml-language-keyboard-selection
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
            --route settings-input --smoke-language-settings --language-keyboard-selection --reduced-motion)
    set_tests_properties(qml-language-keyboard-selection PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 15)
    qt_add_resources(opennow-qt "frame-rate-settings-acceptance"
        PREFIX "/acceptance" BASE tests FILES tests/FrameRateSettingsAcceptance.qml)
    foreach(surface desktop console)
        if(surface STREQUAL "desktop")
            set(frame_rate_route settings-streaming)
        else()
            set(frame_rate_route settings-video)
        endif()
        foreach(width 900 1400)
            add_test(NAME qml-frame-rate-settings-${surface}-${width}
                COMMAND opennow-qt --smoke-test --allow-multiple-instances --${surface}
                    --route ${frame_rate_route} --smoke-frame-rate-settings --smoke-width ${width} --reduced-motion)
            set_tests_properties(qml-frame-rate-settings-${surface}-${width} PROPERTIES
                ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 15)
        endforeach()
    endforeach()
    qt_add_resources(opennow-qt "custom-background-acceptance"
        PREFIX "/acceptance" BASE tests FILES tests/CustomBackgroundAcceptance.qml)
    qt_add_resources(opennow-qt "stream-stats-acceptance"
        PREFIX "/acceptance" BASE tests FILES tests/StreamStatsAcceptance.qml)
    qt_add_resources(opennow-qt "stream-stats-v2-acceptance"
        PREFIX "/acceptance" BASE tests FILES tests/StreamStatsV2Acceptance.qml)
    qt_add_resources(opennow-qt "flight-stats-status-acceptance"
        PREFIX "/acceptance" BASE tests FILES tests/FlightStatsStatusAcceptance.qml)
    foreach(mode compact expanded)
        foreach(window_mode windowed fullscreen)
            set(flight_stats_args --smoke-test --allow-multiple-instances --desktop --route stream
                --smoke-flight-stats-status --smoke-stats-${mode} --reduced-motion)
            if(window_mode STREQUAL "fullscreen")
                list(APPEND flight_stats_args --fullscreen)
            endif()
            add_test(NAME qml-flight-stats-status-${mode}-${window_mode}
                COMMAND opennow-qt ${flight_stats_args})
            set_tests_properties(qml-flight-stats-status-${mode}-${window_mode} PROPERTIES
                ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 10)
        endforeach()
    endforeach()
    foreach(mode compact expanded degraded scaled)
        add_test(NAME qml-stream-stats-v2-${mode}
            COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
                --route stream --smoke-stream-stats-v2 --smoke-stats-${mode} --reduced-motion)
        set_tests_properties(qml-stream-stats-v2-${mode} PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 10)
    endforeach()
    foreach(mode compact expanded)
        add_test(NAME qml-stream-stats-${mode}
            COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
                --route stream --smoke-stream-stats --smoke-stats-${mode} --reduced-motion)
        set_tests_properties(qml-stream-stats-${mode} PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 10)
    endforeach()
    foreach(width 960 1600)
        add_test(NAME qml-custom-background-${width}
            COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
                --route settings-themes --smoke-custom-background --smoke-width ${width} --reduced-motion)
        set_tests_properties(qml-custom-background-${width} PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 10)
    endforeach()
    add_test(NAME qml-steam-big-picture
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
            --route settings-streaming --smoke-steam-big-picture --reduced-motion)
    set_tests_properties(qml-steam-big-picture PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 10)
    add_test(NAME qml-persistent-in-game-settings
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
            --route settings-streaming --smoke-persistent-in-game-settings --reduced-motion)
    set_tests_properties(qml-persistent-in-game-settings PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 10)
    add_test(NAME qml-network-test
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
            --route settings-network --smoke-network-test --reduced-motion)
    set_tests_properties(qml-network-test PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 10)
    add_test(NAME qml-save-bandwidth
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
            --route settings-streaming --smoke-save-bandwidth --reduced-motion)
    set_tests_properties(qml-save-bandwidth PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 10)
    foreach(width 960 1600)
        foreach(mode windowed fullscreen)
            set(store_launch_args)
            if(mode STREQUAL "fullscreen")
                list(APPEND store_launch_args --smoke-store-launch-fullscreen)
            endif()
            add_test(NAME qml-store-launch-${width}-${mode}
                COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
                    --route settings-account --smoke-store-launch --smoke-width ${width}
                    --reduced-motion ${store_launch_args})
            set_tests_properties(qml-store-launch-${width}-${mode} PROPERTIES
                ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 10)
        endforeach()
    endforeach()
    add_test(NAME qml-frame-generation
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
            --route settings-streaming --smoke-frame-generation --reduced-motion)
    set_tests_properties(qml-frame-generation PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 10)
    foreach(surface desktop console)
        add_test(NAME qml-frame-generation-stats-${surface}
            COMMAND opennow-qt --smoke-test --allow-multiple-instances --${surface}
                --route stream --smoke-frame-generation-stats --reduced-motion)
        set_tests_properties(qml-frame-generation-stats-${surface} PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 15)
    endforeach()
    add_test(NAME qml-idle-mode
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
            --route settings-streaming --smoke-idle-mode --reduced-motion)
    set_tests_properties(qml-idle-mode PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 10)
    add_test(NAME qml-stream-recovery
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
            --route settings-streaming --smoke-stream-recovery --reduced-motion)
    set_tests_properties(qml-stream-recovery PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 10)
    qt_add_resources(opennow-qt "stream-transition-acceptance"
        PREFIX "/acceptance" BASE tests FILES tests/StreamTransitionAcceptance.qml)
    qt_add_resources(opennow-qt "pointer-lock-hint-acceptance"
        PREFIX "/acceptance" BASE tests FILES tests/PointerLockHintAcceptance.qml)
    foreach(surface desktop console)
        set(pointer_lock_surface_args --${surface})
        add_test(NAME qml-pointer-lock-hint-${surface}
            COMMAND opennow-qt --smoke-test --allow-multiple-instances ${pointer_lock_surface_args}
                --route stream --smoke-pointer-lock --reduced-motion)
        set_tests_properties(qml-pointer-lock-hint-${surface} PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 10)
    endforeach()
    add_test(NAME qml-stream-recovery-fullscreen
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
            --route settings-streaming --smoke-stream-recovery --smoke-stream-recovery-fullscreen --reduced-motion)
    set_tests_properties(qml-stream-recovery-fullscreen PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 10)
    qt_add_resources(opennow-qt "bug-report-acceptance"
        PREFIX "/acceptance" BASE tests FILES tests/BugReportAcceptance.qml)
    add_test(NAME qml-bug-reports
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
            --route home --smoke-bug-reports --reduced-motion)
    set_tests_properties(qml-bug-reports PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 20)
    foreach(width 960 1600)
        foreach(scale 1 1.25)
            add_test(NAME "qml-bug-report-notice-${width}-${scale}"
                COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
                    --route home --smoke-bug-reports --bug-report-notice-check
                    --bug-report-scale ${scale} --smoke-width ${width} --smoke-height 540 --reduced-motion)
            set_tests_properties("qml-bug-report-notice-${width}-${scale}" PROPERTIES
                ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 20)
        endforeach()
    endforeach()
    qt_add_resources(opennow-qt "stream-end-notice-acceptance"
        PREFIX "/acceptance" BASE tests FILES tests/StreamEndNoticeAcceptance.qml)
    foreach(size_pair "960;540" "1600;900")
        list(GET size_pair 0 stream_end_width)
        list(GET size_pair 1 stream_end_height)
        add_test(NAME "qml-stream-end-notice-${stream_end_width}x${stream_end_height}"
            COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
                --route home --smoke-stream-end-notice-check --reduced-motion
                --smoke-width ${stream_end_width} --smoke-height ${stream_end_height})
        set_tests_properties("qml-stream-end-notice-${stream_end_width}x${stream_end_height}" PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 20)
    endforeach()
    qt_add_resources(opennow-qt "console-stream-end-notice-acceptance"
        PREFIX "/acceptance" BASE tests FILES tests/ConsoleStreamEndNoticeAcceptance.qml)
    qt_add_resources(opennow-qt "clock-skew-acceptance"
        PREFIX "/acceptance" BASE tests FILES tests/ClockSkewAcceptance.qml)
    qt_add_resources(opennow-qt "clock-skew-overlap-acceptance"
        PREFIX "/acceptance" BASE tests FILES tests/ClockSkewOverlapAcceptance.qml)
    foreach(order update-first clock-first)
        foreach(mode windowed fullscreen)
            set(clock_overlap_args --smoke-test --allow-multiple-instances --console --route home
                --smoke-clock-skew-overlap-check ${order} --reduced-motion)
            if(mode STREQUAL "fullscreen")
                list(APPEND clock_overlap_args --clock-overlap-fullscreen)
            endif()
            add_test(NAME "qml-clock-skew-overlap-${order}-${mode}" COMMAND opennow-qt ${clock_overlap_args})
            set_tests_properties("qml-clock-skew-overlap-${order}-${mode}" PROPERTIES
                ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 25)
        endforeach()
    endforeach()
    qt_add_resources(opennow-qt "titlebar-keyboard-acceptance"
        PREFIX "/acceptance" BASE tests FILES tests/WindowTitleBarAcceptance.qml)
    qt_add_resources(opennow-qt "literal-game-title-acceptance"
        PREFIX "/acceptance" BASE tests FILES tests/LiteralGameTitleAcceptance.qml)
    foreach(sink game-detail console-choice console-choice-description desktop-exit desktop-menu desktop-starting)
        set(title_surface --desktop)
        if(sink MATCHES "^(game-detail|console-choice|console-choice-description)$")
            set(title_surface --console)
        endif()
        add_test(NAME "qml-literal-game-title-${sink}"
            COMMAND opennow-qt --smoke-test --allow-multiple-instances ${title_surface}
                --route home --smoke-literal-game-title-check ${sink} --reduced-motion)
        set_tests_properties("qml-literal-game-title-${sink}" PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 20)
    endforeach()
    foreach(surface desktop console)
        foreach(check clock-skew titlebar-keyboard)
            add_test(NAME "qml-${check}-${surface}"
                COMMAND opennow-qt --smoke-test --allow-multiple-instances --${surface}
                    --route home --smoke-${check}-check --reduced-motion)
            set_tests_properties("qml-${check}-${surface}" PROPERTIES
                ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 20)
        endforeach()
    endforeach()
    foreach(size_pair "1280;720" "1920;1080")
        list(GET size_pair 0 console_end_width)
        list(GET size_pair 1 console_end_height)
        add_test(NAME "qml-console-stream-end-notice-${console_end_width}x${console_end_height}"
            COMMAND opennow-qt --smoke-test --allow-multiple-instances --console
                --route game-detail --smoke-console-stream-end-notice-check --reduced-motion
                --smoke-width ${console_end_width} --smoke-height ${console_end_height})
        set_tests_properties("qml-console-stream-end-notice-${console_end_width}x${console_end_height}" PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 30)
    endforeach()
    qt_add_resources(opennow-qt "queue-drop-acceptance"
        PREFIX "/acceptance" BASE tests FILES tests/QueueDropsAcceptance.qml)
    qt_add_resources(opennow-qt "color-format-acceptance"
        PREFIX "/acceptance" BASE tests FILES tests/ColorFormatAcceptance.qml)
    set(color_format_environment "QT_QPA_PLATFORM=offscreen")
    if(WIN32)
        set(color_format_environment "QT_QPA_PLATFORM=windows;QT_FORCE_STDERR_LOGGING=1")
    endif()
    foreach(surface desktop console)
        foreach(source decoder server)
            foreach(mode windowed fullscreen)
                set(color_format_args)
                if(source STREQUAL "server")
                    list(APPEND color_format_args --smoke-color-format-server)
                endif()
                if(mode STREQUAL "fullscreen")
                    list(APPEND color_format_args --smoke-color-format-fullscreen)
                endif()
                add_test(NAME "qml-color-format-${surface}-${source}-${mode}"
                    COMMAND opennow-qt --smoke-test --allow-multiple-instances --${surface}
                        --route stream --smoke-color-format --reduced-motion ${color_format_args})
                set_tests_properties("qml-color-format-${surface}-${source}-${mode}" PROPERTIES
                    ENVIRONMENT "${color_format_environment}" TIMEOUT 15)
            endforeach()
        endforeach()
    endforeach()
    foreach(mode windowed fullscreen)
        set(color_format_args)
        if(mode STREQUAL "fullscreen")
            list(APPEND color_format_args --smoke-color-format-fullscreen)
        endif()
        add_test(NAME "qml-color-format-menu-${mode}"
            COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
                --route stream --smoke-color-format --smoke-color-format-overlay
                --reduced-motion ${color_format_args})
        set_tests_properties("qml-color-format-menu-${mode}" PROPERTIES
            ENVIRONMENT "${color_format_environment}" TIMEOUT 15)
    endforeach()
    qt_add_resources(opennow-qt "stream-toast-pending-acceptance"
        PREFIX "/acceptance" BASE tests FILES tests/StreamToastPendingAcceptance.qml)
    qt_add_resources(opennow-qt "hdr-downgrade-acceptance"
        PREFIX "/acceptance" BASE tests FILES tests/HdrDowngradeAcceptance.qml)
    foreach(mode windowed fullscreen)
        set(hdr_downgrade_args)
        if(mode STREQUAL "fullscreen")
            list(APPEND hdr_downgrade_args --smoke-hdr-downgrade-fullscreen)
        endif()
        add_test(NAME "qml-hdr-downgrade-${mode}"
            COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
                --route stream --smoke-hdr-downgrade --reduced-motion ${hdr_downgrade_args})
        set_tests_properties("qml-hdr-downgrade-${mode}" PROPERTIES
            ENVIRONMENT "${color_format_environment}" TIMEOUT 15)
    endforeach()
    # The toast column only raises a notice while no blocking stream overlay is open, so the
    # decoder notice is pinned on the bare stream route at the three audited sizes: the wrapped
    # instruction must fit the column and stay inside the window.
    qt_add_resources(opennow-qt "decoder-notice-acceptance"
        PREFIX "/acceptance" BASE tests FILES tests/StreamDecoderNoticeAcceptance.qml)
    foreach(size_pair "960;540" "1440;900" "1920;1080")
        list(GET size_pair 0 decoder_notice_width)
        list(GET size_pair 1 decoder_notice_height)
        add_test(NAME "qml-decoder-notice-${decoder_notice_width}x${decoder_notice_height}"
            COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
                --route stream --smoke-decoder-notice --reduced-motion
                --smoke-width ${decoder_notice_width} --smoke-height ${decoder_notice_height}
                --screenshot ${CMAKE_CURRENT_BINARY_DIR}/decoder-notice-${decoder_notice_width}x${decoder_notice_height}.png)
        set_tests_properties("qml-decoder-notice-${decoder_notice_width}x${decoder_notice_height}" PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 20)
    endforeach()
    add_test(NAME "qml-stream-toast-pending-stats-overlay"
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
            --route stream --smoke-stream-toast-pending
            --overlay desktop-stream-stats-expanded
            --smoke-width 960 --smoke-height 540 --reduced-motion)
    set_tests_properties("qml-stream-toast-pending-stats-overlay" PROPERTIES
        ENVIRONMENT "${color_format_environment}" TIMEOUT 30)
    add_test(NAME "qml-stream-toast-overflow-queue"
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
            --route stream --smoke-stream-toast-pending --toast-overflow-queue
            --overlay desktop-stream-stats-expanded
            --smoke-width 960 --smoke-height 540 --reduced-motion)
    set_tests_properties("qml-stream-toast-overflow-queue" PROPERTIES
        ENVIRONMENT "${color_format_environment}" TIMEOUT 30)
    foreach(minimum_fixture color-format hdr-downgrade)
        add_test(NAME "qml-${minimum_fixture}-minimum-stats-overlay"
            COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
                --route stream --smoke-${minimum_fixture}
                --overlay desktop-stream-stats-expanded
                --smoke-width 960 --smoke-height 540 --reduced-motion)
        set_tests_properties("qml-${minimum_fixture}-minimum-stats-overlay" PROPERTIES
            ENVIRONMENT "${color_format_environment}" TIMEOUT 15)
    endforeach()
    foreach(width 960 1440)
        foreach(view stats report)
            set(queue_drop_args)
            if(view STREQUAL "report")
                list(APPEND queue_drop_args --smoke-queue-report)
            endif()
            add_test(NAME "qml-queue-drops-${width}-${view}"
                COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
                    --route settings-streaming --smoke-queue-drops --reduced-motion
                    --smoke-width ${width} ${queue_drop_args})
            set_tests_properties("qml-queue-drops-${width}-${view}" PROPERTIES
                ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 15)
        endforeach()
    endforeach()
    add_test(NAME qml-backend-availability
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
            --route settings-streaming --smoke-backend-availability --reduced-motion)
    set_tests_properties(qml-backend-availability PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 10)
    add_test(NAME qml-store-paging
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
            --route store --smoke-store-paging --reduced-motion)
    set_tests_properties(qml-store-paging PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 10)
    foreach(width 960 1440)
        foreach(motion normal reduced)
            set(store_motion_args)
            if(motion STREQUAL "reduced")
                list(APPEND store_motion_args --reduced-motion)
            endif()
            add_test(NAME "qml-store-navigation-${width}-${motion}"
                COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
                    --route store --smoke-store-paging --smoke-store-navigation
                    --smoke-width ${width} --smoke-height 900 ${store_motion_args})
            set_tests_properties("qml-store-navigation-${width}-${motion}" PROPERTIES
                ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 10)
        endforeach()
    endforeach()
    foreach(width 960 1440)
        add_test(NAME "qml-region-ping-${width}"
            COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
                --route settings-network --smoke-region-ping --smoke-width ${width} --reduced-motion)
        set_tests_properties("qml-region-ping-${width}" PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 10)
    endforeach()
    set(OPENNOW_QT_SMOKE_TIMEOUT 5)
    if(APPLE AND "x86_64" IN_LIST CMAKE_OSX_ARCHITECTURES)
        set(OPENNOW_QT_SMOKE_TIMEOUT 15)
    endif()

    add_executable(opennow-fake-core tests/fake_core.cpp)

    qt_add_executable(opennow-localization-tests
        tests/tst_localization.cpp
        src/localization/Localization.cpp
        src/localization/Localization.h
    )
    target_include_directories(opennow-localization-tests PRIVATE src)
    target_link_libraries(opennow-localization-tests PRIVATE Qt6::Test Qt6::Core)
    target_compile_definitions(opennow-localization-tests PRIVATE
        OPENNOW_SOURCE_DIR="${CMAKE_CURRENT_SOURCE_DIR}/..")
    qt_add_resources(opennow-localization-tests "opennow-test-locales"
        PREFIX "/locales"
        FILES ${OPENNOW_LOCALE_FILES}
    )
    add_test(NAME opennow-localization-tests
             COMMAND opennow-localization-tests -o -,txt)

    qt_add_executable(opennow-qt-tests
        tests/tst_appcontroller.cpp
        src/app/AppController.cpp
        src/app/AppController.h
    )
    target_include_directories(opennow-qt-tests PRIVATE src)
    target_link_libraries(opennow-qt-tests PRIVATE Qt6::Test Qt6::Core Qt6::Gui)
    add_test(NAME opennow-qt-tests COMMAND opennow-qt-tests -o -,txt)
    set_tests_properties(opennow-qt-tests PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen")

    qt_add_executable(opennow-coreclient-tests
        tests/tst_coreclient.cpp
        src/core/CoreClient.cpp
        src/core/CoreClient.h
    )
    target_include_directories(opennow-coreclient-tests PRIVATE src)
    target_link_libraries(opennow-coreclient-tests PRIVATE Qt6::Test Qt6::Core)
    target_compile_definitions(opennow-coreclient-tests PRIVATE
        OPENNOW_TEST_CORE_PATH="$<TARGET_FILE_DIR:opennow-qt>/opennow-core${CMAKE_EXECUTABLE_SUFFIX}")
    add_dependencies(opennow-coreclient-tests opennow-fake-core opennow-core)
    add_test(NAME opennow-coreclient-tests COMMAND opennow-coreclient-tests -o -,txt)

    qt_add_executable(opennow-streamvideo-tests
        tests/tst_streamvideoitem.cpp
        ${OPENNOW_STREAM_RUNTIME_SOURCES}
        ${OPENNOW_STREAM_PRESENTATION_SOURCES}
    )
    target_include_directories(opennow-streamvideo-tests PRIVATE src)
    opennow_add_fsr_shaders(opennow-streamvideo-tests)
    qt_add_shaders(opennow-streamvideo-tests "opennow-stream-test-shaders"
        PREFIX "/opennow/shaders"
        BASE "shaders"
        FILES ${OPENNOW_STREAM_SHADERS}
    )
    target_link_libraries(opennow-streamvideo-tests PRIVATE
        opennow-platform-input
        opennow-platform-hdr
        Qt6::Test Qt6::Core Qt6::Gui Qt6::GuiPrivate Qt6::Qml Qt6::Quick Qt6::QuickPrivate
        opennow-streamer-ffi)
    if(WIN32)
        target_link_libraries(opennow-streamvideo-tests PRIVATE user32)
    endif()
    if(CMAKE_SYSTEM_NAME STREQUAL "Linux")
        target_link_libraries(opennow-streamvideo-tests PRIVATE Vulkan::Vulkan)
    endif()
    add_dependencies(opennow-streamvideo-tests opennow-streamer-ffi-build)
    if(WIN32 OR CMAKE_SYSTEM_NAME STREQUAL "Linux")
        qt_add_executable(opennow-nativeframegeneration-tests
            tests/tst_nativeframegeneration.cpp
            ${OPENNOW_STREAM_RUNTIME_SOURCES}
            src/streaming/rendering/NativeStreamRenderCallback.cpp
            src/streaming/rendering/HdrOutput.cpp
            src/streaming/rendering/StreamFrameInterpolator.cpp
            src/streaming/rendering/FlyHighNetwork.cpp
            src/streaming/rendering/LinuxVulkanGraphics.cpp)
        target_include_directories(opennow-nativeframegeneration-tests PRIVATE src)
        opennow_add_fsr_shaders(opennow-nativeframegeneration-tests)
        target_link_libraries(opennow-nativeframegeneration-tests PRIVATE
            Qt6::Test Qt6::GuiPrivate Qt6::Quick Qt6::QuickPrivate opennow-streamer-ffi opennow-platform-hdr)
        if(CMAKE_SYSTEM_NAME STREQUAL "Linux")
            target_link_libraries(opennow-nativeframegeneration-tests PRIVATE Vulkan::Vulkan)
        endif()
        add_dependencies(opennow-nativeframegeneration-tests opennow-streamer-ffi-build)
        qt_add_shaders(opennow-nativeframegeneration-tests "opennow-native-framegen-test-shaders"
            PREFIX "/opennow/shaders" BASE "shaders" FILES ${OPENNOW_STREAM_SHADERS})
        if(OPENNOW_XVFB_RUN)
            add_test(NAME opennow-nativeframegeneration-tests
                COMMAND "${OPENNOW_XVFB_RUN}" -a "$<TARGET_FILE:opennow-nativeframegeneration-tests>" -o -,txt
                    -o "${CMAKE_CURRENT_BINARY_DIR}/Testing/Temporary/native-frame-generation-results.xml,junitxml")
            set_tests_properties(opennow-nativeframegeneration-tests PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=xcb")
        else()
            add_test(NAME opennow-nativeframegeneration-tests COMMAND opennow-nativeframegeneration-tests -o -,txt
                -o "${CMAKE_CURRENT_BINARY_DIR}/Testing/Temporary/native-frame-generation-results.xml,junitxml")
            set_tests_properties(opennow-nativeframegeneration-tests PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen")
        endif()
        # Feeds frames at a real-time cadence; a stall from parallel tests reads as an arrival gap.
        set_tests_properties(opennow-nativeframegeneration-tests PROPERTIES RUN_SERIAL TRUE TIMEOUT 60)
    endif()
    if(CMAKE_SYSTEM_NAME STREQUAL "Linux")
        qt_add_executable(opennow-linuxvulkangraphics-tests
            tests/tst_linuxvulkangraphics.cpp
            src/streaming/rendering/LinuxVulkanGraphics.cpp
            src/streaming/rendering/LinuxVulkanGraphics.h)
        target_include_directories(opennow-linuxvulkangraphics-tests PRIVATE src)
        target_link_libraries(opennow-linuxvulkangraphics-tests PRIVATE
            Qt6::Test Qt6::GuiPrivate Qt6::QuickPrivate opennow-streamer-ffi Vulkan::Vulkan)
        add_dependencies(opennow-linuxvulkangraphics-tests opennow-streamer-ffi-build)
        if(TARGET opennow-windowtheme-compositor)
            add_dependencies(opennow-linuxvulkangraphics-tests opennow-windowtheme-compositor)
            target_compile_definitions(opennow-linuxvulkangraphics-tests PRIVATE
                OPENNOW_WINDOWTHEME_COMPOSITOR="$<TARGET_FILE:opennow-windowtheme-compositor>")
        endif()
        add_test(NAME opennow-linuxvulkangraphics-tests
            COMMAND opennow-linuxvulkangraphics-tests -o -,txt)
        set_tests_properties(opennow-linuxvulkangraphics-tests PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 30)
    endif()
    add_test(NAME opennow-streamvideo-tests
             COMMAND opennow-streamvideo-tests -o -,txt)
    set_tests_properties(opennow-streamvideo-tests PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen")
    qt_add_executable(opennow-windowsmoveloop-tests tests/tst_windowswindowmoveloop.cpp)
    target_link_libraries(opennow-windowsmoveloop-tests PRIVATE opennow-platform-input Qt6::Test)
    add_test(NAME opennow-windowsmoveloop-tests COMMAND opennow-windowsmoveloop-tests -o -,txt
        -o "${CMAKE_CURRENT_BINARY_DIR}/Testing/Temporary/windows-move-loop-results.xml,junitxml")
    if(WIN32)
        add_test(NAME opennow-windowsmoveloop-native-tests
            COMMAND opennow-streamvideo-tests nativeWindowMoveLoopOwnsTheCursorUntilItExits -o -,txt
            -o "${CMAKE_CURRENT_BINARY_DIR}/Testing/Temporary/native-stream-item-move-loop-results.xml,junitxml")
        set_tests_properties(opennow-windowsmoveloop-native-tests PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=windows;QT_QUICK_BACKEND=software"
            RUN_SERIAL TRUE TIMEOUT 30 LABELS "ci-unit")
        set_tests_properties(opennow-windowsmoveloop-tests PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=windows" RUN_SERIAL TRUE TIMEOUT 30)
    else()
        set_tests_properties(opennow-windowsmoveloop-tests PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 30)
    endif()

    qt_add_executable(opennow-waylandpointer-tests tests/tst_waylandpointercapture.cpp)
    target_link_libraries(opennow-waylandpointer-tests PRIVATE opennow-platform-input Qt6::Test)
    add_test(NAME opennow-waylandpointer-tests COMMAND opennow-waylandpointer-tests -o -,txt)
    set_tests_properties(opennow-waylandpointer-tests PROPERTIES ENVIRONMENT "QT_QPA_PLATFORM=offscreen")

    qt_add_executable(opennow-macpointer-tests tests/tst_macpointercapture.cpp)
    target_link_libraries(opennow-macpointer-tests PRIVATE opennow-platform-input Qt6::Test)
    add_test(NAME opennow-macpointer-tests COMMAND opennow-macpointer-tests -o -,txt)
    set_tests_properties(opennow-macpointer-tests PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 30)
    if(APPLE)
        add_test(NAME opennow-macpointer-native-tests
            COMMAND opennow-macpointer-tests nativeCocoaCaptureRestoresCursor -o -,txt)
        set_tests_properties(opennow-macpointer-native-tests PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=cocoa" RUN_SERIAL TRUE TIMEOUT 30 LABELS "interactive-desktop")
    endif()

    qt_add_executable(opennow-nativestreamruntime-tests
        tests/tst_nativestreamruntime.cpp
        ${OPENNOW_STREAM_RUNTIME_SOURCES}
    )
    target_include_directories(opennow-nativestreamruntime-tests PRIVATE src)
    target_link_libraries(opennow-nativestreamruntime-tests PRIVATE
        Qt6::Test Qt6::Core Qt6::Gui opennow-streamer-ffi)
    add_dependencies(opennow-nativestreamruntime-tests opennow-streamer-ffi-build)
    add_test(NAME opennow-nativestreamruntime-tests
             COMMAND opennow-nativestreamruntime-tests -o -,txt)
    set_tests_properties(opennow-nativestreamruntime-tests PROPERTIES TIMEOUT 15)
    qt_add_executable(opennow-nativepresentation-tests
        tests/tst_nativepresentation.cpp ${OPENNOW_STREAM_RUNTIME_SOURCES})
    target_include_directories(opennow-nativepresentation-tests PRIVATE src)
    target_link_libraries(opennow-nativepresentation-tests PRIVATE
        Qt6::Test Qt6::Core Qt6::Gui opennow-streamer-ffi)
    add_dependencies(opennow-nativepresentation-tests opennow-streamer-ffi-build)
    add_test(NAME opennow-nativepresentation-tests COMMAND opennow-nativepresentation-tests -o -,txt)
    set_tests_properties(opennow-nativepresentation-tests PROPERTIES TIMEOUT 8)

    if(UNIX AND NOT APPLE)
        qt_add_executable(opennow-sonychain-tests
            tests/tst_sonychain.cpp
            src/input/ControllerInput.cpp
            src/input/ControllerInput.h
            src/input/SdlDeviceClaim.h
            src/input/SonySnapshotWire.h
            ${OPENNOW_STREAM_RUNTIME_SOURCES}
        )
        target_include_directories(opennow-sonychain-tests PRIVATE src)
        target_link_libraries(opennow-sonychain-tests PRIVATE
            Qt6::Test Qt6::Core Qt6::Gui Qt6::Network SDL3::SDL3 opennow-streamer-ffi)
        target_compile_definitions(opennow-sonychain-tests PRIVATE
            OPENNOW_QT_SOURCE_DIR="${CMAKE_CURRENT_SOURCE_DIR}")
        add_dependencies(opennow-sonychain-tests
            opennow-streamer-ffi-build opennow-streamer-peer-probe)
        add_custom_target(opennow-streamer-peer-probe-deploy ALL
            COMMAND ${CMAKE_COMMAND} -E copy_if_different
                "${OPENNOW_STREAMER_PEER_PROBE}"
                "$<TARGET_FILE_DIR:opennow-sonychain-tests>/${OPENNOW_STREAMER_PEER_PROBE_NAME}"
            DEPENDS opennow-streamer-peer-probe
            COMMENT "Deploying the Sony chain RTC peer probe"
            VERBATIM)
        add_dependencies(opennow-sonychain-tests opennow-streamer-peer-probe-deploy)
        add_test(NAME opennow-sonychain-tests
                 COMMAND opennow-sonychain-tests -o -,txt)
        set_tests_properties(opennow-sonychain-tests PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=offscreen"
            TIMEOUT 180
        )
    endif()

    if(APPLE OR WIN32)
        add_custom_target(opennow-streamer-ffi-test-runtime ALL
            COMMAND ${CMAKE_COMMAND} -E make_directory
                "$<TARGET_FILE_DIR:opennow-streamvideo-tests>"
            COMMAND ${CMAKE_COMMAND} -E copy_if_different
                "${OPENNOW_STREAMER_FFI_RUNTIME}"
                "$<TARGET_FILE_DIR:opennow-streamvideo-tests>/"
            COMMAND ${CMAKE_COMMAND} -E make_directory
                "$<TARGET_FILE_DIR:opennow-nativestreamruntime-tests>"
            COMMAND ${CMAKE_COMMAND} -E copy_if_different
                "${OPENNOW_STREAMER_FFI_RUNTIME}"
                "$<TARGET_FILE_DIR:opennow-nativestreamruntime-tests>/"
            COMMAND ${CMAKE_COMMAND} -E make_directory
                "$<TARGET_FILE_DIR:opennow-nativepresentation-tests>"
            COMMAND ${CMAKE_COMMAND} -E copy_if_different
                "${OPENNOW_STREAMER_FFI_RUNTIME}"
                "$<TARGET_FILE_DIR:opennow-nativepresentation-tests>/"
            DEPENDS opennow-streamer-ffi-build
            COMMENT "Deploying the embedded streamer runtime for CTest")
        foreach(test_target IN ITEMS
                opennow-streamvideo-tests
                opennow-nativestreamruntime-tests
                opennow-nativepresentation-tests)
            add_dependencies(${test_target} opennow-streamer-ffi-test-runtime)
            set_property(TARGET ${test_target} APPEND PROPERTY BUILD_RPATH "@loader_path")
        endforeach()
    endif()

    qt_add_executable(opennow-embedded-orchestration-tests
        tests/tst_embeddedorchestration.cpp
    )
    target_link_libraries(opennow-embedded-orchestration-tests PRIVATE Qt6::Test Qt6::Core Qt6::Qml)
    target_include_directories(opennow-embedded-orchestration-tests PRIVATE src)
    target_compile_definitions(opennow-embedded-orchestration-tests PRIVATE
        OPENNOW_QT_SOURCE_DIR="${CMAKE_CURRENT_SOURCE_DIR}")
    add_test(NAME opennow-embedded-orchestration-tests
             COMMAND opennow-embedded-orchestration-tests -o -,txt)

    qt_add_executable(opennow-singleinstance-tests
        tests/tst_singleinstance.cpp
        src/app/SingleInstance.cpp
        src/app/SingleInstance.h
    )
    target_include_directories(opennow-singleinstance-tests PRIVATE src)
    target_link_libraries(opennow-singleinstance-tests PRIVATE Qt6::Test Qt6::Core Qt6::Network)
    add_test(NAME opennow-singleinstance-tests
             COMMAND opennow-singleinstance-tests -o -,txt)

    qt_add_executable(opennow-thumbnail-tests
        tests/tst_thumbnailgenerator.cpp
        src/media/ThumbnailGenerator.cpp
        src/media/ThumbnailGenerator.h
    )
    target_include_directories(opennow-thumbnail-tests PRIVATE src)
    target_link_libraries(opennow-thumbnail-tests PRIVATE
        Qt6::Test Qt6::Core Qt6::Gui Qt6::Multimedia)
    add_test(NAME opennow-thumbnail-tests COMMAND opennow-thumbnail-tests -o -,txt)
    set_tests_properties(opennow-thumbnail-tests PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen"
        TIMEOUT 8
    )
    qt_add_executable(opennow-generichidinput-tests tests/tst_generichidinput.cpp)
    target_link_libraries(opennow-generichidinput-tests PRIVATE
        Qt6::Test Qt6::Gui opennow-generic-hid opennow-steam-input)
    target_sources(opennow-generichidinput-tests PRIVATE
        src/input/ControllerInput.cpp src/input/ControllerInput.h)
    add_test(NAME opennow-generichidinput-tests COMMAND opennow-generichidinput-tests -o -,txt)
    set_tests_properties(opennow-generichidinput-tests PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 30)

    qt_add_executable(opennow-controllerinput-tests
        tests/tst_controllerinput.cpp
        tests/SdlJoystickTestSession.h
        src/input/ControllerInput.cpp
        src/input/ControllerInput.h
        src/input/SdlDeviceClaim.h
    )
    target_include_directories(opennow-controllerinput-tests PRIVATE src)
    target_link_libraries(opennow-controllerinput-tests PRIVATE
        Qt6::Test Qt6::Core Qt6::Gui SDL3::SDL3)
    add_test(NAME opennow-controllerinput-tests
             COMMAND opennow-controllerinput-tests -o -,txt)
    # The virtual joystick scenarios together can exceed 30 seconds on Intel macOS CI.
    set_tests_properties(opennow-controllerinput-tests PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen"
        TIMEOUT 60
    )
    qt_add_executable(opennow-controllernavigation-tests
        tests/tst_controllernavigation.cpp
        src/input/ControllerInput.cpp
        src/input/ControllerInput.h
        src/input/SdlDeviceClaim.h
    )
    target_include_directories(opennow-controllernavigation-tests PRIVATE src)
    target_link_libraries(opennow-controllernavigation-tests PRIVATE
        Qt6::Test Qt6::Quick SDL3::SDL3)
    add_test(NAME opennow-controllernavigation-tests
             COMMAND opennow-controllernavigation-tests -o -,txt)
    set_tests_properties(opennow-controllernavigation-tests PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen;QSG_RHI_BACKEND=software"
        TIMEOUT 15
    )
    qt_add_executable(opennow-controllertuning-tests
        tests/tst_controllertuning.cpp
        src/input/ControllerInput.cpp
        src/input/ControllerInput.h
        src/input/SdlDeviceClaim.h
    )
    target_include_directories(opennow-controllertuning-tests PRIVATE src)
    target_link_libraries(opennow-controllertuning-tests PRIVATE
        Qt6::Test Qt6::Core Qt6::Gui SDL3::SDL3)
    add_test(NAME opennow-controllertuning-tests
             COMMAND opennow-controllertuning-tests -o -,txt)
    set_tests_properties(opennow-controllertuning-tests PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen"
        TIMEOUT 15
    )
    qt_add_executable(opennow-controllermapping-tests
        tests/tst_controllermapping.cpp
        tests/SdlJoystickTestSession.h
        src/input/ControllerInput.cpp
        src/input/ControllerInput.h
        src/input/ControllerMapping.h
        src/input/SdlDeviceClaim.h
    )
    target_include_directories(opennow-controllermapping-tests PRIVATE src)
    target_link_libraries(opennow-controllermapping-tests PRIVATE
        Qt6::Test Qt6::Core Qt6::Gui SDL3::SDL3)
    add_test(NAME opennow-controllermapping-tests
             COMMAND opennow-controllermapping-tests -o -,txt)
    set_tests_properties(opennow-controllermapping-tests PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen"
        TIMEOUT 90
    )
    qt_add_executable(opennow-steamlayoutlibrary-tests
        tests/tst_steamlayoutlibrary.cpp
        src/acceptance/FixtureNetwork.cpp
        src/acceptance/FixtureNetwork.h
        src/input/SteamLayoutLibrary.cpp
        src/input/SteamLayoutLibrary.h
    )
    target_link_libraries(opennow-steamlayoutlibrary-tests PRIVATE
        Qt6::Test Qt6::Core Qt6::Network opennow-steam-input)
    add_test(NAME opennow-steamlayoutlibrary-tests
             COMMAND opennow-steamlayoutlibrary-tests -o -,txt)
    set_tests_properties(opennow-steamlayoutlibrary-tests PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen"
        TIMEOUT 30
    )
    qt_add_executable(opennow-steamlayoutsearch-tests
        tests/tst_steamlayoutsearch.cpp
        src/acceptance/FixtureNetwork.cpp
        src/acceptance/FixtureNetwork.h
        src/input/SteamLayoutSearch.cpp
        src/input/SteamLayoutSearch.h
    )
    target_include_directories(opennow-steamlayoutsearch-tests PRIVATE src)
    target_link_libraries(opennow-steamlayoutsearch-tests PRIVATE Qt6::Test Qt6::Core Qt6::Network)
    add_test(NAME opennow-steamlayoutsearch-tests
             COMMAND opennow-steamlayoutsearch-tests -o -,txt)
    set_tests_properties(opennow-steamlayoutsearch-tests PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen"
        TIMEOUT 30
    )
    qt_add_executable(opennow-steaminput-tests tests/tst_steaminput.cpp)
    target_link_libraries(opennow-steaminput-tests PRIVATE
        Qt6::Test Qt6::Core Qt6::Gui opennow-steam-input)
    add_test(NAME opennow-steaminput-tests
             COMMAND opennow-steaminput-tests -o -,txt)
    set_tests_properties(opennow-steaminput-tests PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen"
        TIMEOUT 30
    )
    qt_add_executable(opennow-controllersources-tests
        tests/tst_controllersources.cpp
        tests/SdlJoystickTestSession.h
        src/input/ControllerInput.cpp
        src/input/ControllerInput.h
        src/input/SdlDeviceClaim.h
    )
    target_include_directories(opennow-controllersources-tests PRIVATE src)
    target_link_libraries(opennow-controllersources-tests PRIVATE
        Qt6::Test Qt6::Core Qt6::Gui SDL3::SDL3)
    add_test(NAME opennow-controllersources-tests
             COMMAND opennow-controllersources-tests -o -,txt)
    # A failing QTRY check takes 15 seconds to report itself.
    set_tests_properties(opennow-controllersources-tests PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen"
        TIMEOUT 40
    )
    qt_add_executable(opennow-controllermetadata-tests
        tests/tst_controllermetadata.cpp
        src/input/ControllerInput.cpp
        src/input/ControllerInput.h
        src/input/SdlDeviceClaim.h
    )
    target_include_directories(opennow-controllermetadata-tests PRIVATE src)
    target_link_libraries(opennow-controllermetadata-tests PRIVATE
        Qt6::Test Qt6::Core Qt6::Gui SDL3::SDL3)
    add_test(NAME opennow-controllermetadata-tests
             COMMAND opennow-controllermetadata-tests -o -,txt)
    set_tests_properties(opennow-controllermetadata-tests PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen"
        TIMEOUT 30
    )
    foreach(target opennow-consolelaunchinput-tests opennow-sonychain-tests
            opennow-controllerinput-tests opennow-controllernavigation-tests
            opennow-controllertuning-tests opennow-controllersources-tests
            opennow-controllermetadata-tests opennow-controllermapping-tests)
        if(TARGET ${target})
            target_link_libraries(${target} PRIVATE opennow-generic-hid opennow-steam-input)
        endif()
    endforeach()
    if(APPLE)
        set_tests_properties(
            opennow-consolelaunchinput-tests
            opennow-generichidinput-tests
            opennow-controllerinput-tests
            opennow-controllernavigation-tests
            opennow-controllertuning-tests
            opennow-controllermapping-tests
            opennow-controllersources-tests
            opennow-controllermetadata-tests
            PROPERTIES RESOURCE_LOCK macos-controller-discovery
        )
    endif()
    set(OPENNOW_CI_UNIT_TEST_TARGETS
        opennow-generichidinput-tests
        opennow-windowtheme-tests
        opennow-updatefailure-tests
        opennow-queueselector-tests
        opennow-applicationicons-tests
        opennow-tenbitwarning-tests
        opennow-graphicsdevices-tests
        opennow-consolelayout-tests
        opennow-consolecontrols-tests
        opennow-consolelaunch-tests
        opennow-consolelaunchinput-tests
        opennow-consoleactions-tests
        opennow-macawdl-tests
        opennow-controllericons-tests
        opennow-streamtoasts-tests
        opennow-waylandhdroutput-tests
        opennow-hdrcolor-tests
        opennow-theme-tests
        opennow-framepacer-tests
        opennow-streampresenttimings-tests
        opennow-streampresentation-tests
        opennow-streampresentationfeedback-tests
        opennow-senderpacing-tests
        opennow-flyhighpolicy-tests
        opennow-frameinterpolator-tests
        opennow-framegenerationbenchmark-tests
        opennow-fsrupscaler-tests
        opennow-streamcolor-tests
        opennow-localization-tests
        opennow-qt-tests
        opennow-coreclient-tests
        opennow-waylandpointer-tests
        opennow-windowsmoveloop-tests
        opennow-macpointer-tests
        opennow-embedded-orchestration-tests
        opennow-singleinstance-tests
        opennow-thumbnail-tests
        opennow-controllerinput-tests
        opennow-controllernavigation-tests
        opennow-controllertuning-tests
        opennow-controllermapping-tests
        opennow-steaminput-tests
        opennow-steamlayoutlibrary-tests
        opennow-steamlayoutsearch-tests
        opennow-controllersources-tests
        opennow-controllermetadata-tests
    )
    if(TARGET opennow-nativeframegeneration-tests)
        list(APPEND OPENNOW_CI_UNIT_TEST_TARGETS opennow-nativeframegeneration-tests)
    endif()
    if(WIN32)
        list(REMOVE_ITEM OPENNOW_CI_UNIT_TEST_TARGETS opennow-hdrcolor-tests)
        list(REMOVE_ITEM OPENNOW_CI_UNIT_TEST_TARGETS opennow-queueselector-tests)
        set_tests_properties(opennow-hdrcolor-tests PROPERTIES LABELS "interactive-desktop")
        add_custom_target(opennow-interactive-tests DEPENDS opennow-hdrcolor-tests)
    elseif(APPLE)
        add_custom_target(opennow-interactive-tests DEPENDS opennow-macpointer-tests)
    endif()
    add_custom_target(opennow-ci-unit-tests DEPENDS ${OPENNOW_CI_UNIT_TEST_TARGETS})
    set_tests_properties(${OPENNOW_CI_UNIT_TEST_TARGETS} PROPERTIES LABELS "ci-unit")

    if(WIN32)
        add_dependencies(opennow-ci-unit-tests opennow-streamvideo-tests)
        add_dependencies(opennow-nativeframegeneration-tests opennow-streamer-ffi-test-runtime)
        # Qt's executable helper defaults to the GUI subsystem on Windows. Keep
        # test runners as console programs so CTest captures QtTest failures.
        set_target_properties(
            opennow-windowtheme-tests
            opennow-applicationicons-tests
            opennow-tenbitwarning-tests
            opennow-queueselector-tests
            opennow-graphicsdevices-tests
            opennow-consolelayout-tests
            opennow-consolecontrols-tests
            opennow-consolelaunch-tests
            opennow-consolelaunchinput-tests
            opennow-consoleactions-tests
            opennow-macawdl-tests
            opennow-controllericons-tests
            opennow-streamtoasts-tests
            opennow-waylandhdroutput-tests
            opennow-flyhighpolicy-tests
            opennow-frameinterpolator-tests
            opennow-framegenerationbenchmark-tests
            opennow-fsrupscaler-tests
            opennow-localization-tests
            opennow-qt-tests
            opennow-coreclient-tests
            opennow-streamvideo-tests
            opennow-windowsmoveloop-tests
            opennow-waylandpointer-tests
            opennow-nativestreamruntime-tests
            opennow-nativepresentation-tests
            opennow-streampresentation-tests
            opennow-streampresentationfeedback-tests
            opennow-senderpacing-tests
            opennow-nativeframegeneration-tests
            opennow-embedded-orchestration-tests
            opennow-singleinstance-tests
            opennow-thumbnail-tests
            opennow-controllerinput-tests
            opennow-generichidinput-tests
            opennow-controllernavigation-tests
            opennow-controllersources-tests
            opennow-controllermetadata-tests
            PROPERTIES WIN32_EXECUTABLE FALSE)

        # windeployqt follows the application graph and therefore does not copy
        # Qt6Test.dll. All unit-test runners share the application output
        # directory, so deploy the test runtime explicitly and make the runners
        # depend on it. This keeps a clean build directly runnable by CTest.
        add_custom_target(opennow-qt-test-runtime ALL
            COMMAND ${CMAKE_COMMAND} -E make_directory
                "$<TARGET_FILE_DIR:opennow-qt>"
            COMMAND ${CMAKE_COMMAND} -E copy_if_different
                "$<TARGET_FILE:Qt6::Test>"
                "$<TARGET_FILE:Qt6::QuickTest>"
                "$<TARGET_FILE_DIR:opennow-qt>/"
            COMMAND "${WINDEPLOYQT_EXECUTABLE}" ${OPENNOW_WINDEPLOYQT_ARGS}
                --quick --multimedia --network --test
                --dir "$<TARGET_FILE_DIR:opennow-qt>"
                "$<TARGET_FILE:Qt6::Test>"
            COMMAND "${CMAKE_COMMAND}" -E copy_if_different
                "$<TARGET_FILE:${OPENNOW_SDL3_RUNTIME_TARGET}>"
                "$<TARGET_FILE_DIR:opennow-qt>"
            COMMAND "${CMAKE_COMMAND}" -E make_directory
                "$<TARGET_FILE_DIR:opennow-qt>/platforms"
            COMMAND "${CMAKE_COMMAND}" -E copy_if_different
                "$<TARGET_FILE:Qt6::QOffscreenIntegrationPlugin>"
                "$<TARGET_FILE_DIR:opennow-qt>/platforms"
            COMMENT "Deploying the Qt Test runtime for CTest")
        if(TARGET opennow-compiler-runtime)
            add_dependencies(opennow-qt-test-runtime opennow-compiler-runtime)
        endif()
        if(TARGET opennow-msvc-runtime)
            add_dependencies(opennow-qt-test-runtime opennow-msvc-runtime)
        endif()
        foreach(test_target IN ITEMS
                opennow-windowtheme-tests
                opennow-applicationicons-tests
                opennow-tenbitwarning-tests
                opennow-graphicsdevices-tests
                opennow-consolelayout-tests
                opennow-consolecontrols-tests
                opennow-consolelaunch-tests
                opennow-consolelaunchinput-tests
                opennow-consoleactions-tests
                opennow-controllericons-tests
                opennow-streamtoasts-tests
                opennow-waylandhdroutput-tests
                opennow-hdrcolor-tests
                opennow-flyhighpolicy-tests
                opennow-framegenerationbenchmark-tests
                opennow-fsrupscaler-tests
                opennow-localization-tests
                opennow-qt-tests
                opennow-coreclient-tests
                opennow-streamvideo-tests
                opennow-windowsmoveloop-tests
                opennow-waylandpointer-tests
                opennow-nativestreamruntime-tests
                opennow-nativepresentation-tests
                opennow-streampresentation-tests
                opennow-streampresentationfeedback-tests
                opennow-senderpacing-tests
                opennow-nativeframegeneration-tests
                opennow-embedded-orchestration-tests
                opennow-singleinstance-tests
                opennow-thumbnail-tests
                opennow-controllerinput-tests
                opennow-generichidinput-tests
                opennow-controllernavigation-tests
                opennow-controllersources-tests
                opennow-controllermetadata-tests)
            add_dependencies(${test_target} opennow-qt-test-runtime)
        endforeach()
    endif()

    foreach(route home library store theme-store controllers settings settings-account settings-streaming settings-video settings-video-dropdown settings-input settings-network settings-themes settings-advanced settings-advanced-dropdown game-detail game-detail-platform-dropdown sign-in joining inserting stream accounts profile-pin game-accounts persistent-storage media diagnostics updates feedback)
        add_test(NAME "qml-route-${route}"
                 COMMAND opennow-qt --smoke-test --allow-multiple-instances
                         --console --route "${route}" --reduced-motion)
        set_tests_properties("qml-route-${route}" PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=offscreen"
            TIMEOUT ${OPENNOW_QT_SMOKE_TIMEOUT}
        )
    endforeach()
    foreach(surface desktop console)
        foreach(resume_state conflict unavailable resuming finished not-found)
            add_test(NAME "qml-session-resume-${surface}-${resume_state}"
                COMMAND opennow-qt --smoke-test --allow-multiple-instances
                    --${surface} --route inserting --reduced-motion
                    --smoke-width 960 --smoke-height 640 --smoke-session-resume ${resume_state})
            set_tests_properties("qml-session-resume-${surface}-${resume_state}" PROPERTIES
                ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT ${OPENNOW_QT_SMOKE_TIMEOUT})
        endforeach()
    endforeach()
    foreach(persistence local-file memory-only migration-pending unavailable)
        add_test(NAME "qml-auth-persistence-${persistence}"
            COMMAND opennow-qt --smoke-test --allow-multiple-instances
                --desktop --route sign-in --reduced-motion --smoke-width 960 --smoke-height 640
                --smoke-auth-persistence ${persistence})
        set_tests_properties("qml-auth-persistence-${persistence}" PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT ${OPENNOW_QT_SMOKE_TIMEOUT})
    endforeach()
    foreach(surface desktop console)
        foreach(width 960 1440)
            add_test(NAME "qml-alliance-routing-${surface}-${width}"
                COMMAND opennow-qt --smoke-test --allow-multiple-instances
                    --${surface} --route sign-in --reduced-motion --smoke-width ${width} --smoke-height 900
                    --smoke-alliance-routing)
            set_tests_properties("qml-alliance-routing-${surface}-${width}" PROPERTIES
                ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT ${OPENNOW_QT_SMOKE_TIMEOUT})
        endforeach()
    endforeach()
    foreach(motion_mode normal reduced)
        foreach(motion_window windowed fullscreen)
            set(launch_args --smoke-test --allow-multiple-instances --desktop --route library --smoke-session-launch)
            if(motion_mode STREQUAL "reduced")
                list(APPEND launch_args --reduced-motion)
            endif()
            if(motion_window STREQUAL "fullscreen")
                list(APPEND launch_args --smoke-motion-fullscreen)
            endif()
            add_test(NAME "qml-session-launch-${motion_mode}-${motion_window}" COMMAND opennow-qt ${launch_args})
            set_tests_properties("qml-session-launch-${motion_mode}-${motion_window}" PROPERTIES
                ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 20)
            if(OPENNOW_XVFB_RUN)
                add_test(NAME "qml-session-launch-video-${motion_mode}-${motion_window}"
                    COMMAND "${OPENNOW_XVFB_RUN}" -a "$<TARGET_FILE:opennow-qt>"
                        ${launch_args} --smoke-session-launch-video)
                set_tests_properties("qml-session-launch-video-${motion_mode}-${motion_window}" PROPERTIES
                    ENVIRONMENT "QT_QPA_PLATFORM=xcb" TIMEOUT 30)
            endif()
            set(motion_args --smoke-test --allow-multiple-instances --desktop --route home --smoke-paper-design --smoke-motion)
            if(motion_mode STREQUAL "reduced")
                list(APPEND motion_args --reduced-motion)
            endif()
            if(motion_window STREQUAL "fullscreen")
                list(APPEND motion_args --smoke-motion-fullscreen)
            endif()
            add_test(NAME "qml-motion-${motion_mode}-${motion_window}" COMMAND opennow-qt ${motion_args})
            add_test(NAME "qml-sidebar-${motion_mode}-${motion_window}" COMMAND opennow-qt ${motion_args} --smoke-sidebar)
            add_test(NAME "qml-settings-motion-${motion_mode}-${motion_window}" COMMAND opennow-qt ${motion_args} --smoke-settings-motion)
            # This sequence deliberately exercises over four seconds of motion.
            math(EXPR settings_motion_timeout "${OPENNOW_QT_SMOKE_TIMEOUT} + 10")
            set_tests_properties("qml-settings-motion-${motion_mode}-${motion_window}" PROPERTIES
                ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT ${settings_motion_timeout})
            set_tests_properties("qml-sidebar-${motion_mode}-${motion_window}" PROPERTIES
                ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT ${OPENNOW_QT_SMOKE_TIMEOUT})
            set_tests_properties("qml-motion-${motion_mode}-${motion_window}" PROPERTIES
                ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT ${OPENNOW_QT_SMOKE_TIMEOUT})
        endforeach()
    endforeach()

    foreach(route home library store friends updates settings settings-account settings-streaming settings-input settings-network settings-themes settings-advanced game-detail stream)
        add_test(NAME "qml-desktop-route-${route}"
                 COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop --route "${route}" --reduced-motion)
        set_tests_properties("qml-desktop-route-${route}" PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=offscreen"
            TIMEOUT ${OPENNOW_QT_SMOKE_TIMEOUT}
        )
    endforeach()
    foreach(route settings-streaming settings-audio settings-console settings-input settings-themes settings-account settings-network settings-advanced)
        foreach(size desktop compact)
            if(size STREQUAL "desktop")
                set(renew_width 1440)
                set(renew_height 900)
            else()
                set(renew_width 960)
                set(renew_height 640)
            endif()
            add_test(NAME "qml-renew-${route}-${size}"
                COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
                    --route "${route}" --smoke-paper-design --smoke-width ${renew_width}
                    --smoke-height ${renew_height} --reduced-motion)
            set_tests_properties("qml-renew-${route}-${size}" PROPERTIES
                ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT ${OPENNOW_QT_SMOKE_TIMEOUT})
        endforeach()
    endforeach()
    add_test(NAME qml-renew-resolution-picker
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
            --route settings-streaming --smoke-paper-design --smoke-width 1440
            --smoke-height 900 --smoke-resolution-open --reduced-motion)
    set_tests_properties(qml-renew-resolution-picker PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT ${OPENNOW_QT_SMOKE_TIMEOUT})
    foreach(page stream network audio controls recording appearance console account about)
        foreach(size desktop compact scaled)
            set(settings_width 1440)
            set(settings_scale 1)
            if(size STREQUAL "compact")
                set(settings_width 960)
            elseif(size STREQUAL "scaled")
                set(settings_scale 1.25)
            endif()
            add_test(NAME "qml-settings-layout-${page}-${size}"
                COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
                    --route settings --smoke-paper-design --smoke-settings-page "${page}"
                    --smoke-width ${settings_width} --smoke-height 900
                    --smoke-settings-scale ${settings_scale} --smoke-settings-layout
                    --smoke-settings-advanced --reduced-motion)
            set_tests_properties("qml-settings-layout-${page}-${size}" PROPERTIES
                ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT ${OPENNOW_QT_SMOKE_TIMEOUT})
        endforeach()
    endforeach()
    foreach(panel stats audio interface console shortcuts controllers subscription recording)
        foreach(size desktop compact)
            if(size STREQUAL "desktop")
                set(renew_width 1440)
                set(renew_height 900)
            else()
                set(renew_width 960)
                set(renew_height 640)
            endif()
            add_test(NAME "qml-renew-advanced-${panel}-${size}"
                COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
                    --route settings --smoke-paper-design --smoke-settings-panel "${panel}"
                    --smoke-width ${renew_width} --smoke-height ${renew_height} --reduced-motion)
            set_tests_properties("qml-renew-advanced-${panel}-${size}" PROPERTIES
                ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT ${OPENNOW_QT_SMOKE_TIMEOUT})
        endforeach()
    endforeach()
    add_test(NAME qml-renew-network-picker
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
            --route settings-network --smoke-paper-design --smoke-choice-open --reduced-motion)
    add_test(NAME qml-renew-language-picker
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
            --route settings-themes --smoke-paper-design --smoke-settings-panel interface --smoke-choice-open --reduced-motion)
    set_tests_properties(qml-renew-network-picker qml-renew-language-picker PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT ${OPENNOW_QT_SMOKE_TIMEOUT})
    foreach(route settings-network settings-advanced settings-updates settings-themes settings-input)
        add_test(NAME "qml-renew-actions-${route}"
            COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
                --route "${route}" --smoke-paper-design --smoke-renew-settings-actions --reduced-motion)
        set_tests_properties("qml-renew-actions-${route}" PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT ${OPENNOW_QT_SMOKE_TIMEOUT})
    endforeach()
    add_test(NAME qml-renew-actions-stats
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
            --route settings --smoke-paper-design --smoke-settings-panel stats --smoke-renew-settings-actions --reduced-motion)
    set_tests_properties(qml-renew-actions-stats PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT ${OPENNOW_QT_SMOKE_TIMEOUT})
    foreach(overlay desktop-stream-menu desktop-stream-stats desktop-stream-stats-expanded desktop-stream-exit-confirm)
        add_test(NAME "qml-${overlay}"
                 COMMAND opennow-qt --smoke-test --allow-multiple-instances
                         --desktop --route stream --overlay "${overlay}" --reduced-motion)
        set_tests_properties("qml-${overlay}" PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=offscreen"
            TIMEOUT ${OPENNOW_QT_SMOKE_TIMEOUT}
        )
    endforeach()
    foreach(surface desktop console)
        foreach(window_mode windowed fullscreen)
            foreach(chrome clear stats)
                set(idle_args --smoke-test --allow-multiple-instances --${surface}
                    --route stream --smoke-stream-idle-warning --reduced-motion)
                if(window_mode STREQUAL "fullscreen")
                    list(APPEND idle_args --smoke-idle-fullscreen)
                endif()
                if(chrome STREQUAL "stats")
                    list(APPEND idle_args --smoke-idle-stats)
                endif()
                add_test(NAME "qml-stream-idle-${surface}-${window_mode}-${chrome}"
                    COMMAND opennow-qt ${idle_args})
                set_tests_properties("qml-stream-idle-${surface}-${window_mode}-${chrome}" PROPERTIES
                    ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT ${OPENNOW_QT_SMOKE_TIMEOUT})
                set(text_input_args ${idle_args})
                list(REMOVE_ITEM text_input_args --smoke-stream-idle-warning)
                list(APPEND text_input_args --smoke-stream-text-input-error)
                add_test(NAME "qml-stream-text-input-${surface}-${window_mode}-${chrome}"
                    COMMAND opennow-qt ${text_input_args})
                set_tests_properties("qml-stream-text-input-${surface}-${window_mode}-${chrome}" PROPERTIES
                    ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 10)
            endforeach()
        endforeach()
        set(input_notice_mode --console)
        if(surface STREQUAL "desktop")
            set(input_notice_mode --desktop)
        endif()
        add_test(NAME "qml-${surface}-input-capture-error"
            COMMAND opennow-qt --smoke-test --allow-multiple-instances ${input_notice_mode}
                --route stream --smoke-input-capture-error --reduced-motion)
        set_tests_properties("qml-${surface}-input-capture-error" PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT ${OPENNOW_QT_SMOKE_TIMEOUT})
    endforeach()
    qt_add_resources(opennow-qt "session-quit-acceptance"
        PREFIX "/acceptance" BASE tests FILES tests/SessionQuitAcceptance.qml)
    if(CMAKE_SYSTEM_NAME STREQUAL "Linux")
        find_package(Python3 COMPONENTS Interpreter REQUIRED)
        foreach(surface desktop console)
            foreach(mode windowed fullscreen)
                add_test(NAME "qml-requested-quit-${surface}-${mode}"
                    COMMAND "${Python3_EXECUTABLE}" "${CMAKE_CURRENT_SOURCE_DIR}/tests/test_session_quit.py"
                        "$<TARGET_FILE:opennow-qt>" ${surface} ${mode})
                set_tests_properties("qml-requested-quit-${surface}-${mode}" PROPERTIES
                    ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 45)
            endforeach()
        endforeach()
    endif()
    foreach(surface desktop console)
        foreach(mode windowed fullscreen)
            set(post_end_mode_args)
            if(mode STREQUAL "fullscreen")
                list(APPEND post_end_mode_args --fullscreen)
            endif()
            add_test(NAME "qml-post-end-close-${surface}-${mode}"
                COMMAND opennow-qt --smoke-test --allow-multiple-instances
                    --${surface} --route home --smoke-stream-exit --smoke-exit-post-end
                    ${post_end_mode_args} --reduced-motion)
            set_tests_properties("qml-post-end-close-${surface}-${mode}" PROPERTIES
                ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 10)
            foreach(route stream inserting home)
                add_test(NAME "qml-window-close-${surface}-${mode}-${route}"
                    COMMAND opennow-qt --smoke-test --allow-multiple-instances
                        --${surface} --route ${route} --smoke-stream-exit
                        --smoke-exit-window-close --smoke-exit-${mode} --reduced-motion)
                set_tests_properties("qml-window-close-${surface}-${mode}-${route}" PROPERTIES
                    ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 10)
                if(mode STREQUAL "windowed")
                    add_test(NAME "qml-window-close-idle-opt-out-${surface}-${route}"
                        COMMAND opennow-qt --smoke-test --allow-multiple-instances
                            --${surface} --route ${route} --smoke-stream-exit
                            --smoke-exit-window-close --smoke-exit-idle-opt-out --reduced-motion)
                    set_tests_properties("qml-window-close-idle-opt-out-${surface}-${route}" PROPERTIES
                        ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 10)
                    add_test(NAME "qml-authorized-quit-${surface}-${route}"
                        COMMAND opennow-qt --smoke-test --allow-multiple-instances
                            --${surface} --route ${route} --smoke-stream-exit
                            --smoke-exit-window-close --smoke-exit-authorized-quit --reduced-motion)
                    set_tests_properties("qml-authorized-quit-${surface}-${route}" PROPERTIES
                        ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 10)
                endif()
            endforeach()
            foreach(key return enter tab-space)
                add_test(NAME "qml-stream-exit-${surface}-${mode}-${key}"
                    COMMAND opennow-qt --smoke-test --allow-multiple-instances
                        --${surface} --route stream --smoke-stream-exit
                        --smoke-exit-${key} --smoke-exit-${mode} --reduced-motion)
                set_tests_properties("qml-stream-exit-${surface}-${mode}-${key}" PROPERTIES
                    ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 10)
            endforeach()
        endforeach()
    endforeach()
    foreach(mode windowed fullscreen)
        foreach(motion full reduced)
            set(console_motion_args)
            if(motion STREQUAL "reduced")
                list(APPEND console_motion_args --reduced-motion)
            endif()
            add_test(NAME "qml-console-session-${mode}-${motion}"
                COMMAND opennow-qt --smoke-test --allow-multiple-instances --console
                    --route home --smoke-console-session --smoke-exit-${mode} ${console_motion_args})
            set_tests_properties("qml-console-session-${mode}-${motion}" PROPERTIES
                ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 15)
        endforeach()
    endforeach()
    add_test(NAME qml-console-initial-warning
        COMMAND opennow-qt --smoke-test --allow-multiple-instances --console --route home
            --overlay application-quit-confirm --smoke-initial-console-warning --reduced-motion)
    set_tests_properties(qml-console-initial-warning PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 10)
    foreach(surface desktop console)
        foreach(mode windowed maximized fullscreen)
            add_test(NAME "qml-session-fullscreen-${surface}-${mode}"
                COMMAND opennow-qt --smoke-test --allow-multiple-instances
                    --${surface} --route stream --smoke-session-fullscreen
                    --smoke-fullscreen-restore-${mode} --reduced-motion)
            set_tests_properties("qml-session-fullscreen-${surface}-${mode}" PROPERTIES
                ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 10)
        endforeach()
    endforeach()
    foreach(surface desktop console)
        add_test(NAME "qml-steam-launch-${surface}"
            COMMAND opennow-qt --smoke-test --allow-multiple-instances --${surface} --route home
                --fullscreen --quit-after-session --smoke-steam-launch --reduced-motion)
        set_tests_properties("qml-steam-launch-${surface}" PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT 10)
    endforeach()
    add_test(NAME qml-fullscreen-stream-stats-shortcut
             COMMAND opennow-qt --smoke-test --allow-multiple-instances
                     --desktop --route stream --smoke-fullscreen-stats-shortcut --reduced-motion)
    set_tests_properties(qml-fullscreen-stream-stats-shortcut PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen"
        TIMEOUT 5
    )
    add_test(NAME qml-fullscreen-configured-stats-shortcut
             COMMAND opennow-qt --smoke-test --allow-multiple-instances
                     --desktop --route stream --smoke-fullscreen-stats-shortcut
                     --smoke-configured-stats-shortcut --reduced-motion)
    set_tests_properties(qml-fullscreen-configured-stats-shortcut PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen"
        TIMEOUT 5)
    add_test(NAME qml-console-mode-persistence-rollback
             COMMAND opennow-qt
                     --smoke-test
                     --allow-multiple-instances
                     --core "$<TARGET_FILE:opennow-fake-core>"
                     --smoke-console-persistence-rollback --desktop
                     --reduced-motion)
    set_tests_properties(qml-console-mode-persistence-rollback PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen"
        TIMEOUT ${OPENNOW_QT_SMOKE_TIMEOUT}
    )
    foreach(notes_route updates settings-advanced)
        # Release notes moved from About & support to Settings › Updates; the
        # test identifiers stay stable.
        set(notes_target "${notes_route}")
        if(notes_route STREQUAL "settings-advanced")
            set(notes_target settings-updates)
        endif()
        foreach(notes_width 960 1600)
            add_test(NAME "qml-release-notes-${notes_route}-${notes_width}"
                COMMAND opennow-qt --smoke-test --allow-multiple-instances
                    --desktop --route ${notes_target} --smoke-release-notes
                    --smoke-width ${notes_width} --reduced-motion)
            set_tests_properties("qml-release-notes-${notes_route}-${notes_width}" PROPERTIES
                ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT ${OPENNOW_QT_SMOKE_TIMEOUT})
        endforeach()
    endforeach()
    # Settings › Updates and the status-bar chip/panel for every updater state.
    foreach(update_surface uptodate available staged progress ready error confirm other)
        add_test(NAME "qml-desktop-updates-${update_surface}"
            COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
                --route settings-updates --smoke-update-surface ${update_surface} --reduced-motion
                --screenshot ${CMAKE_CURRENT_BINARY_DIR}/desktop-updates-${update_surface}.png)
        set_tests_properties("qml-desktop-updates-${update_surface}" PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT ${OPENNOW_QT_SMOKE_TIMEOUT})
    endforeach()
    foreach(update_surface available progress ready error)
        foreach(update_window windowed fullscreen)
            set(update_window_args)
            if(update_window STREQUAL "fullscreen")
                list(APPEND update_window_args --smoke-update-fullscreen)
            endif()
            add_test(NAME "qml-desktop-update-panel-${update_surface}-${update_window}"
                COMMAND opennow-qt --smoke-test --allow-multiple-instances --desktop
                    --route home --smoke-update-surface ${update_surface} --smoke-update-panel --reduced-motion
                    ${update_window_args}
                    --screenshot ${CMAKE_CURRENT_BINARY_DIR}/desktop-update-panel-${update_surface}-${update_window}.png)
            set_tests_properties("qml-desktop-update-panel-${update_surface}-${update_window}" PROPERTIES
                ENVIRONMENT "QT_QPA_PLATFORM=offscreen" TIMEOUT ${OPENNOW_QT_SMOKE_TIMEOUT})
        endforeach()
    endforeach()
    add_test(NAME qml-streamer-event-contract
             COMMAND opennow-qt
                     --smoke-test
                     --allow-multiple-instances
                     --core "$<TARGET_FILE:opennow-fake-core>"
                     --smoke-streamer-event
                     --reduced-motion)
    set_tests_properties(qml-streamer-event-contract PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen"
        TIMEOUT ${OPENNOW_QT_SMOKE_TIMEOUT}
    )
    foreach(overlay friends friend-actions quick-settings session-conflict session-report queue-ad guide-session guide-controls guide-media guide-shortcuts)
        add_test(NAME "qml-overlay-${overlay}"
                 COMMAND opennow-qt --smoke-test --allow-multiple-instances --route home --overlay "${overlay}" --reduced-motion)
        set_tests_properties("qml-overlay-${overlay}" PROPERTIES
            ENVIRONMENT "QT_QPA_PLATFORM=offscreen"
            TIMEOUT ${OPENNOW_QT_SMOKE_TIMEOUT}
        )
    endforeach()
    add_test(NAME opennow-performance-report-harness
             COMMAND opennow-qt
                     --allow-multiple-instances
                     --performance-report "${CMAKE_BINARY_DIR}/performance-harness.json"
                     --performance-width 960
                     --performance-height 540
                     --performance-cycles 1
                     --performance-refresh-hz 30
                     --performance-label ci-harness)
    set_tests_properties(opennow-performance-report-harness PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen"
        RUN_SERIAL TRUE
        TIMEOUT 15
    )
    add_test(NAME opennow-performance-relative-path-rejected
             COMMAND opennow-qt
                     --allow-multiple-instances
                     --performance-report performance-report-must-be-absolute.json
                     --performance-width 960
                     --performance-height 540
                     --performance-cycles 1)
    set_tests_properties(opennow-performance-relative-path-rejected PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen"
        WILL_FAIL TRUE
        TIMEOUT 5
    )
    add_test(NAME opennow-acceptance-verifier-help
             COMMAND "$<TARGET_FILE_DIR:opennow-qt>/opennow-acceptance-verify${OPENNOW_CORE_SUFFIX}"
                     --help)
    set_tests_properties(opennow-acceptance-verifier-help PROPERTIES TIMEOUT 5)
endif()
