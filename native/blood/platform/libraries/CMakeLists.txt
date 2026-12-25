# Builds the two C libraries that the platform package opens at run time: opennow-sdl2 for sound devices and
# opennow-opus. They are the sources the Rust streamer links, under names of their own so that they can never be
# mistaken for the system's or for the SDL3 that the Qt application uses. The results land in <build>/lib and
# have to be shipped beside the program that holds the Blood code.
cmake_minimum_required(VERSION 3.24)
project(opennow_blood_libraries C)

if(NOT CMAKE_BUILD_TYPE AND NOT CMAKE_CONFIGURATION_TYPES)
  set(CMAKE_BUILD_TYPE Release)
endif()
set(CMAKE_C_STANDARD 99)
set(CMAKE_POSITION_INDEPENDENT_CODE ON)
set(CMAKE_SKIP_INSTALL_RULES ON)

set(OPENNOW_SDL2_SOURCE "" CACHE PATH "SDL 2.32.10, or empty to download it")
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
  foreach(backend PULSEAUDIO ALSA)
    get_directory_property(found DIRECTORY "${sdl2_SOURCE_DIR}" DEFINITION HAVE_${backend})
    if(NOT found)
      message(FATAL_ERROR "SDL found no ${backend} headers. Install libpulse-dev and libasound2-dev.")
    endif()
  endforeach()
endif()

set(OPUS_BUILD_SHARED_LIBRARY ON CACHE BOOL "" FORCE)
set(BUILD_SHARED_LIBS ON)
add_subdirectory("${OPENNOW_OPUS_SOURCE}" opus)

foreach(library SDL2 opus)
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
