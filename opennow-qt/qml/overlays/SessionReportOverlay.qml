import QtQuick
import QtQuick.Controls
import OpenNOW

FocusScope {
    id: root
    objectName: "desktopSessionReport"
    anchors.fill: parent
    focus: true
    readonly property var report: ShellStore.lastSessionReport || ({})
    readonly property bool errorCountsKnown: report.decoderErrors !== undefined
        && report.decoderErrors !== null && report.outputErrors !== undefined
        && report.outputErrors !== null
    Accessible.name: qsTr("Session report")
    Accessible.role: Accessible.Dialog

    function duration(value) {
        const seconds = Math.max(0, Math.floor(Number(value || 0) / 1000))
        const hours = Math.floor(seconds / 3600)
        const minutes = Math.floor((seconds % 3600) / 60)
        const remainder = seconds % 60
        return (hours > 0 ? String(hours).padStart(2, "0") + ":" : "")
            + String(minutes).padStart(2, "0") + ":" + String(remainder).padStart(2, "0")
    }

    function dropValue(key, unit, decimals) {
        const value = root.report.drops && root.report.drops[key]
        return value !== undefined && value !== null && Number.isFinite(Number(value))
            ? Number(value).toFixed(decimals || 0) + " " + unit : "—"
    }

    Rectangle { anchors.fill: parent; color: Qt.rgba(0, 0, 0, 0.62) }

    GlassPanel {
        id: panel
        objectName: "sessionReportPanel"
        readonly property real inset: 32
        anchors.centerIn: parent
        width: Math.min(parent.width - 80, 790)
        height: Math.min(parent.height - 40, reportContents.height + footer.height + 18 + inset * 2)
        panelRadius: 42
        color: Qt.rgba(Theme.shell.r, Theme.shell.g, Theme.shell.b, 1)
        Flickable {
            id: body
            objectName: "sessionReportScroll"
            anchors.top: parent.top; anchors.topMargin: panel.inset
            anchors.left: parent.left; anchors.leftMargin: panel.inset
            anchors.right: parent.right; anchors.rightMargin: panel.inset
            anchors.bottom: footer.top; anchors.bottomMargin: 18
            contentWidth: width
            contentHeight: reportContents.height
            interactive: contentHeight > height
            clip: true
            boundsBehavior: Flickable.StopAtBounds
            ScrollBar.vertical: ScrollBar {
                parent: panel
                x: panel.width - width - 12
                y: body.y
                height: body.height
                width: 9
                policy: body.interactive ? ScrollBar.AlwaysOn : ScrollBar.AlwaysOff
            }
            Column {
                id: reportContents
                width: body.width; spacing: 18
                Text { text: qsTr("SESSION COMPLETE"); color: Theme.mint; font.family: Theme.monoFont; font.pixelSize: 13; font.weight: Font.Black; font.letterSpacing: 1.5 }
                Text { width: parent.width; text: root.report.gameTitle || qsTr("GeForce NOW"); color: Theme.label; font.family: Theme.displayFont; font.pixelSize: 36; font.weight: Font.Black; elide: Text.ElideRight }
                Text { text: qsTr("Played for %1").arg(root.duration(root.report.durationMs)); color: Theme.textMuted; font.family: Theme.bodyFont; font.pixelSize: 18 }
                Grid {
                    id: reportGrid
                    width: parent.width; columns: 3; columnSpacing: 12; rowSpacing: 12
                    Repeater {
                        model: [
                            {label:qsTr("Transport"), value:root.report.transport || "—"},
                            {label:qsTr("Media backend"), value:root.report.mediaBackend || "—"},
                            {label:qsTr("First frame"), value:Number(root.report.firstFrameLatencyMs || 0) > 0 ? Number(root.report.firstFrameLatencyMs) + " ms" : "—"},
                            {label:qsTr("Recoveries"), value:root.report.recoveries !== undefined && root.report.recoveries !== null ? String(Number(root.report.recoveries)) : "—"},
                            {label:qsTr("Decoder errors"), value:root.report.decoderErrors !== undefined && root.report.decoderErrors !== null ? String(Number(root.report.decoderErrors)) : "—"},
                            {label:qsTr("Video drops"), value:root.dropValue("videoDropCount", qsTr("frames"))},
                            {label:qsTr("Audio discarded"), value:root.dropValue("audioDiscardedMs", "ms", 1)},
                            {label:qsTr("Audio queue drops"), value:root.dropValue("audioPacketDropCount", qsTr("packets / blocks"))},
                            {label:qsTr("Callback drops"), value:root.dropValue("callbackDropCount", qsTr("callbacks"))}
                        ]
                        GlassPanel {
                            id: reportCard
                            required property var modelData
                            width: (reportGrid.width - (reportGrid.columns - 1) * reportGrid.columnSpacing) / reportGrid.columns
                            height: Math.max(92, metricText.implicitHeight + 24)
                            panelRadius: 22
                            Column {
                                id: metricText
                                width: parent.width - 24
                                anchors.centerIn: parent; spacing: 5
                                Text {
                                    width: parent.width
                                    horizontalAlignment: Text.AlignHCenter
                                    wrapMode: Text.Wrap
                                    text: reportCard.modelData.label
                                    color: Theme.textMuted; font.family: Theme.bodyFont; font.pixelSize: 12
                                }
                                Text {
                                    objectName: "sessionReportMetricValue"
                                    width: parent.width
                                    horizontalAlignment: Text.AlignHCenter
                                    wrapMode: Text.Wrap
                                    text: reportCard.modelData.value
                                    textFormat: Text.PlainText
                                    color: Theme.label; font.family: Theme.monoFont; font.pixelSize: 18; font.weight: Font.Bold
                                }
                            }
                        }
                    }
                }
                Text {
                    visible: Number(root.report.drops && root.report.drops.otherQueueDropCount || 0) > 0
                    width: parent.width
                    wrapMode: Text.Wrap
                    text: qsTr("Unclassified drops: %1").arg(root.dropValue("otherQueueDropCount", qsTr("items")))
                    color: Theme.textMuted; font.family: Theme.bodyFont; font.pixelSize: 15
                }
            }
        }
        Column {
            id: footer
            anchors.left: body.left; anchors.right: body.right
            anchors.bottom: panel.bottom; anchors.bottomMargin: panel.inset
            spacing: 18
            Text {
                objectName: "sessionReportErrorStatus"
                width: parent.width
                text: !root.errorCountsKnown
                    ? qsTr("Error telemetry was unavailable for this session.")
                    : Number(root.report.decoderErrors) + Number(root.report.outputErrors) === 0
                        ? qsTr("The native media path completed without decoder or presentation errors.")
                        : qsTr("Open Diagnostics for the redacted recovery timeline.")
                color: root.errorCountsKnown
                    && Number(root.report.decoderErrors) + Number(root.report.outputErrors) === 0
                    ? Theme.mint : Theme.yellow
                font.family: Theme.bodyFont; font.pixelSize: 15; wrapMode: Text.Wrap
            }
            Row {
                anchors.horizontalCenter: parent.horizontalCenter; spacing: 14
                GlassButton { id: doneButton; objectName: "sessionReportDoneButton"; width: 210; text: qsTr("Done"); glyph: "A"; primary: true; onClicked: AppController.showOverlay("") }
                GlassButton { objectName: "sessionReportDiagnosticsButton"; width: 250; text: qsTr("Open diagnostics"); glyph: "X"; onClicked: { AppController.showOverlay(""); AppController.navigate("diagnostics") } }
            }
        }
        // OverlayHost owns the single reveal transform.
    }
    Component.onCompleted: doneButton.forceActiveFocus()
}
