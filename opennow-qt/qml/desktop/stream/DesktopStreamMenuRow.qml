pragma ComponentBehavior: Bound

import QtQuick
import OpenNOW

DesktopStreamDrawerButton {
    id: row
    property string title: ""
    property string subtitle: ""
    property string detail: ""
    property color detailColor: DesktopTokens.textFaint
    property string glyph: ""
    property bool danger: false
    property bool drillIn: false
    property bool switchVisible: false
    property string shortcutText: ""
    width: parent ? parent.width : 0
    height: subtitle !== "" ? 58 : 50
    text: title
    Accessible.checkable: switchVisible
    Accessible.checked: checked
    fill: danger ? "#14FF8A80" : "#0FFFFFFF"
    hoverFill: danger ? "#29FF8A80" : "#1FFFFFFF"
    edge: danger ? "#40FF8A80" : "#17FFFFFF"
    Rectangle {
        x: 12; anchors.verticalCenter: parent.verticalCenter
        width: 30; height: 30; radius: 8
        color: row.danger ? "#1FFF8A80" : "#12FFFFFF"
        DesktopGlyph { anchors.centerIn: parent; width: 16; height: 16; icon: row.glyph }
    }
    Column {
        x: 54; anchors.verticalCenter: parent.verticalCenter
        width: parent.width - x - trailing.width - 26
        spacing: 2
        Text {
            width: parent.width
            text: row.title
            color: row.danger ? (Theme.lightMode ? "#9F1239" : "#FFB4AE") : DesktopTokens.textHigh
            font.family: DesktopTokens.bodyFont; font.pixelSize: 13; font.weight: Font.Bold
            elide: Text.ElideRight
        }
        Text {
            width: parent.width
            visible: row.subtitle !== ""
            text: row.subtitle
            color: DesktopTokens.textMuted
            font.family: DesktopTokens.bodyFont; font.pixelSize: 11; font.weight: Font.DemiBold
            elide: Text.ElideRight
        }
    }
    Row {
        id: trailing
        anchors.right: parent.right; anchors.rightMargin: 14
        anchors.verticalCenter: parent.verticalCenter
        spacing: 8
        Text {
            anchors.verticalCenter: parent.verticalCenter
            visible: row.detail !== ""
            text: row.detail
            color: row.detailColor
            font.family: DesktopTokens.monoFont; font.pixelSize: 9
            font.weight: Font.Bold; font.letterSpacing: 0.8
        }
        KeyboardGlyph {
            anchors.verticalCenter: parent.verticalCenter
            visible: row.shortcutText !== ""
            shortcut: row.shortcutText
            keySize: 18
            ink: DesktopTokens.textMuted
        }
        DesktopSettingsToggle {
            anchors.verticalCenter: parent.verticalCenter
            visible: row.switchVisible
            scale: 0.85
            focusPolicy: Qt.NoFocus
            checked: row.checked
            onValueChangedByUser: row.clicked()
        }
        Text {
            anchors.verticalCenter: parent.verticalCenter
            visible: row.drillIn
            text: "›"
            color: DesktopTokens.textMuted
            font.family: DesktopTokens.bodyFont; font.pixelSize: 20; font.weight: Font.Bold
        }
    }
}
