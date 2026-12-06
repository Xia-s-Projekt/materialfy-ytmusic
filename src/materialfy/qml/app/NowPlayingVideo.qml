import QtQuick
import QtMultimedia
import Md3
import Materialfy.Core

// Muted video surface synced to Rust audio playback (Player.positionMs / Player.playing).
// When `active` is false (e.g. Song mode or Now Playing closed), MediaPlayer.source is cleared
// so audio-only playback incurs zero video decode or network overhead.
Item {
    id: root

    property bool active: false
    property real radius: 16
    property bool _everReady: false
    property string _lastTrackId: ""

    // Live VideoOutput exposed so NowPlaying.qml can feed it into a blurred background MultiEffect.
    readonly property alias videoItem: videoOut

    readonly property bool loading: root.active && (
        media.mediaStatus === MediaPlayer.LoadingMedia
        || media.mediaStatus === MediaPlayer.BufferingMedia
        || media.mediaStatus === MediaPlayer.StalledMedia
    )
    // Ready once MediaPlayer has video and reaches LoadedMedia, BufferedMedia, or PlayingState
    // (Qt6 FFmpeg HTTP streaming often stays in LoadedMedia/BufferingMedia while playing frames).
    // Once `_everReady` is latched for the current track, keep `ready` true across brief BufferingMedia
    // transitions during seeks or quality switches so it never flashes back to the cover image.
    readonly property bool ready: root.active
        && media.hasVideo
        && media.error === MediaPlayer.NoError
        && (
            media.mediaStatus === MediaPlayer.LoadedMedia
            || media.mediaStatus === MediaPlayer.BufferedMedia
            || (media.playbackState === MediaPlayer.PlayingState
                && media.mediaStatus !== MediaPlayer.NoMedia
                && media.mediaStatus !== MediaPlayer.InvalidMedia)
            || (root._everReady && media.mediaStatus === MediaPlayer.BufferingMedia)
        )

    function _latchReady() {
        if (root.active && media.hasVideo && media.error === MediaPlayer.NoError && (
            media.mediaStatus === MediaPlayer.LoadedMedia
            || media.mediaStatus === MediaPlayer.BufferedMedia
            || media.playbackState === MediaPlayer.PlayingState
        )) {
            root._everReady = true
        }
    }

    function syncPlayback() {
        if (!root.active || !Player.hasVideo || Player.videoUrl === "") {
            root._everReady = false
            if (media.playbackState !== MediaPlayer.StoppedState)
                media.stop()
            return
        }
        if (media.seekable && Math.abs(media.position - Player.positionMs) > 650)
            media.position = Player.positionMs
        if (Player.playing) {
            if (media.playbackState !== MediaPlayer.PlayingState)
                media.play()
        } else {
            if (media.playbackState === MediaPlayer.PlayingState)
                media.pause()
        }
    }

    onActiveChanged: {
        if (!active)
            _everReady = false
        Qt.callLater(syncPlayback)
    }

    MediaPlayer {
        id: media
        source: root.active && Player.hasVideo ? Player.videoUrl : ""
        audioOutput: AudioOutput {
            muted: true
            volume: 0
        }
        videoOutput: videoOut

        onSourceChanged: {
            if (!root.active || Player.trackId !== root._lastTrackId) {
                root._everReady = false
                root._lastTrackId = Player.trackId
            }
            if (root.active && source.toString() !== "")
                Qt.callLater(root.syncPlayback)
        }

        onMediaStatusChanged: {
            if (!root.active)
                return
            root._latchReady()
            if (mediaStatus === MediaPlayer.LoadedMedia || mediaStatus === MediaPlayer.BufferedMedia) {
                if (media.seekable && Math.abs(media.position - Player.positionMs) > 350)
                    media.position = Player.positionMs
                root.syncPlayback()
            }
        }
        onPlaybackStateChanged: root._latchReady()
        onHasVideoChanged: {
            if (hasVideo && root.active) {
                root._latchReady()
                root.syncPlayback()
            }
        }
        onErrorOccurred: (error, errorString) => {
            root._everReady = false
            console.warn("[video] MediaPlayer error:", error, errorString)
        }
    }

    Connections {
        target: Player
        function onStateChanged() { root.syncPlayback() }
        function onVideoChanged() { Qt.callLater(root.syncPlayback) }
        function onPositionChanged() {
            if (!root.active || !media.seekable)
                return
            if (Math.abs(media.position - Player.positionMs) > 650) {
                media.position = Player.positionMs
                if (Player.playing && media.playbackState !== MediaPlayer.PlayingState)
                    media.play()
            }
        }
    }

    // Render VideoOutput directly with visible: true so Qt6 RHI always delivers video frames
    // (hiding VideoOutput's parent behind MultiEffect caused solid-black frames on Linux OpenGL).
    VideoOutput {
        id: videoOut
        anchors.fill: parent
        visible: root.active
        fillMode: VideoOutput.PreserveAspectFit
    }

    // Material 3 loading skeleton while initial video frames are loading
    Rectangle {
        id: videoSkeleton
        anchors.fill: parent
        radius: root.radius
        color: Theme.surfaceContainerHigh
        clip: true
        opacity: root.active && !root.ready ? 1 : 0
        visible: opacity > 0.001
        Behavior on opacity { NumberAnimation { duration: Theme.motion.effectsDefault } }

        Rectangle {
            id: pulseFill
            anchors.fill: parent
            radius: root.radius
            color: Theme.surfaceContainerHighest
            opacity: 0.45
            SequentialAnimation on opacity {
                running: videoSkeleton.visible && !Theme.reducedMotion && !Theme.lowPower && !Theme.quiet
                loops: Animation.Infinite
                NumberAnimation { from: 0.25; to: 0.65; duration: 900; easing.type: Easing.InOutSine }
                NumberAnimation { from: 0.65; to: 0.25; duration: 900; easing.type: Easing.InOutSine }
            }
        }

        LoadingIndicator {
            anchors.centerIn: parent
            size: 44
            visible: videoSkeleton.visible
        }
    }

    // Subtle re-buffering indicator when a ready video stalls/seeks
    Rectangle {
        anchors.centerIn: parent
        width: 52
        height: 52
        radius: 26
        color: Qt.alpha(Theme.surfaceContainerHigh, 0.85)
        opacity: root.ready && root.loading ? 1 : 0
        visible: opacity > 0.001
        Behavior on opacity { NumberAnimation { duration: Theme.motion.effectsFast } }

        LoadingIndicator {
            anchors.centerIn: parent
            size: 36
            visible: parent.visible
        }
    }
}
