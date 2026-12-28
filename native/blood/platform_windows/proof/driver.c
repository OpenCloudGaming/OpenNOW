#include <stdio.h>
#include <windows.h>

typedef unsigned (*step)(void);
typedef unsigned (*notify_step)(void (*)(unsigned long long), unsigned long long, unsigned);

static volatile LONG calls;
static DWORD caller;

static void on_notify(unsigned long long context) {
    InterlockedAdd(&calls, (LONG)context);
    caller = GetCurrentThreadId();
}

static DWORD WINAPI run_step(void *address) { return ((step)address)(); }

int main(void) {
    HMODULE dll = LoadLibraryW(L"windows_proof.dll");
    if (!dll) { printf("LoadLibrary failed: %lu\n", GetLastError()); return 1; }
    int failed = 0;
    const char *names[] = {"opennow_windows_proof_d3d11", "opennow_windows_proof_media_foundation",
                           "opennow_windows_proof_window"};
    for (int i = 0; i < 3; i++) {
        step run = (step)GetProcAddress(dll, names[i]);
        unsigned here = run ? run() : 999, there = 999;
        if (i < 2 && run) {
            HANDLE thread = CreateThread(0, 0, run_step, run, 0, 0);
            WaitForSingleObject(thread, INFINITE);
            DWORD code = 999;
            GetExitCodeThread(thread, &code);
            there = code;
        } else there = 0;
        printf("%s main=%u worker=%u\n", names[i], here, there);
        failed |= here || there;
    }
    notify_step notify = (notify_step)GetProcAddress(dll, "opennow_windows_proof_notify");
    unsigned result = notify ? notify(on_notify, 7, 1000) : 999;
    int right_thread = caller && caller != GetCurrentThreadId();
    printf("opennow_windows_proof_notify result=%u calls=%ld other_thread=%d\n", result, calls, right_thread);
    failed |= result || calls != 7000 || !right_thread;
    puts(failed ? "FAILED" : "ALL PASSED");
    return failed;
}
