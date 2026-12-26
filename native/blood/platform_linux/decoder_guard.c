/* Lets a decoder that traps end its own call instead of its thread. */
#include <stdint.h>
#include <string.h>

/* Only a library has it: a trap ends a whole Blood program. */
extern const char *blood_last_trap_msg(void) __attribute__((weak));

/* Runs `entry(call)` and returns what it returns, or 0 when it trapped, with the reason in `reason`. */
uint64_t opennow_linux_contain(uint64_t entry, uint64_t call, uint8_t *reason, uint64_t bytes) {
    uint64_t answer = ((uint64_t (*)(uint64_t))(uintptr_t)entry)(call);
    if (!answer && blood_last_trap_msg) strncpy((char *)reason, blood_last_trap_msg(), bytes - 1);
    return answer;
}
