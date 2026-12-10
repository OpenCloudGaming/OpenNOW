find_package(Qt6 6.11.3 EXACT REQUIRED CONFIG
    COMPONENTS Quick QuickControls2 Gui Network Multimedia Test ShaderTools
    PATHS "${Qt6_DIR}" NO_DEFAULT_PATH)
find_package(Qt6GuiPrivate 6.11.3 EXACT REQUIRED CONFIG
    PATHS "${QUALIFICATION_TARGET}/lib/cmake/Qt6GuiPrivate" NO_DEFAULT_PATH)
find_package(Qt6QuickPrivate 6.11.3 EXACT REQUIRED CONFIG
    PATHS "${QUALIFICATION_TARGET}/lib/cmake/Qt6QuickPrivate" NO_DEFAULT_PATH)
find_package(SDL3 3.2.30 EXACT REQUIRED CONFIG PATHS "${SDL3_DIR}" NO_DEFAULT_PATH)

set(paths "")
foreach(tool IN ITEMS moc rcc qmlcachegen qmlimportscanner qsb windeployqt)
    string(APPEND paths "host=$<TARGET_FILE:Qt6::${tool}>\n")
endforeach()
foreach(module IN ITEMS Core Gui Quick QuickControls2 Network Multimedia Test ShaderTools)
    string(APPEND paths "target=$<TARGET_FILE:Qt6::${module}>\n")
endforeach()
foreach(module IN ITEMS GuiPrivate QuickPrivate)
    get_target_property(includes Qt6::${module} INTERFACE_INCLUDE_DIRECTORIES)
    foreach(path IN LISTS includes)
        string(APPEND paths "include:${module}=${path}\n")
    endforeach()
endforeach()
file(GENERATE OUTPUT "${CMAKE_BINARY_DIR}/windows-sdk-paths.txt" CONTENT "${paths}")
