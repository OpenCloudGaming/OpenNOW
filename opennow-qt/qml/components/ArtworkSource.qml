import QtQuick
import OpenNOW

QtObject {
    id: root
    property string sourceUrl: ""
    property bool active: true
    property bool requestActive: active
    property string retainedSource: ""
    readonly property string resolvedUrl: active ? ShellStore.artworkUrl(sourceUrl) : ""
    readonly property bool failed: active && Boolean(ShellStore.artworkRetrySources
        && ShellStore.artworkRetrySources[sourceUrl])

    readonly property string failureReason: failed ? String(ShellStore.artworkRetrySources[sourceUrl].reason || "") : ""

    function reportImageStatus(status, imageSource) {
        if (active && (status === Image.Error || status === Image.Ready))
            ShellStore.reportArtworkLoad(sourceUrl, String(imageSource), status === Image.Error)
    }

    function ensureRequested() {
        const wanted = active && requestActive ? sourceUrl : ""
        if (wanted !== retainedSource) {
            if (retainedSource !== "") ShellStore.releaseArtwork(retainedSource)
            retainedSource = wanted
            if (wanted !== "") ShellStore.retainArtwork(wanted)
        }
        if (wanted !== "")
            ShellStore.requestArtwork(sourceUrl)
    }

    onSourceUrlChanged: ensureRequested()
    onActiveChanged: ensureRequested()
    onRequestActiveChanged: ensureRequested()
    Component.onCompleted: ensureRequested()
    Component.onDestruction: if (retainedSource !== "") ShellStore.releaseArtwork(retainedSource)

    property Connections storeConnection: Connections {
        target: ShellStore
        function onReadyChanged() { root.ensureRequested() }
    }
}
