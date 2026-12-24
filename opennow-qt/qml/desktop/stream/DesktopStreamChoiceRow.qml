pragma ComponentBehavior: Bound

import QtQuick
import OpenNOW

Item {
    id: choice
    property string title: ""
    property var options: []
    property string value: ""
    readonly property int currentIndex: Math.max(0, options.findIndex(option => option.value === value))
    readonly property string currentLabel: options[currentIndex] ? String(options[currentIndex].label) : ""
    readonly property Item control: chooser
    signal picked(string value)
    function step(delta) {
        if (options.length === 0) return
        picked(options[(currentIndex + delta + options.length) % options.length].value)
    }
    width: parent ? parent.width : 0
    height: 44
    Rectangle {
        anchors.fill: parent
        anchors.margins: -4
        radius: 12
        color: chooser.activeFocus ? "#0F7FD4FF" : "transparent"
        border.width: 2
        border.color: DesktopTokens.focus
        visible: chooser.activeFocus && AppController.inputMode !== "pointer"
    }
    Text {
        x: 6
        anchors.verticalCenter: parent.verticalCenter
        // A game's name can be long; it gives way to the value.
        width: Math.max(0, prevGlyph.x - x - 8)
        elide: Text.ElideRight
        text: choice.title
        color: DesktopTokens.textHigh
        font.family: DesktopTokens.bodyFont; font.pixelSize: 13; font.weight: Font.Bold
    }
    Item {
        id: chooser
        anchors.fill: parent
        activeFocusOnTab: true
        Accessible.role: Accessible.ComboBox
        Accessible.name: choice.title
        Accessible.description: choice.currentLabel
        Keys.onLeftPressed: event => { choice.step(-1); event.accepted = true }
        Keys.onRightPressed: event => { choice.step(1); event.accepted = true }
        Keys.onReturnPressed: event => { choice.step(1); event.accepted = true }
        Keys.onEnterPressed: event => { choice.step(1); event.accepted = true }
        Keys.onSpacePressed: event => { choice.step(1); event.accepted = true }
        Text {
            id: nextGlyph
            anchors.right: parent.right; anchors.rightMargin: 8
            anchors.verticalCenter: parent.verticalCenter
            text: "›"
            color: DesktopTokens.textMuted
            font.family: DesktopTokens.bodyFont; font.pixelSize: 20; font.weight: Font.Bold
        }
        Text {
            id: valueText
            anchors.right: nextGlyph.left; anchors.rightMargin: 6
            anchors.verticalCenter: parent.verticalCenter
            width: Math.min(implicitWidth, choice.width * 0.5)
            horizontalAlignment: Text.AlignRight
            elide: Text.ElideRight
            text: choice.currentLabel
            color: DesktopTokens.textHigh
            font.family: DesktopTokens.bodyFont; font.pixelSize: 12; font.weight: Font.Bold
        }
        Text {
            id: prevGlyph
            anchors.right: valueText.left; anchors.rightMargin: 6
            anchors.verticalCenter: parent.verticalCenter
            text: "‹"
            color: DesktopTokens.textMuted
            font.family: DesktopTokens.bodyFont; font.pixelSize: 20; font.weight: Font.Bold
        }
        MouseArea {
            anchors.fill: parent
            onClicked: mouse => {
                chooser.forceActiveFocus()
                if (mouse.x >= prevGlyph.x - 6 && mouse.x <= prevGlyph.x + prevGlyph.width + 6)
                    choice.step(-1)
                else
                    choice.step(1)
            }
        }
    }
}
