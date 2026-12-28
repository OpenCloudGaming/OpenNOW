/* The opennow-streamer program. Its code is in the streamer library, which the Qt application loads as well, so that
 * the engine is compiled and shipped once. This opens the library beside the program and gives it the main thread.
 * It is C because a Blood program takes seconds to build, however small it is. */
#include <stdint.h>
#include <stdio.h>
#ifdef _WIN32
#include <windows.h>
#else
#include <dlfcn.h>
#endif

/* streamer_ffi/program.blood has the same number. Raise both when the call changes. */
#define PROGRAM_INTERFACE 1

typedef int32_t (*program_t)(uint32_t program_interface);

int main(void) {
#if defined(_WIN32)
    HMODULE library = LoadLibraryExW(L"opennow_streamer_ffi.dll", NULL, LOAD_LIBRARY_SEARCH_APPLICATION_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32);
    if (library == NULL) {
        fprintf(stderr, "Error: opennow_streamer_ffi.dll could not be loaded: Windows error %lu\n", GetLastError());
        return 1;
    }
    program_t program = (program_t)(void *)GetProcAddress(library, "opennow_streamer_program");
#else
#if defined(__APPLE__)
    void *library = dlopen("@loader_path/libopennow_streamer_ffi.dylib", RTLD_NOW | RTLD_LOCAL);
#else
    void *library = dlopen("$ORIGIN/libopennow_streamer_ffi.so", RTLD_NOW | RTLD_LOCAL);
#endif
    if (library == NULL) {
        fprintf(stderr, "Error: the streamer library could not be loaded: %s\n", dlerror());
        return 1;
    }
    program_t program = (program_t)dlsym(library, "opennow_streamer_program");
#endif
    if (program == NULL) {
        fprintf(stderr, "Error: the streamer library is from another version of OpenNOW\n");
        return 1;
    }
    return program(PROGRAM_INTERFACE);
}
