#include "input/WindowWheelRegion.h"

#include <QWheelEvent>

WindowWheelRegion::WindowWheelRegion(QQuickItem *parent) : QQuickItem(parent)
{
    connect(this, &QQuickItem::windowChanged, this, &WindowWheelRegion::updateWindowFilter);
    connect(this, &QQuickItem::enabledChanged, this, &WindowWheelRegion::updateWindowFilter);
    connect(this, &QQuickItem::visibleChanged, this, &WindowWheelRegion::updateWindowFilter);
}

void WindowWheelRegion::updateWindowFilter()
{
    auto *target = isEnabled() && isVisible() ? window() : nullptr;
    if (target == m_filteredWindow) return;
    if (m_filteredWindow) m_filteredWindow->removeEventFilter(this);
    m_filteredWindow = target;
    // When a popup opens, handle its region before the already-installed Qt overlay
    // filter can discard the wheel event on its way to Quick item delivery.
    if (m_filteredWindow) m_filteredWindow->installEventFilter(this);
}

bool WindowWheelRegion::eventFilter(QObject *watched, QEvent *event)
{
    if (watched != m_filteredWindow || event->type() != QEvent::Wheel) return false;
    auto *wheel = static_cast<QWheelEvent *>(event);
    const int pixels = wheel->pixelDelta().y();
    const int angle = wheel->angleDelta().y();
    if ((!pixels && !angle) || !contains(mapFromScene(wheel->position()))) return false;

    emit verticalScroll(pixels, angle);
    wheel->accept();
    return true;
}
