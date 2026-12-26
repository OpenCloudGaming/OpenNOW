#pragma once

#include <QObject>

// Turns the first SIGTERM, SIGINT or SIGHUP into a Qt signal, so that the application can shut down in order.
// A second one ends the process at once. Windows has no such signals.
class TerminationSignals final : public QObject
{
    Q_OBJECT

public:
    explicit TerminationSignals(QObject *parent = nullptr);
    ~TerminationSignals() override;

signals:
    void received();
};
