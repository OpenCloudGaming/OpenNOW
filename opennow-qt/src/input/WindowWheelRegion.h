#pragma once

#include <QPointer>
#include <QQuickItem>
#include <QQuickWindow>

class WindowWheelRegion : public QQuickItem
{
    Q_OBJECT

public:
    explicit WindowWheelRegion(QQuickItem *parent = nullptr);

signals:
    void verticalScroll(int pixels, int angle);

protected:
    bool eventFilter(QObject *watched, QEvent *event) override;

private:
    void updateWindowFilter();

    QPointer<QQuickWindow> m_filteredWindow;
};
