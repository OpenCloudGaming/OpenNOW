/* Loads the session as Qt does, plays scripts whose decoder crashes, and stays alive.
 *
 * usage: host SCRIPT BACKEND POINT TIMESTAMP [ROUNDS] */
#include <dirent.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <sys/resource.h>

int32_t opennow_crash_play(const uint8_t *script, uint64_t bytes, const char *backend, const char *point, uint64_t timestamp_us);

static int open_files(void) {
    int count = 0;
    DIR *files = opendir("/proc/self/fd");
    while (readdir(files)) count++;
    closedir(files);
    return count;
}

int main(int argc, char **argv) {
    static uint8_t script[1 << 24];
    FILE *file = argc > 4 ? fopen(argv[1], "rb") : NULL;
    if (!file) return 2;
    uint64_t bytes = fread(script, 1, sizeof script, file);
    fclose(file);
    int rounds = argc > 5 ? atoi(argv[5]) : 1;
    for (int i = 0; i < rounds; i++) {
        int32_t answer = opennow_crash_play(script, bytes, argv[2], argv[3], strtoull(argv[4], NULL, 10));
        struct rusage used;
        getrusage(RUSAGE_SELF, &used);
        printf("host answer %d files %d memory %ld\n", answer, open_files(), used.ru_maxrss);
        fflush(stdout);
    }
    return 0;
}
