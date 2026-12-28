#include "app/TerminationSignals.h"

#include <QtGlobal>

#ifdef Q_OS_UNIX
#include <QSocketNotifier>

#include <cerrno>
#include <csignal>
#include <fcntl.h>
#include <unistd.h>

namespace {
constexpr int Signals[] = {SIGTERM, SIGINT, SIGHUP};
int pipeEnds[2] = {-1, -1};
volatile std::sig_atomic_t seen[NSIG] = {};

// Counts instead of asking for SA_RESETHAND, with which Rosetta sometimes ends an Intel application at the first signal.
void forward(int number)
{
    if (seen[number]) {
        std::signal(number, SIG_DFL);
        ::raise(number);
        return;
    }
    seen[number] = 1;
    const int previousError = errno;
    const char byte = 0;
    [[maybe_unused]] const auto written = ::write(pipeEnds[1], &byte, 1);
    errno = previousError;
}

void replaceHandler(int number, void (*expected)(int), void (*handler)(int))
{
    struct sigaction current {};
    // A signal that whoever started OpenNOW told it to ignore, as nohup does, stays ignored.
    if (sigaction(number, nullptr, &current) != 0 || current.sa_handler != expected) return;
    struct sigaction action {};
    action.sa_handler = handler;
    action.sa_flags = SA_RESTART;
    sigemptyset(&action.sa_mask);
    sigaction(number, &action, nullptr);
}
}

TerminationSignals::TerminationSignals(QObject *parent)
    : QObject(parent)
{
    if (::pipe(pipeEnds) != 0) {
        qWarning("Could not watch for termination signals");
        return;
    }
    for (const int end : pipeEnds) {
        ::fcntl(end, F_SETFD, FD_CLOEXEC);
        ::fcntl(end, F_SETFL, O_NONBLOCK);
    }
    auto *notifier = new QSocketNotifier(pipeEnds[0], QSocketNotifier::Read, this);
    connect(notifier, &QSocketNotifier::activated, this, [this, notifier] {
        notifier->setEnabled(false);
        emit received();
    });
    for (const int number : Signals) replaceHandler(number, SIG_DFL, forward);
}

TerminationSignals::~TerminationSignals()
{
    if (pipeEnds[0] < 0) return;
    for (const int number : Signals) replaceHandler(number, forward, SIG_DFL);
    delete findChild<QSocketNotifier *>();
    for (int &end : pipeEnds) {
        ::close(end);
        end = -1;
    }
}
#else
TerminationSignals::TerminationSignals(QObject *parent)
    : QObject(parent)
{
}

TerminationSignals::~TerminationSignals() = default;
#endif
