#include <stdint.h>
#include <stdio.h>
extern uint64_t reach_total(void);
int main(void) {
    uint64_t total = reach_total();
    printf("host: total %llu\n", (unsigned long long)total);
    return total == 10 ? 0 : 1;
}
