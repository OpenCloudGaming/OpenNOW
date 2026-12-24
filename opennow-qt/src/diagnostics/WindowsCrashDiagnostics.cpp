#include "diagnostics/WindowsCrashDiagnostics.h"
#include "diagnostics/DiagnosticsPaths.h"

#include <QDir>
#include <QFile>
#include <QMutex>
#include <QtLogging>
#include <atomic>
#include <csignal>
#include <mutex>
#include <string>

#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#include <dbghelp.h>

namespace {
using namespace Qt::StringLiterals;

struct Diagnostics
{
    QString logPath;
    QMutex logMutex;
    std::atomic<QtMessageHandler> previousMessageHandler{nullptr};
    std::wstring dumpPath;
    std::wstring temporaryDumpPath;
    HANDLE dumpRequested = nullptr;
    HANDLE dumpThread = nullptr;
    LONG dumpClaimed = 0;
    EXCEPTION_RECORD exceptionRecord{};
    CONTEXT exceptionContext{};
    EXCEPTION_POINTERS exceptionPointers{};
    MINIDUMP_EXCEPTION_INFORMATION exception{};
};

// Handlers are active through static teardown. Windows reclaims the handles
// and memory when the process exits.
Diagnostics *diagnostics = nullptr;

void logQtMessage(QtMsgType type, const QMessageLogContext &context, const QString &message)
{
    auto &state = *diagnostics;
    if (type != QtDebugMsg) {
        std::unique_lock lock(state.logMutex, std::try_to_lock);
        if (lock.owns_lock()) {
            constexpr qint64 maxLogBytes = 2 * 1024 * 1024;
            auto line = qFormatLogMessage(type, context, message).left(2048).toUtf8();
            line.replace('\r', ' ').replace('\n', ' ').append('\n');
            QFile file(state.logPath);
            if (file.open(QIODevice::WriteOnly | QIODevice::Append)) {
                if (file.size() + line.size() > maxLogBytes) {
                    file.close();
                    const auto previous = state.logPath + u".previous"_s;
                    QFile::remove(previous);
                    if (QFile::rename(state.logPath, previous))
                        file.open(QIODevice::WriteOnly | QIODevice::Append);
                }
                if (file.isOpen()) file.write(line);
            }
        }
    }
    if (const auto previous = state.previousMessageHandler.load(std::memory_order_relaxed))
        previous(type, context, message);
}

DWORD WINAPI writeDump(void *data)
{
    auto &state = *static_cast<Diagnostics *>(data);
    if (WaitForSingleObject(state.dumpRequested, INFINITE) != WAIT_OBJECT_0) return 1;
    const HANDLE file = CreateFileW(state.temporaryDumpPath.c_str(), GENERIC_WRITE, 0,
                                    nullptr, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, nullptr);
    if (file == INVALID_HANDLE_VALUE) return 1;
    const bool written = MiniDumpWriteDump(GetCurrentProcess(), GetCurrentProcessId(), file,
                                           MiniDumpNormal, &state.exception, nullptr, nullptr);
    CloseHandle(file);
    if (written && MoveFileExW(state.temporaryDumpPath.c_str(), state.dumpPath.c_str(),
                               MOVEFILE_REPLACE_EXISTING)) {
        return 0;
    }
    DeleteFileW(state.temporaryDumpPath.c_str());
    return 1;
}

void requestDump(const EXCEPTION_RECORD &record, const CONTEXT &context)
{
    auto &state = *diagnostics;
    if (InterlockedCompareExchange(&state.dumpClaimed, 1, 0) == 0) {
        state.exceptionRecord = record;
        state.exceptionRecord.ExceptionRecord = nullptr;
        state.exceptionContext = context;
        state.exceptionPointers = {&state.exceptionRecord, &state.exceptionContext};
        state.exception.ThreadId = GetCurrentThreadId();
        state.exception.ExceptionPointers = &state.exceptionPointers;
        state.exception.ClientPointers = FALSE;
        if (!SetEvent(state.dumpRequested)) return;
    }
    // Let the dump writer inspect the failing thread before the process ends.
    // Bound the wait in case the damaged process is deadlocked.
    WaitForSingleObject(state.dumpThread, 5000);
}

LONG WINAPI captureUnhandledException(EXCEPTION_POINTERS *pointers)
{
    requestDump(*pointers->ExceptionRecord, *pointers->ContextRecord);
    return EXCEPTION_CONTINUE_SEARCH;
}

// abort() and std::terminate() end the process without an unhandled
// exception. The CRT raises SIGABRT first, on the aborting thread.
void captureAbort(int)
{
    CONTEXT context{};
    RtlCaptureContext(&context);
    EXCEPTION_RECORD record{};
    record.ExceptionCode = 0x40000015; // STATUS_FATAL_APP_EXIT
    requestDump(record, context);
}
}

void installWindowsCrashDiagnostics()
{
    if (diagnostics) return;
    const auto dataRoot = coreDiagnosticsDataRoot();
    if (dataRoot.isEmpty()) return;
    QDir directory(dataRoot);
    if (!directory.mkpath(u"diagnostics"_s) || !directory.cd(u"diagnostics"_s)) return;

    diagnostics = new Diagnostics;
    auto &state = *diagnostics;
    state.logPath = directory.filePath(u"qt-process.log"_s);
    state.dumpPath = QDir::toNativeSeparators(directory.absoluteFilePath(u"OpenNOW.dmp"_s)).toStdWString();
    state.temporaryDumpPath = state.dumpPath + L".pending";
    state.previousMessageHandler.store(qInstallMessageHandler(logQtMessage), std::memory_order_relaxed);
    state.dumpRequested = CreateEventW(nullptr, FALSE, FALSE, nullptr);
    if (state.dumpRequested) {
        state.dumpThread = CreateThread(nullptr, 0, writeDump, &state, 0, nullptr);
        if (state.dumpThread) {
            SetUnhandledExceptionFilter(captureUnhandledException);
            std::signal(SIGABRT, captureAbort);
            return;
        }
        CloseHandle(state.dumpRequested);
    }
    qWarning("Could not start the Windows crash dump writer");
}
