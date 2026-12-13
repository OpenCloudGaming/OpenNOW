#pragma once

#include <QDir>
#include <QFileInfo>
#include <QStandardPaths>
#include <QString>

// Match the core's persisted data directory without changing account/settings
// ownership. Qt's AppDataLocation adds the organization name, unlike the core.
inline QString coreDiagnosticsDataRoot()
{
    auto primary = qEnvironmentVariable("OPENNOW_DATA_DIR");
#ifdef Q_OS_WIN
    if (primary.isEmpty()) {
        const auto roaming = qEnvironmentVariable("APPDATA");
        if (!roaming.isEmpty())
            primary = QDir(roaming).filePath(QStringLiteral("OpenNOW"));
    }
#endif
    if (primary.isEmpty()) {
#ifdef Q_OS_MACOS
        const auto base = QStandardPaths::writableLocation(QStandardPaths::GenericDataLocation);
#else
        const auto base = QStandardPaths::writableLocation(QStandardPaths::GenericConfigLocation);
#endif
        if (base.isEmpty()) return {};
        primary = QDir(base).filePath(QStringLiteral("OpenNOW"));
    }
#ifdef Q_OS_LINUX
    // The core still uses an existing lowercase data directory when the
    // current path is absent. Select it before Qt's log sink creates a new root.
    if (!QFileInfo::exists(primary)) {
        const auto legacy = QFileInfo(primary).dir().filePath(QStringLiteral("opennow"));
        if (QFileInfo::exists(legacy)) return legacy;
    }
#endif
    return primary;
}
