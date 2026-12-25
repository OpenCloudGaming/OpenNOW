# Builds the Blood backend under the names and folder layout that the Rust build uses, so that deployment,
# packaging and tests do not care which one ran. Cargo still builds the acceptance checker, the license
# report and the peer probe, which are not part of the backend.
if(WIN32 AND NOT MSVC)
    message(FATAL_ERROR "OPENNOW_BLOOD_BACKEND needs the MSVC toolchain on Windows")
endif()
if(NOT CMAKE_SYSTEM_NAME MATCHES "^(Linux|Darwin|Windows)$")
    message(FATAL_ERROR "Blood does not support ${CMAKE_SYSTEM_NAME}; build with OPENNOW_BLOOD_BACKEND=OFF")
endif()
find_program(BLOOD_EXECUTABLE blood REQUIRED HINTS "$ENV{HOME}/.blood/bin")
find_package(Python3 REQUIRED COMPONENTS Interpreter)
get_filename_component(OPENNOW_BLOOD_BIN_DIR "${BLOOD_EXECUTABLE}" DIRECTORY)

set(OPENNOW_BLOOD_ARTIFACT_ROOT "${CMAKE_BINARY_DIR}/blood-target")
set(OPENNOW_CORE_RUST_ARTIFACT_ROOT "${OPENNOW_CORE_ARTIFACT_ROOT}")
set(OPENNOW_CORE_ARTIFACT_ROOT "${OPENNOW_BLOOD_ARTIFACT_ROOT}")
# As for the Rust streamer, every configuration gets release builds.
set(OPENNOW_BLOOD_OUT "${OPENNOW_BLOOD_ARTIFACT_ROOT}/release")
set(OPENNOW_CORE_PROFILE release)

set(OPENNOW_BLOOD_PROGRAMS opennow-core opennow-update-helper opennow-streamer opennow_streamer_ffi)
if(WIN32)
    set(OPENNOW_BLOOD_LIBRARIES "${OPENNOW_BLOOD_OUT}/opennow_streamer_ffi.dll" "${OPENNOW_BLOOD_OUT}/opennow_streamer_ffi.dll.lib")
elseif(APPLE)
    list(APPEND OPENNOW_BLOOD_PROGRAMS opennow-awdl-helper)
    set(OPENNOW_BLOOD_LIBRARIES "${OPENNOW_BLOOD_OUT}/libopennow_streamer_ffi.dylib")
else()
    set(OPENNOW_BLOOD_LIBRARIES "${OPENNOW_BLOOD_OUT}/libopennow_streamer_ffi.so")
endif()
set(OPENNOW_BLOOD_ARCH "${CMAKE_SYSTEM_PROCESSOR}")
if(APPLE)
    set(OPENNOW_BLOOD_ARCH "${OPENNOW_PACKAGE_ARCH}")
endif()

add_custom_target(opennow-blood-build
    COMMAND "${CMAKE_COMMAND}" -E env --unset=MAKEFLAGS --unset=MFLAGS
            --modify "PATH=path_list_prepend:${OPENNOW_BLOOD_BIN_DIR}"
            "${Python3_EXECUTABLE}" "${CMAKE_CURRENT_SOURCE_DIR}/../native/blood/build.py"
            ${OPENNOW_BLOOD_PROGRAMS}
            --out "${OPENNOW_BLOOD_OUT}"
            --work "${CMAKE_BINARY_DIR}/blood"
            --arch "${OPENNOW_BLOOD_ARCH}"
            --version "${OPENNOW_BUILD_VERSION}"
            "--public-key=${OPENNOW_UPDATE_ED25519_PUBLIC_KEY}"
            $<$<BOOL:${NO_SOFT_RENDERING}>:--hardware-only>
    BYPRODUCTS ${OPENNOW_BLOOD_LIBRARIES}
    COMMENT "Building the OpenNOW Blood backend"
    COMMAND_EXPAND_LISTS
    USES_TERMINAL
    VERBATIM)

set(OPENNOW_BLOOD_DEPLOY)
foreach(program opennow-core opennow-update-helper)
    list(APPEND OPENNOW_BLOOD_DEPLOY COMMAND "${CMAKE_COMMAND}" -E copy_if_different
        "${OPENNOW_BLOOD_OUT}/${program}${OPENNOW_CORE_SUFFIX}"
        "$<TARGET_FILE_DIR:opennow-qt>/${program}${OPENNOW_CORE_SUFFIX}")
endforeach()
# What the streamer opens at run time, from its own folder.
set(OPENNOW_BLOOD_RUNTIME_LIBRARIES)
foreach(library opennow-sdl2 opennow-opus)
    list(APPEND OPENNOW_BLOOD_RUNTIME_LIBRARIES
        "${OPENNOW_BLOOD_OUT}/${CMAKE_SHARED_LIBRARY_PREFIX}${library}${CMAKE_SHARED_LIBRARY_SUFFIX}")
endforeach()
if(CMAKE_SYSTEM_NAME STREQUAL "Linux")
    foreach(library libavutil.so.61 libavcodec.so.63 libswscale.so.10)
        list(APPEND OPENNOW_BLOOD_RUNTIME_LIBRARIES "${OPENNOW_BLOOD_OUT}/${library}")
    endforeach()
endif()
list(APPEND OPENNOW_BLOOD_DEPLOY COMMAND "${CMAKE_COMMAND}" -E copy_if_different
    ${OPENNOW_BLOOD_RUNTIME_LIBRARIES} "$<TARGET_FILE_DIR:opennow-qt>")
add_custom_target(opennow-core ALL
    ${OPENNOW_BLOOD_DEPLOY}
    COMMAND "${CARGO_EXECUTABLE}" build
            --manifest-path "${CMAKE_CURRENT_SOURCE_DIR}/../native/opennow-core/Cargo.toml"
            --target-dir "${OPENNOW_CORE_TARGET_DIR}"
            --bin opennow-acceptance-verify
            ${OPENNOW_RUST_TARGET_ARGS}
            --release
    COMMAND "${CMAKE_COMMAND}" -E copy_if_different
            "${OPENNOW_CORE_RUST_ARTIFACT_ROOT}/release/opennow-acceptance-verify${OPENNOW_CORE_SUFFIX}"
            "${OPENNOW_BLOOD_OUT}/opennow-acceptance-verify${OPENNOW_CORE_SUFFIX}"
    COMMAND "${CMAKE_COMMAND}" -E copy_if_different
            "${OPENNOW_BLOOD_OUT}/opennow-acceptance-verify${OPENNOW_CORE_SUFFIX}"
            "$<TARGET_FILE_DIR:opennow-qt>/opennow-acceptance-verify${OPENNOW_CORE_SUFFIX}"
    WORKING_DIRECTORY "${CMAKE_CURRENT_SOURCE_DIR}/../native/opennow-core"
    COMMENT "Bundling the OpenNOW Blood application core"
    COMMAND_EXPAND_LISTS
    VERBATIM)
add_dependencies(opennow-core opennow-blood-build)
add_custom_target(opennow-update-helper-build DEPENDS opennow-core)
