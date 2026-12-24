import QtQuick

QtObject {
    id: root
    required property var settings
    required property bool applicationActive
    required property bool streaming
    required property bool nativeRuntimeReady
    property bool streamMuted: false
    signal audioMuteRequested(bool muted)
    signal reminderRequested()
    property bool lastRequestedMute: false

    readonly property bool audioMuted: streamMuted
        || (settings.muteWhenOutOfFocus === true && !applicationActive)
    readonly property bool reminderRunning: settings.backgroundStreamReminder === true
        && streaming && !applicationActive

    onAudioMutedChanged: syncAudioMute()
    onNativeRuntimeReadyChanged: syncAudioMute()

    function syncAudioMute() {
        if (!nativeRuntimeReady || (!audioMuted && !lastRequestedMute))
            return
        lastRequestedMute = audioMuted
        audioMuteRequested(audioMuted)
    }

    property Timer reminderTimer: Timer {
        interval: 300000
        repeat: true
        running: root.reminderRunning
        onTriggered: {
            if (root.reminderRunning)
                root.reminderRequested()
        }
    }
}
