/* Blood returns zero from an exported function that traps, and zero is OPENNOW_STREAMER_OK. Blood code asks
 * here instead, and learns whether the function trapped. A trap in a program ends the program, so the test
 * programs, which are no library, have nothing to ask. */
#include <stddef.h>
#include <stdint.h>

#if defined(_MSC_VER)
int32_t opennow_ffi_no_trap_code(void) { return 0; }
const char *opennow_ffi_no_trap_message(void) { return ""; }
extern int32_t blood_last_trap_code(void);
extern const char *blood_last_trap_msg(void);
#pragma comment(linker, "/alternatename:blood_last_trap_code=opennow_ffi_no_trap_code")
#pragma comment(linker, "/alternatename:blood_last_trap_msg=opennow_ffi_no_trap_message")
static int32_t trap_code(void) { return blood_last_trap_code(); }
#elif defined(__APPLE__)
#include <dlfcn.h>
static int32_t trap_code(void) {
    int32_t (*code)(void) = (int32_t (*)(void))dlsym(RTLD_SELF, "blood_last_trap_code");
    return code ? code() : 0;
}
static const char *blood_last_trap_msg(void) {
    const char *(*message)(void) = (const char *(*)(void))dlsym(RTLD_SELF, "blood_last_trap_msg");
    return message ? message() : "";
}
#else
extern int32_t blood_last_trap_code(void) __attribute__((weak));
extern const char *blood_last_trap_msg(void) __attribute__((weak));
static int32_t trap_code(void) { return blood_last_trap_code ? blood_last_trap_code() : 0; }
#endif

extern int32_t opennow_ffi_run(uint32_t call, uint64_t a, uint64_t b, uint64_t c, uint64_t d, uint64_t e);

/* Runs one call. `used` is the length of the trap's message in `message`, or 0 when nothing trapped. */
int32_t opennow_ffi_guard(uint32_t call, uint64_t a, uint64_t b, uint64_t c, uint64_t d, uint64_t e,
                          uint8_t *message, size_t room, uint64_t *used) {
    int32_t status = opennow_ffi_run(call, a, b, c, d, e);
    *used = 0;
    if (trap_code() == 0) return status;
    const char *text = blood_last_trap_msg();
    if (text == NULL || *text == 0) text = "trap";
    size_t length = 0;
    while (length < room && text[length] != 0) { message[length] = (uint8_t)text[length]; length++; }
    *used = length;
    return 255;
}
