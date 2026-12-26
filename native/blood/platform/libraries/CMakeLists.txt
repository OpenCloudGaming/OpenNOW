# Builds the libraries that the platform package opens at run time: opennow-sdl2 for sound devices and the
# streamer's own window, opennow-opus, and opennow-openh264, which only the opennow-streamer program opens. They
# are the sources the Rust streamer links, under names of their own so that they can never be mistaken for the
# system's or for the SDL3 that the Qt application uses. Also builds opennow-streamer, a small C program that
# starts the Blood code in the streamer library. The results land in <build>/lib and have to be shipped beside
# the library that holds the Blood code.
cmake_minimum_required(VERSION 3.24)
project(opennow_blood_libraries C CXX)

if(NOT CMAKE_BUILD_TYPE AND NOT CMAKE_CONFIGURATION_TYPES)
  set(CMAKE_BUILD_TYPE Release)
endif()
set(CMAKE_C_STANDARD 99)
set(CMAKE_POSITION_INDEPENDENT_CODE ON)
set(CMAKE_SKIP_INSTALL_RULES ON)

set(OPENNOW_SDL2_SOURCE "" CACHE PATH "SDL 2.32.10, or empty to download it")
set(OPENNOW_OPENH264_SOURCE "" CACHE PATH "The openh264-sys2 0.9.8 crate, or empty to download it")
set(OPENNOW_OPUS_SOURCE "${CMAKE_CURRENT_SOURCE_DIR}/../../../opennow-streamer/vendor/audiopus-sys/opus" CACHE PATH "The vendored Opus")

set(SDL_SHARED ON CACHE BOOL "" FORCE)
set(SDL_STATIC OFF CACHE BOOL "" FORCE)
set(SDL_TEST OFF CACHE BOOL "" FORCE)
set(SDL2_DISABLE_SDL2MAIN ON CACHE BOOL "" FORCE)
set(SDL2_DISABLE_INSTALL ON CACHE BOOL "" FORCE)
include(FetchContent)
if(OPENNOW_SDL2_SOURCE)
  set(FETCHCONTENT_SOURCE_DIR_SDL2 "${OPENNOW_SDL2_SOURCE}")
endif()
FetchContent_Declare(sdl2 GIT_REPOSITORY https://github.com/libsdl-org/SDL.git GIT_TAG 5d249570393f7a37e037abf22cd6012a4cc56a71)
FetchContent_MakeAvailable(sdl2)
if(UNIX AND NOT APPLE)
  # SDL leaves out what it finds no headers for, and the application would have no sound.
  foreach(backend PULSEAUDIO ALSA X11)
    get_directory_property(found DIRECTORY "${sdl2_SOURCE_DIR}" DEFINITION HAVE_${backend})
    if(NOT found)
      message(FATAL_ERROR "SDL found no ${backend} headers. Install libpulse-dev, libasound2-dev, libx11-dev and libxext-dev.")
    endif()
  endforeach()
endif()

set(OPUS_BUILD_SHARED_LIBRARY ON CACHE BOOL "" FORCE)
set(BUILD_SHARED_LIBS ON)
add_subdirectory("${OPENNOW_OPUS_SOURCE}" opus)

if(OPENNOW_OPENH264_SOURCE)
  set(FETCHCONTENT_SOURCE_DIR_OPENH264 "${OPENNOW_OPENH264_SOURCE}")
endif()
FetchContent_Declare(openh264 URL https://static.crates.io/crates/openh264-sys2/openh264-sys2-0.9.8.crate
  URL_HASH SHA256=6ada29a4cadc13d4d326737af87c13e224210d7d99fe47594e9f3f9b0102fd70 DOWNLOAD_NAME openh264.tar.gz)
FetchContent_MakeAvailable(openh264)
add_subdirectory(openh264)

foreach(library SDL2 opus openh264)
  string(TOLOWER "opennow-${library}" name)
  set_target_properties(${library} PROPERTIES
    OUTPUT_NAME "${name}" OUTPUT_NAME_RELEASE "${name}" OUTPUT_NAME_DEBUG "${name}" DEBUG_POSTFIX ""
    LIBRARY_OUTPUT_DIRECTORY "$<1:${CMAKE_BINARY_DIR}/lib>" RUNTIME_OUTPUT_DIRECTORY "$<1:${CMAKE_BINARY_DIR}/lib>")
  if(WIN32)
    set_target_properties(${library} PROPERTIES PREFIX "")
  else()
    # No version links to ship: the file name is the whole name.
    set_property(TARGET ${library} PROPERTY VERSION)
    set_property(TARGET ${library} PROPERTY SOVERSION)
  endif()
  if(APPLE)
    set_target_properties(${library} PROPERTIES INSTALL_NAME_DIR "@rpath" MACOSX_RPATH ON)
  elseif(UNIX)
    # Its own functions first, whatever SDL the process already holds.
    target_link_options(${library} PRIVATE "LINKER:-Bsymbolic")
  endif()
endforeach()

add_executable(opennow-streamer "${CMAKE_CURRENT_SOURCE_DIR}/../../launcher/launcher.c")
target_link_libraries(opennow-streamer PRIVATE ${CMAKE_DL_LIBS})
set_target_properties(opennow-streamer PROPERTIES RUNTIME_OUTPUT_DIRECTORY "$<1:${CMAKE_BINARY_DIR}/lib>"
  MSVC_RUNTIME_LIBRARY MultiThreaded)
if(MSVC)
  # The core runs this program in the background, so it must not open a console. The stack is what Blood gives a program.
  target_link_options(opennow-streamer PRIVATE /SUBSYSTEM:WINDOWS /ENTRY:mainCRTStartup /STACK:8388608)
endif()
