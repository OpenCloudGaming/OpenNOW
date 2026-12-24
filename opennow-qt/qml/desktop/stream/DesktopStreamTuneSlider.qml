pragma ComponentBehavior: Bound

import QtQuick
import OpenNOW

Item {
    id: tune
    property string title: ""
    property string note: ""
    property real value: 0
    property int maximum: 50
    property int minimum: 0
    property int step: 1
    property int trailingWidth: 0
    property string suffix: "%"
    readonly property alias control: slider.control
    signal committed(int value)
    width: parent ? parent.width : 0
    height: 58
    Rectangle {
        anchors.fill: parent
        anchors.margins: -4
        radius: 12
        color: slider.control.activeFocus ? "#0F7FD4FF" : "transparent"
        border.width: 2
        border.color: DesktopTokens.focus
        visible: slider.control.activeFocus && AppController.inputMode !== "pointer"
    }
    Text {
        x: 6; y: 4
        text: tune.title
        color: DesktopTokens.textHigh
        font.family: DesktopTokens.bodyFont; font.pixelSize: 13; font.weight: Font.Bold
    }
    Text {
        anchors.right: parent.right; anchors.rightMargin: tune.trailingWidth + 6; y: 6
        text: tune.note
        color: DesktopTokens.textFaint
        font.family: DesktopTokens.monoFont; font.pixelSize: 9; font.weight: Font.Bold; font.letterSpacing: 0.9
    }
    DesktopSettingsSlider {
        id: slider
        x: 6; y: 26
        from: tune.minimum; to: tune.maximum; stepSize: tune.step
        value: tune.value
        suffix: tune.suffix
        wheelEnabled: true
        accessibleName: tune.title
        trackWidth: tune.width - 12 - tune.trailingWidth - DesktopTokens.px(80) - spacing
        onCommitted: value => tune.committed(Math.round(value))
    }
}
