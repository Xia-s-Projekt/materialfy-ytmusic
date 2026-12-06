import QtQuick
import QtQuick.Layouts
import QtQuick.Effects
import Md3
import Materialfy.Core

// Fullscreen player. It opens through a "window" — a random MD3 Expressive shape:
// phase 1 — the shape rotates quickly and grows from tiny (on the mini player cover) to medium,
// moving toward the center; phase 2 — it grows to fill the screen until the whole screen is inside it.
// Closing is the same path in reverse. The mask (MultiEffect) is enabled only for the duration of the transition.
Item {
    id: root

    property bool open: false
    // Volume levels are needed (Player.levelsWanted is set by Main.qml — the island asks for them too): on another device
    // there is no level — the remote does not request it and does not "breathe"; the same for the mini player (MiniMode) — there the cover and background breathe in time
    readonly property bool wantsLevels: ((visible && open) || (Window.window && Window.window.layoutMode === "mini"))
        && Settings.coverPulse && Player.playing && Player.isLocal === true && !Theme.quiet
    property point origin: Qt.point(width / 2, height - 60)
    property string tab: "queue"           // queue | lyrics | "" ("" — center mode: no queue/lyrics)
    readonly property bool coverOnly: root.tab === ""
    property bool videoMode: false
    property bool videoTheater: false
    property bool theaterDrawerOpen: false
    property bool videoFullscreen: false
    property real _preMuteVolume: 0.7
    readonly property bool hasVideo: Player.hasVideo === true
    readonly property bool showingVideo: root.visible && root.open && root.videoMode && root.hasVideo
    onShowingVideoChanged: {
        if (!showingVideo)
            videoFullscreen = false
    }
    onVideoTheaterChanged: {
        if (!videoTheater)
            theaterDrawerOpen = false
    }
    // Background build of the tabs after the player opens: the first click has no cold build
    property bool _tabsWarmed: false
    Timer {
        id: tabsWarmup
        interval: 400
        onTriggered: root._tabsWarmed = true
    }
    // narrow window: one column; lyrics/queue open in place of the player (sheetOpen) via the switch on top
    property bool compact: false
    property bool sheetOpen: false
    // The layout (one column / two) does not change instantly, but with an MD3 "cross-fade":
    // the old one fades out, the layout switches, the new one fades in with a slight scale up
    property bool layoutCompact: false
    Component.onCompleted: layoutCompact = compact
    onCompactChanged: {
        if (open && visible) {
            fadeThrough.restart()
        } else {
            fadeThrough.stop()
            layoutCompact = compact
            body.opacity = 1
            body.scale = 1
        }
    }
    SequentialAnimation {
        id: fadeThrough
        NumberAnimation { target: body; property: "opacity"; to: 0; duration: Theme.motion.effectsFast; easing.type: Easing.InCubic }
        ScriptAction { script: root.layoutCompact = root.compact }
        ParallelAnimation {
            NumberAnimation { target: body; property: "opacity"; to: 1; duration: Theme.motion.effectsDefault; easing.type: Easing.OutCubic }
            NumberAnimation { target: body; property: "scale"; from: 0.94; to: 1; duration: Theme.motion.spatialDefault; easing.type: Easing.BezierSpline; easing.bezierCurve: Theme.motion.emphasizedDecelerate }
        }
    }
    property real reveal: open ? 1 : 0
    readonly property bool animating: revealAnim.running
    readonly property Item coverItem: bigCover

    readonly property var _windowShapes: ["softSquare", "softSquare", "softSquare", "softSquare", "softSquare", "softSquare", "softSquare", "softSquare"]
    readonly property real _split: 0.45
    // reduced motion: without the growing shape — the screen is full size at once and fades in
    readonly property real _g: Theme.reducedMotion ? (reveal > 0 ? 1 : 0) : reveal
    readonly property real _a: Math.min(1, _g / _split)
    readonly property real _b: Math.max(0, (_g - _split) / (1 - _split))

    function _inOut(x) {
        return x < 0.5 ? 4 * x * x * x : 1 - Math.pow(-2 * x + 2, 3) / 2
    }

    function show(from) {
        if (from)
            origin = from
        if (!open) {
            blob.jumpTo(_windowShapes[Math.floor(Math.random() * _windowShapes.length)])
            tab = "queue"
        }
        open = true
        sheetOpen = false
        forceActiveFocus()
        if (!root._tabsWarmed)
            tabsWarmup.restart()
    }
    function hide() {
        videoFullscreen = false
        videoTheater = false
        theaterDrawerOpen = false
        open = false
    }

    visible: reveal > 0
    opacity: Theme.reducedMotion ? reveal : 1
    focus: open
    Keys.onEscapePressed: videoFullscreen ? videoFullscreen = false : theaterDrawerOpen ? theaterDrawerOpen = false : videoTheater ? videoTheater = false : compact && sheetOpen ? sheetOpen = false : hide()
    Keys.onPressed: e => {
        if (!root.open || !Player.hasTrack)
            return
        const noMod = (e.modifiers & (Qt.ControlModifier | Qt.AltModifier | Qt.MetaModifier)) === 0
        const shiftOnly = (e.modifiers & Qt.ShiftModifier) !== 0 && noMod
        if (noMod && !(e.modifiers & Qt.ShiftModifier)) {
            if (e.key === Qt.Key_T) {
                root.videoFullscreen = false
                root.videoTheater = !root.videoTheater
                e.accepted = true
            } else if (e.key === Qt.Key_F && root.showingVideo) {
                root.videoFullscreen = !root.videoFullscreen
                e.accepted = true
            } else if (e.key === Qt.Key_K || e.key === Qt.Key_Space) {
                Player.togglePlay()
                e.accepted = true
            } else if (e.key === Qt.Key_J) {
                Player.seekRelative(-10000)
                e.accepted = true
            } else if (e.key === Qt.Key_L) {
                Player.seekRelative(10000)
                e.accepted = true
            } else if (e.key === Qt.Key_Left) {
                Player.seekRelative(-5000)
                e.accepted = true
            } else if (e.key === Qt.Key_Right) {
                Player.seekRelative(5000)
                e.accepted = true
            } else if (e.key === Qt.Key_M) {
                if (Player.volume > 0) {
                    root._preMuteVolume = Player.volume
                    Player.volume = 0
                } else {
                    Player.volume = root._preMuteVolume > 0 ? root._preMuteVolume : 0.7
                }
                e.accepted = true
            } else if (e.key === Qt.Key_Up) {
                Player.volume = Math.min(1, Player.volume + 0.05)
                e.accepted = true
            } else if (e.key === Qt.Key_Down) {
                Player.volume = Math.max(0, Player.volume - 0.05)
                e.accepted = true
            } else if (e.key === Qt.Key_S && !Player.isEpisode && Player.source !== "radio") {
                Player.shuffle = !Player.shuffle
                e.accepted = true
            } else if (e.key === Qt.Key_R && !Player.isEpisode) {
                Player.cycleRepeat()
                e.accepted = true
            } else if (e.key >= Qt.Key_0 && e.key <= Qt.Key_9) {
                Player.seek((e.key - Qt.Key_0) / 10.0)
                e.accepted = true
            }
        } else if (shiftOnly) {
            if (e.key === Qt.Key_N) {
                Player.next()
                e.accepted = true
            } else if (e.key === Qt.Key_P) {
                Player.previous()
                e.accepted = true
            }
        }
    }

    Behavior on reveal {
        NumberAnimation {
            id: revealAnim
            // software rendering — immediately: the opening frames (two layers and a full-screen mask) are drawn by the CPU
            duration: Theme.lowPower ? 0 : Theme.reducedMotion ? Theme.motion.effectsDefault : root.open ? 820 : 620
            easing.type: Easing.Linear     // each phase has its own curve, see blob
            // onFinished does not arrive here (the animation inside Behavior does not send the signal).
            // Linear ends exactly on to — no snap needed.
        }
    }

    function _time(ms) {
        const s = Math.max(0, Math.round(ms / 1000))
        return Math.floor(s / 60) + ":" + String(s % 60).padStart(2, "0")
    }

    // Opening mask: the "window" shape
    Item {
        id: revealMask
        anchors.fill: parent
        visible: false
        layer.enabled: root.animating || root.reveal < 1
        MorphShape {
            id: blob
            readonly property real e1: root._inOut(root._a)
            readonly property real e2: root._inOut(root._b)
            readonly property real small: 36
            readonly property real medium: 0.42 * Math.min(root.width, root.height)
            // In the concave parts the shape is already inside the described circle — we take a margin so the window corners fall inside it
            readonly property real full: 2 * 1.6 * Math.hypot(root.width / 2, root.height / 2)
            readonly property real d: root._b > 0 ? medium + (full - medium) * e2 : small + (medium - small) * e1
            readonly property real cx: root.origin.x + (root.width / 2 - root.origin.x) * e1
            readonly property real cy: root.origin.y + (root.height / 2 - root.origin.y) * e1
            x: cx - d / 2
            y: cy - d / 2
            width: d
            height: d
            rotation: 240 * e1 + 50 * e2
            color: "white"
            tinted: false
        }
    }

    // Content (it fades out at the very end of collapsing — no "stub" inside the tiny shape)
    Item {
        id: content
        anchors.fill: parent
        opacity: Math.min(1, root.reveal / 0.12)
        layer.enabled: root.reveal < 1
        layer.effect: MultiEffect {
            maskEnabled: true
            maskSource: revealMask
            maskThresholdMin: 0.5
            maskSpreadAtMin: 1.0
        }

        // Background: blurred cover + a theme-colored veil
        Rectangle { anchors.fill: parent; color: Theme.surface }
        // Mode, blur strength and "floating" — from settings (see CoverBackdrop); on a track change the background
        // changes together with the theme colors — under the same curtain (see TrackBackdrop)
        TrackBackdrop {
            anchors.fill: parent
            // full screen — a large cover (CoverBackdrop does not substitute the size in the URL)
            source: Player.coverLarge !== "" ? Player.coverLarge : Player.cover
            mode: Settings.backdropMode
            blur: Settings.nowPlayingBlur
            flow: Settings.nowPlayingDrift
            followTheme: Settings.accentFromCover
            running: root.visible && Player.playing && !(root.showingVideo && videoStage.ready)
        }
        // Blurred live video background when Video mode is active and playing frames
        Item {
            id: videoBackdrop
            anchors.fill: parent
            clip: true
            readonly property bool active: root.showingVideo && videoStage.ready && !Theme.lowPower
            readonly property real coverW: Math.max(width, height * 16 / 9) * 1.12
            readonly property real coverH: coverW * 9 / 16
            opacity: active ? 1 : 0
            visible: opacity > 0.001
            Behavior on opacity { NumberAnimation { duration: Theme.motion.effectsDefault } }
            ShaderEffectSource {
                id: videoBgSource
                anchors.centerIn: parent
                width: videoBackdrop.coverW
                height: videoBackdrop.coverH
                sourceItem: videoBackdrop.active ? videoStage.videoItem : null
                live: videoBackdrop.active
                hideSource: false
                smooth: true
                visible: false
            }
            MultiEffect {
                anchors.centerIn: parent
                width: videoBackdrop.coverW
                height: videoBackdrop.coverH
                source: videoBgSource
                blurEnabled: true
                blur: 1.0
                blurMax: 64
                autoPaddingEnabled: false
            }
        }
        Rectangle {
            anchors.fill: parent
            color: Theme.surface
            opacity: Theme.dark ? 0.62 : 0.55
        }

        // Blocks clicks, taps, hovers, and wheel events from reaching the app under Now Playing
        MouseArea {
            anchors.fill: parent
            acceptedButtons: Qt.AllButtons
            hoverEnabled: true
            preventStealing: true
            onWheel: wheel => wheel.accepted = true
        }
        TapHandler {
            acceptedButtons: Qt.AllButtons
            gesturePolicy: TapHandler.ReleaseWithinBounds
            grabPermissions: PointerHandler.CanTakeOverFromAnything
        }
        HoverHandler {
            blocking: true
        }

        // Top bar: collapse + the queue/lyrics switch (above the right column)
        RowLayout {
            id: topRow
            z: 35
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.margins: 16
            spacing: 12
            IconButton { icon: "keyboard_arrow_down"; style: "tonal"; onClicked: root.hide() }
            Item { Layout.fillWidth: true }
            DeviceButton { iconOnly: root.layoutCompact; usePanel: false }   // the right panel is under this screen
            ButtonGroup {
                visible: root.layoutCompact
                model: [{ text: I18n.t("Up next"), icon: "queue_music" }, { text: I18n.t("Lyrics"), icon: "title" }]
                size: "xs"
                autoSelect: false
                currentIndex: !root.sheetOpen ? -1 : root.tab === "queue" ? 0 : root.tab === "lyrics" ? 1 : -1
                onActivated: i => {
                    const next = i === 0 ? "queue" : "lyrics"
                    if (root.sheetOpen && root.tab === next) {
                        root.sheetOpen = false
                    } else {
                        root.tab = next
                        root.sheetOpen = true
                    }
                }
            }
            // the player covers the whole window — the window buttons and dragging by the panel's empty space have their own here
            WindowButtons {
                id: windowButtons
                Layout.alignment: Qt.AlignVCenter
                Layout.leftMargin: 4
                window: root.Window.window
            }

            DragHandler {
                property bool manual: false
                target: null
                grabPermissions: PointerHandler.TakeOverForbidden
                onActiveChanged: if (active) manual = !root.Window.window.startSystemMove()
                onCentroidChanged: if (active && manual && root.Window.window.visibility === Window.Windowed) {
                    root.Window.window.x += centroid.scenePosition.x - centroid.scenePressPosition.x
                    root.Window.window.y += centroid.scenePosition.y - centroid.scenePressPosition.y
                }
            }
            TapHandler {
                acceptedButtons: Qt.LeftButton
                onDoubleTapped: windowButtons.toggleMaximized()
            }
        }

        Item {
            id: body
            anchors.top: topRow.bottom
            anchors.bottom: parent.bottom
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.margins: root.layoutCompact ? 16 : 32
            anchors.topMargin: 8
            opacity: root.videoTheater || root.videoFullscreen ? 0 : 1
            visible: opacity > 0.001
            enabled: !root.videoTheater && !root.videoFullscreen
            Behavior on opacity { NumberAnimation { duration: Theme.motion.effectsFast } }

            // ---- Player column (on the left, inset from the edge): cover and controls ----
            ColumnLayout {
                id: left
                visible: !root.layoutCompact || !root.sheetOpen
                anchors.top: parent.top
                anchors.bottom: parent.bottom
                // x/width are interpolated by blend (0 — normal, 1 — center): window resizing is instant,
                // the transition is smooth. The right panel takes the remainder and fades as it is pushed out.
                property real _blend: root.coverOnly && !root.layoutCompact ? 1 : 0
                Behavior on _blend { NumberAnimation { duration: Theme.motion.spatialDefault; easing.type: Easing.BezierSpline; easing.bezierCurve: Theme.motion.emphasizedDecelerate } }
                readonly property real _normalW: Math.min(460, root.width * 0.42)
                readonly property real _normalX: Math.max(16, root.width * 0.06)
                readonly property real _coverW: Math.min(640, root.width * 0.55)
                readonly property real _coverX: (body.width - _coverW) / 2
                x: root.layoutCompact ? 0 : _normalX + (_coverX - _normalX) * _blend
                width: root.layoutCompact ? body.width : _normalW + (_coverW - _normalW) * _blend
                spacing: 12
                // the column width comes from the window size, not from the already laid-out column: otherwise the cover and labels
                // change the width they themselves depend on (recursive rearrange)
                readonly property real colWidth: left.width

                Item { Layout.fillHeight: true }

                // "Breathing" in time: the player's volume level (requested by Main.qml via root.wantsLevels); the fraction above
                // the sliding mean is the beat
                property real avgLevel: 0
                property real beat: 0
                Behavior on beat { NumberAnimation { duration: 110; easing.type: Easing.OutQuad } }
                Connections {
                    target: Player
                    function onLevelChanged() {
                        left.avgLevel += (Player.level - left.avgLevel) * 0.06
                        const b = Math.max(0, Math.min(1, (Player.level - left.avgLevel) * 4))
                        // only meaningful shifts are written: every Behavior start redraws the whole window,
                        // and level events arrive 30–60 times a second
                        if (Math.abs(b - left.beat) > 0.04)
                            left.beat = b
                    }
                }
                Connections {
                    target: Player
                    function onStateChanged() { if (!Player.playing) left.beat = 0 }
                }

                ButtonGroup {
                    id: mediaModeSwitch
                    visible: root.hasVideo
                    Layout.alignment: Qt.AlignHCenter
                    Layout.bottomMargin: 4
                    size: "xs"
                    model: [
                        { text: I18n.t("Song"), icon: "music_note" },
                        { text: I18n.t("Video"), icon: "play_arrow" }
                    ]
                    currentIndex: root.videoMode ? 1 : 0
                    onActivated: i => root.videoMode = (i === 1)
                }

                Item {
                    id: stage
                    property real _max: root.coverOnly ? 520 : 440
                    Behavior on _max { NumberAnimation { duration: Theme.motion.spatialDefault; easing.type: Easing.BezierSpline; easing.bezierCurve: Theme.motion.emphasizedDecelerate } }
                    readonly property real modeOffset: mediaModeSwitch.visible ? mediaModeSwitch.implicitHeight + 16 : 0
                    readonly property real maxH: root.layoutCompact
                        ? Math.max(96, Math.min(body.height - 316 - npBanner.implicitHeight - modeOffset, 360))
                        : Math.max(160, Math.min(body.height - 360 - npBanner.implicitHeight - modeOffset, _max))
                    readonly property real squareS: Math.min(left.colWidth, maxH)
                    readonly property real videoW: Math.min(left.colWidth, maxH * 16 / 9)
                    readonly property real videoH: Math.round(videoW * 9 / 16)
                    Layout.alignment: Qt.AlignHCenter
                    Layout.preferredWidth: root.showingVideo ? videoW : squareS
                    Layout.preferredHeight: root.showingVideo ? videoH : squareS
                    Layout.bottomMargin: root.layoutCompact ? 12 : 20

                    NowPlayingCover {
                        id: bigCover
                        anchors.centerIn: parent
                        width: root.showingVideo ? Math.min(parent.width, parent.height) : parent.width
                        height: width
                        opacity: root.showingVideo && videoStage.ready ? 0 : 1
                        Behavior on opacity { NumberAnimation { duration: Theme.motion.effectsDefault } }
                        source: Player.coverLarge !== "" ? Player.coverLarge : Player.cover
                        restShape: "softSquare"
                        direction: Player.direction
                        pulse: Settings.coverPulse && Player.isLocal === true && !root.showingVideo ? left.beat : 0
                        spinning: Settings.coverSpin && Player.playing && root.open && Player.isLocal === true && !root.showingVideo
                        DeviceBadge {
                            anchors.right: parent.right
                            anchors.bottom: parent.bottom
                            anchors.margins: parent.width * 0.06
                            size: 34
                            ringColor: Theme.surface
                        }
                        DjBadge {
                            anchors.left: parent.left
                            anchors.top: parent.top
                            anchors.margins: parent.width * 0.06
                        }
                    }

                    NowPlayingVideo {
                        id: videoStage
                        anchors.fill: parent
                        active: root.showingVideo
                        radius: Theme.shape.extraLarge
                        visible: root.showingVideo
                        opacity: ready ? 1 : 0
                        Behavior on opacity { NumberAnimation { duration: Theme.motion.effectsDefault } }
                    }

                    HoverHandler { id: stageHover }

                    Row {
                        id: videoControls
                        readonly property bool shown: root.visible && root.open && !root.videoFullscreen && !root.videoTheater && stageHover.hovered && (root.showingVideo ? videoStage.ready : Player.hasTrack)
                        anchors.right: parent.right
                        anchors.bottom: parent.bottom
                        anchors.margins: 10
                        z: 2
                        spacing: 6
                        opacity: shown ? 0.94 : 0
                        scale: shown ? 1 : 0.92
                        visible: opacity > 0.01
                        Behavior on opacity { NumberAnimation { duration: Theme.motion.effectsFast } }
                        Behavior on scale { NumberAnimation { duration: Theme.motion.spatialFast; easing.type: Easing.OutBack } }
                        transform: Translate {
                            y: videoControls.shown ? 0 : 4
                            Behavior on y { NumberAnimation { duration: Theme.motion.spatialFast; easing.type: Easing.OutBack } }
                        }

                        IconButton {
                            id: stageQualityBtn
                            visible: root.showingVideo && (Player.videoQualities ?? []).length > 0
                            icon: "tune"
                            style: "tonal"
                            size: "s"
                            onClicked: root._openQualityMenu(stageQualityBtn)
                        }
                        IconButton {
                            icon: ""
                            style: "tonal"
                            size: "s"
                            onClicked: root.videoTheater = true
                            Rectangle {
                                anchors.centerIn: parent
                                width: 18
                                height: 12
                                radius: 2
                                color: "transparent"
                                border.width: 1.8
                                border.color: Theme.fgSecondaryContainer
                            }
                        }
                        IconButton {
                            visible: root.showingVideo
                            icon: "open_in_full"
                            style: "tonal"
                            size: "s"
                            onClicked: root.videoFullscreen = true
                        }
                    }
                }

                // On a track change the labels fade in again, slightly from below
                property real infoIn: 1
                Connections {
                    target: Player
                    function onTrackChanged() {
                        if (root.visible && left._lastId !== Player.trackId) {
                            left.infoIn = 0
                            infoAnim.restart()
                        }
                        left._lastId = Player.trackId
                    }
                }
                property string _lastId: ""
                TapHandler {
                    enabled: Player.hasTrack
                    acceptedButtons: Qt.RightButton
                    onTapped: (point) => {
                        const p = left.mapToItem(null, point.position.x, point.position.y)
                        Catalog.requestTrackMenu(Player.track, p.x, p.y)
                    }
                }
                NumberAnimation {
                    id: infoAnim
                    target: left
                    property: "infoIn"
                    to: 1
                    duration: Theme.motion.spatialSlow
                    easing.type: Easing.BezierSpline
                    easing.bezierCurve: Theme.motion.emphasizedDecelerate
                }

                Label {
                    Layout.fillWidth: true
                    horizontalAlignment: Text.AlignHCenter
                    text: Player.title
                    type: root.layoutCompact ? "headlineSmall" : "headlineMedium"
                    weight: 700
                    opacity: left.infoIn
                    transform: Translate { y: (1 - left.infoIn) * 14 }
                }
                ArtistLinks {
                    Layout.alignment: Qt.AlignHCenter
                    Layout.preferredWidth: Math.min(naturalWidth, left.colWidth)
                    Layout.maximumWidth: left.colWidth
                    Layout.topMargin: -6
                    centered: true
                    visible: Player.isEpisode !== true
                    refs: Player.track ? (Player.track.artistRefs ?? []) : []
                    text: Player.artist
                    opacity: Math.max(0, left.infoIn * 1.3 - 0.3)    // a bit later than the title
                    transform: Translate { y: (1 - left.infoIn) * 18 }
                    type: "titleMedium"
                    color: Theme.fgSurfaceVariant
                }
                LinkLabel {
                    Layout.alignment: Qt.AlignHCenter
                    Layout.maximumWidth: left.colWidth
                    Layout.topMargin: -6
                    horizontalAlignment: Text.AlignHCenter
                    visible: Player.isEpisode === true
                    // for a podcast episode, under the title — the podcast: a link to its page
                    linkEnabled: (Player.track.showId ?? "") !== ""
                    onClicked: Catalog.openShow(Player.track.showId ?? "")
                    opacity: Math.max(0, left.infoIn * 1.3 - 0.3)
                    transform: Translate { y: (1 - left.infoIn) * 18 }
                    text: Player.artist
                    type: "titleMedium"
                    color: Theme.fgSurfaceVariant
                }
                LinkLabel {
                    Layout.alignment: Qt.AlignHCenter
                    Layout.maximumWidth: left.colWidth
                    Layout.topMargin: -6
                    horizontalAlignment: Text.AlignHCenter
                    // a podcast episode and a track without an album have no link
                    linkEnabled: (Player.track.albumId ?? "") !== ""
                    onClicked: Catalog.openAlbum(Player.track.albumId ?? "")
                    opacity: Math.max(0, left.infoIn * 1.3 - 0.3)    // a bit later than the title
                    transform: Translate { y: (1 - left.infoIn) * 18 }
                    text: Player.album + (Player.codec !== "" && Player.isLocal === true ? "  ·  " + Player.codec : "")
                    type: "bodySmall"
                    color: Theme.fgSurfaceVariant
                }

                // Progress
                readonly property alias progress: playerProgress.value
                PlayerProgress { id: playerProgress; active: bigSeek.visible && !bigSeek.dragging }
                RowLayout {
                    Layout.fillWidth: true
                    Layout.topMargin: 8
                    spacing: 12
                    Label {
                        text: root._time(bigSeek.dragging ? bigSeek.dragValue * Player.durationMs : Player.positionMs)
                        type: "labelMedium"
                        color: Theme.fgSurfaceVariant
                    }
                    WavyProgress {
                        id: bigSeek
                        Layout.fillWidth: true
                        thickness: 6
                        amplitude: 4
                        wavelength: 48
                        value: left.progress
                        wavy: Player.playing
                        interactive: true
                        onCommitted: v => Player.seek(v)
                    }
                    Label {
                        text: "−" + root._time(Player.durationMs - Player.positionMs)
                        type: "labelMedium"
                        color: Theme.fgSurfaceVariant
                    }
                }

                // Buttons
                RowLayout {
                    Layout.alignment: Qt.AlignHCenter
                    Layout.topMargin: 4
                    spacing: 12
                    IconButton {
                        icon: Player.isEpisode ? "replay_10" : "shuffle"; size: "m"
                        checkable: !Player.isEpisode; autoToggle: false; checked: !Player.isEpisode && Player.shuffle
                        enabled: Player.isEpisode || Player.source !== "radio"
                        style: checked ? "tonal" : "standard"
                        onClicked: {
                            if (Player.isEpisode)
                                Player.seekRelative(-10000)
                            else
                                Player.shuffle = !Player.shuffle
                        }
                    }
                    IconButton { icon: "skip_previous"; size: "m"; iconColor: Theme.fgSurface; onClicked: Player.previous() }
                    PlayButton {
                        size: root.layoutCompact ? 72 : 96
                        playing: Player.playing
                        loading: Player.buffering
                        spin: Player.isLocal === true
                        containerColor: Theme.primaryContainer
                        iconColor: Theme.fgPrimaryContainer
                        onClicked: Player.togglePlay()
                    }
                    IconButton { icon: "skip_next"; size: "m"; iconColor: Theme.fgSurface; onClicked: Player.next() }
                    IconButton {
                        icon: Player.isEpisode ? "forward_30" : Player.repeat === "one" ? "repeat_one" : "repeat"; size: "m"
                        checkable: !Player.isEpisode; autoToggle: false; checked: !Player.isEpisode && Player.repeat !== "off"
                        style: checked ? "tonal" : "standard"
                        onClicked: Player.isEpisode ? Player.seekRelative(30000) : Player.cycleRepeat()
                    }
                }

                // Do not recommend (radio) · device · volume · like, or a bookmark for an episode
                RowLayout {
                    id: volumeRow
                    // volume of the playing device; on some devices it can only be changed on the device itself
                    readonly property bool locked: Player.remote === true && Player.canSetVolume === false
                    Layout.alignment: Qt.AlignHCenter
                    Layout.topMargin: 4
                    spacing: 12
                    IconButton {
                        visible: Player.source === "radio" && !Player.isEpisode
                        icon: "thumb_down"
                        enabled: Player.hasTrack
                        onClicked: Library.dislike(Player.track)
                    }
                    DeviceBadge.Info { id: npDevice; type: (Player.device ?? {}).type ?? "" }
                    Icon {
                        visible: Player.remote === true
                        Layout.leftMargin: 8
                        name: npDevice.icon
                        size: 22
                        fill: 1
                        color: Theme.primary
                    }
                    Icon {
                        Layout.leftMargin: Player.remote === true ? 0 : 8
                        name: volumeRow.locked ? "lock" : Player.volume > 0.5 ? "volume_up" : Player.volume > 0 ? "volume_down" : "volume_off"
                        size: 22
                    }
                    Slider {
                        Layout.preferredWidth: root.layoutCompact ? Math.min(220, left.colWidth - 260) : 220
                        value: Player.volume
                        trackHeight: 14
                        handleHeight: 36
                        enabled: !volumeRow.locked
                        opacity: enabled ? 1 : Theme.stateLayer.disabledContent
                        onMoved: v => Player.volume = v
                    }
                    LikeButton { visible: !Player.isEpisode; Layout.leftMargin: 8; track: Player.track }
                    IconButton {
                        visible: Player.isEpisode
                        Layout.leftMargin: 8
                        icon: "bookmark"
                        checkable: true
                        autoToggle: false
                        checked: Library.savedRevision >= 0 && Player.uri !== "" && Library.isSaved(Player.uri)
                        enabled: Player.uri !== ""
                        onClicked: Library.toggleSaved(Player.uri)
                    }
                    IconButton {
                        id: bigMore
                        icon: "more_horiz"
                        iconSize: 30
                        iconWeight: 700
                        enabled: Player.hasTrack
                        onClicked: {
                            const p = bigMore.mapToItem(null, 0, 0)
                            Catalog.requestTrackMenuAt(Player.track, p.x, p.y, bigMore.width, bigMore.height)
                        }
                    }
                }
                Label {
                    visible: volumeRow.locked
                    Layout.alignment: Qt.AlignHCenter
                    Layout.topMargin: -4
                    text: I18n.t("Volume can only be changed on the device")
                    type: "bodySmall"
                    color: Theme.fgSurfaceVariant
                }

                // Remote: "Playing on … · Listen here", the device disappeared — "Continue here?"
                ConnectBanner {
                    id: npBanner
                    Layout.fillWidth: true
                    Layout.maximumWidth: 460
                    Layout.alignment: Qt.AlignHCenter
                    Layout.topMargin: 6
                }

                Item { Layout.fillHeight: true }
            }

            // ---- Queue / lyrics column (on the right) ----
            // Clean YouTube Music-style split pane: Up Next / Lyrics tab switcher above the content.
            ColumnLayout {
                // Center mode: the panel fades and shrinks, the space goes to the player column
                opacity: root.coverOnly ? 0 : 1
                Behavior on opacity { NumberAnimation { duration: Theme.motion.effectsDefault } }
                visible: opacity > 0.001 && (!root.layoutCompact || root.sheetOpen)
                enabled: !root.coverOnly
                anchors.top: parent.top
                anchors.bottom: parent.bottom
                // Geometry is the target one (not from the animated column): lyrics and queue, on returning
                // from the center, lay out immediately, only opacity is animated
                x: root.layoutCompact ? 0 : left._normalX + left._normalW + 48
                width: root.layoutCompact ? parent.width
                    : Math.max(0, parent.width - x - Math.max(16, root.width * 0.06))
                spacing: 12

                ButtonGroup {
                    visible: !root.layoutCompact
                    Layout.alignment: Qt.AlignHCenter
                    size: "s"
                    model: [
                        { text: I18n.t("Up next"), icon: "queue_music" },
                        { text: I18n.t("Lyrics"), icon: "title" }
                    ]
                    currentIndex: root.tab === "lyrics" ? 1 : 0
                    onActivated: i => root.tab = i === 0 ? "queue" : "lyrics"
                }

                Item {
                    Layout.fillWidth: true
                    Layout.fillHeight: true

                    component TabShift: NumberAnimation {
                        duration: Theme.motion.spatialDefault
                        easing.type: Easing.BezierSpline
                        easing.bezierCurve: Theme.motion.emphasizedDecelerate
                    }

                    Item {
                        id: queueTab
                        property real shown: root.tab === "queue" ? 1 : 0
                        Behavior on shown { TabShift {} }
                        anchors.fill: parent
                        visible: shown > 0.001
                        opacity: Math.pow(shown, 1.6)
                        transform: Translate { x: -(1 - queueTab.shown) * 80 }
                        // while sliding out the queue rows have nothing to recompute: we disable interactivity,
                        // so hover morphs and the StateLayer do not invalidate animation frames
                        enabled: root.tab === "queue" && shown > 0.99
                        // The queue is built asynchronously: a cold build on click caused a freeze
                        Loader {
                            anchors.fill: parent
                            asynchronous: true
                            active: queueTab.shown > 0.001 || root._tabsWarmed
                            sourceComponent: QueueView { anchors.fill: parent; compact: true }
                        }
                    }

                    // Lyrics are built asynchronously: a cold build on click caused a freeze
                    Item {
                        id: lyricsTab
                        property real shown: root.tab === "lyrics" ? 1 : 0
                        Behavior on shown { TabShift {} }
                        anchors.fill: parent
                        visible: shown > 0.001 && root.visible
                        opacity: Math.pow(shown, 1.6)
                        transform: Translate { x: (1 - lyricsTab.shown) * 80 }
                        enabled: root.tab === "lyrics" && shown > 0.99
                        Loader {
                            anchors.fill: parent
                            asynchronous: true
                            active: lyricsTab.shown > 0.001 || root._tabsWarmed
                            sourceComponent: LyricsView {
                                anchors.fill: parent
                                baseFontSize: Math.max(26, Math.min(40, root.width / 36))
                            }
                        }
                    }
                }
            }
        }
        // Theater mode overlay: large cinema stage (video or cover) + slide-up Queue/Lyrics drawer + compact bottom bar
        Item {
            id: theaterHost
            anchors.fill: parent
            z: 30
            opacity: root.videoTheater && !root.videoFullscreen ? 1 : 0
            visible: opacity > 0.001
            enabled: root.videoTheater && !root.videoFullscreen
            Behavior on opacity { NumberAnimation { duration: Theme.motion.effectsDefault } }

            Item {
                id: theaterVideoSlot
                anchors.top: parent.top
                anchors.topMargin: topRow.height + 24
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.bottom: theaterBar.top
                anchors.leftMargin: 24
                anchors.rightMargin: root.theaterDrawerOpen && !root.layoutCompact ? theaterDrawer.width + 44 : 24
                anchors.bottomMargin: 12
                Behavior on anchors.rightMargin { NumberAnimation { duration: Theme.motion.spatialDefault; easing.type: Easing.BezierSpline; easing.bezierCurve: Theme.motion.emphasized } }

                NowPlayingCover {
                    id: theaterCover
                    visible: !root.showingVideo
                    anchors.centerIn: parent
                    readonly property real s: Math.max(160, Math.min(parent.width, parent.height, 560))
                    width: s
                    height: s
                    source: Player.coverLarge !== "" ? Player.coverLarge : Player.cover
                    restShape: "softSquare"
                    direction: Player.direction
                    pulse: Settings.coverPulse && Player.isLocal === true ? left.beat : 0
                    spinning: Settings.coverSpin && Player.playing && root.open && Player.isLocal === true
                }
            }

            // Right-side supporting pane Queue / Lyrics drawer in Theater mode
            Rectangle {
                id: theaterDrawer
                anchors.top: parent.top
                anchors.topMargin: topRow.height + 24
                anchors.bottom: theaterBar.top
                anchors.bottomMargin: 14
                anchors.right: parent.right
                anchors.rightMargin: root.layoutCompact ? 16 : 24
                width: root.layoutCompact ? parent.width - 32 : Math.min(440, Math.max(340, parent.width * 0.34))
                radius: Theme.shape.extraLarge
                color: Theme.surfaceContainer
                z: 10
                clip: true
                opacity: root.theaterDrawerOpen ? 1 : 0
                visible: opacity > 0.001
                enabled: root.theaterDrawerOpen
                Behavior on opacity { NumberAnimation { duration: Theme.motion.effectsDefault } }
                transform: Translate {
                    y: root.theaterDrawerOpen ? 0 : 48
                    Behavior on y { NumberAnimation { duration: Theme.motion.spatialDefault; easing.type: Easing.BezierSpline; easing.bezierCurve: Theme.motion.emphasized } }
                }

                ColumnLayout {
                    anchors.fill: parent
                    anchors.margins: 16
                    spacing: 12

                    IconButton {
                        visible: Player.source === "radio" && !Player.isEpisode
                        icon: "thumb_down"
                        size: "s"
                        enabled: Player.hasTrack
                        onClicked: Library.dislike(Player.track)
                    }
                    IconButton {
                        icon: "favorite"
                        size: "s"
                        checkable: true; autoToggle: false
                        checked: Player.hasTrack && Library.likesRevision >= 0 && Library.isLiked(Player.trackId)
                        enabled: Player.hasTrack
                        style: checked ? "tonal" : "standard"
                        onClicked: Library.toggleLike(Player.track)
                    }
                    IconButton {
                        icon: "more_horiz"
                        size: "s"
                        enabled: Player.hasTrack
                        onClicked: {
                            const p = mapToItem(null, width / 2, 0)
                            Catalog.requestTrackMenu(Player.track, p.x, p.y)
                        }
                    }
                    IconButton {
                        visible: !root.layoutCompact
                        icon: Player.volume <= 0 ? "volume_off" : "volume_up"
                        size: "s"
                        onClicked: Player.toggleMute()
                    }
                    Slider {
                        visible: !root.layoutCompact
                        Layout.preferredWidth: 72
                        value: Player.volume
                        onMoved: v => Player.volume = v
                    }
                    ButtonGroup {
                        Layout.alignment: Qt.AlignHCenter
                        size: "s"
                        model: [
                            { text: I18n.t("Up next"), icon: "queue_music" },
                            { text: I18n.t("Lyrics"), icon: "title" }
                        ]
                        currentIndex: root.tab === "lyrics" ? 1 : 0
                        onActivated: i => root.tab = i === 0 ? "queue" : "lyrics"
                    }

                    Item {
                        Layout.fillWidth: true
                        Layout.fillHeight: true

                        Loader {
                            anchors.fill: parent
                            asynchronous: true
                            active: root.theaterDrawerOpen && root.tab !== "lyrics"
                            visible: root.tab !== "lyrics"
                            sourceComponent: QueueView { anchors.fill: parent; compact: true }
                        }
                        Loader {
                            anchors.fill: parent
                            asynchronous: true
                            active: root.theaterDrawerOpen && root.tab === "lyrics"
                            visible: root.tab === "lyrics"
                            sourceComponent: LyricsView {
                                anchors.fill: parent
                                baseFontSize: Math.max(22, Math.min(32, root.width / 42))
                            }
                        }
                    }
                }
            }

            Rectangle {
                id: theaterBar
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.bottom: parent.bottom
                anchors.margins: 16
                height: 72
                radius: height / 2
                color: Theme.surfaceContainerHighest
                z: 15
                transform: Translate {
                    y: root.videoTheater && !root.videoFullscreen ? 0 : 28
                    Behavior on y { NumberAnimation { duration: Theme.motion.spatialDefault; easing.type: Easing.OutBack } }
                }

                RowLayout {
                    anchors.fill: parent
                    anchors.leftMargin: 16
                    anchors.rightMargin: 16
                    spacing: 8

                    IconButton {
                        icon: Player.isEpisode ? "replay_10" : "shuffle"
                        size: "s"
                        checkable: !Player.isEpisode; autoToggle: false; checked: !Player.isEpisode && Player.shuffle
                        enabled: Player.isEpisode || Player.source !== "radio"
                        style: checked ? "tonal" : "standard"
                        onClicked: {
                            if (Player.isEpisode)
                                Player.seekRelative(-10000)
                            else
                                Player.shuffle = !Player.shuffle
                        }
                    }
                    IconButton { icon: "skip_previous"; iconColor: Theme.fgSurface; onClicked: Player.previous() }
                    PlayButton {
                        size: 48
                        playing: Player.playing
                        loading: Player.buffering
                        spin: Player.isLocal === true
                        onClicked: Player.togglePlay()
                    }
                    IconButton { icon: "skip_next"; iconColor: Theme.fgSurface; onClicked: Player.next() }
                    IconButton {
                        icon: Player.isEpisode ? "forward_30" : Player.repeat === "one" ? "repeat_one" : "repeat"
                        size: "s"
                        checkable: !Player.isEpisode; autoToggle: false; checked: !Player.isEpisode && Player.repeat !== "off"
                        style: checked ? "tonal" : "standard"
                        onClicked: Player.isEpisode ? Player.seekRelative(30000) : Player.cycleRepeat()
                    }

                    ColumnLayout {
                        Layout.fillWidth: true
                        Layout.leftMargin: 8
                        Layout.rightMargin: 8
                        spacing: 2

                        RowLayout {
                            Layout.fillWidth: true
                            spacing: 8
                            Label {
                                Layout.fillWidth: true
                                text: Player.title + (Player.artist !== "" ? " — " + Player.artist : "")
                                type: "titleSmall"
                            }
                            Label {
                                text: root._time(theaterSeek.dragging ? theaterSeek.dragValue * Player.durationMs : Player.positionMs)
                                      + " / " + root._time(Player.durationMs)
                                type: "labelSmall"
                                color: Theme.fgSurfaceVariant
                            }
                        }
                        WavyProgress {
                            id: theaterSeek
                            Layout.fillWidth: true
                            Layout.preferredHeight: 14
                            thickness: 3
                            amplitude: 2
                            wavelength: 28
                            value: left.progress
                            wavy: Player.playing
                            interactive: true
                            onCommitted: v => Player.seek(v)
                        }
                    }

                    IconButton {
                        visible: Player.source === "radio" && !Player.isEpisode
                        icon: "thumb_down"
                        size: "s"
                        enabled: Player.hasTrack
                        onClicked: Library.dislike(Player.track)
                    }
                    IconButton {
                        icon: "favorite"
                        size: "s"
                        checkable: true; autoToggle: false
                        checked: Player.hasTrack && Library.likesRevision >= 0 && Library.isLiked(Player.trackId)
                        enabled: Player.hasTrack
                        style: checked ? "tonal" : "standard"
                        onClicked: Library.toggleLike(Player.track)
                    }
                    IconButton {
                        icon: "more_horiz"
                        size: "s"
                        enabled: Player.hasTrack
                        onClicked: {
                            const p = mapToItem(null, width / 2, 0)
                            Catalog.requestTrackMenu(Player.track, p.x, p.y)
                        }
                    }
                    IconButton {
                        visible: !root.layoutCompact
                        icon: Player.volume <= 0 ? "volume_off" : "volume_up"
                        size: "s"
                        onClicked: Player.toggleMute()
                    }
                    Slider {
                        visible: !root.layoutCompact
                        Layout.preferredWidth: 72
                        value: Player.volume
                        onMoved: v => Player.volume = v
                    }
                    ButtonGroup {
                        visible: root.hasVideo
                        size: "xs"
                        model: [
                            { text: I18n.t("Song"), icon: "music_note" },
                            { text: I18n.t("Video"), icon: "play_arrow" }
                        ]
                        currentIndex: root.videoMode ? 1 : 0
                        onActivated: i => root.videoMode = (i === 1)
                    }
                    IconButton {
                        id: theaterQualityBtn
                        visible: root.showingVideo && (Player.videoQualities ?? []).length > 0
                        icon: "tune"
                        onClicked: root._openQualityMenu(theaterQualityBtn)
                    }
                    IconButton {
                        icon: ""
                        style: "tonal"
                        onClicked: root.videoTheater = false
                        Rectangle {
                            anchors.centerIn: parent
                            width: 18
                            height: 12
                            radius: 2
                            color: "transparent"
                            border.width: 1.8
                            border.color: Theme.fgSecondaryContainer
                        }
                    }
                    IconButton {
                        visible: root.showingVideo
                        icon: "open_in_full"
                        onClicked: root.videoFullscreen = true
                    }
                    IconButton {
                        icon: "keyboard_arrow_down"
                        rotation: root.theaterDrawerOpen ? 0 : 180
                        Behavior on rotation { NumberAnimation { duration: Theme.motion.spatialFast; easing.type: Easing.OutBack } }
                        style: root.theaterDrawerOpen ? "tonal" : "standard"
                        onClicked: root.theaterDrawerOpen = !root.theaterDrawerOpen
                    }
                }
            }
        }

        // Fullscreen video overlay (reparents videoStage in-place without interrupting playback)
        Item {
            id: fullscreenHost
            anchors.fill: parent
            z: 50
            visible: root.videoFullscreen

            Rectangle {
                anchors.fill: parent
                color: "#000000"
            }

            Item {
                id: fullscreenVideoSlot
                anchors.fill: parent
            }

            HoverHandler { id: fsHover }

            IconButton {
                anchors.top: parent.top
                anchors.right: parent.right
                anchors.margins: 20
                z: 2
                icon: "collapse_content"
                style: "tonal"
                size: "m"
                opacity: fsHover.hovered ? 0.92 : 0
                scale: fsHover.hovered ? 1 : 0.92
                visible: opacity > 0.01
                Behavior on opacity { NumberAnimation { duration: Theme.motion.effectsFast } }
                Behavior on scale { NumberAnimation { duration: Theme.motion.spatialFast; easing.type: Easing.OutBack } }
                transform: Translate {
                    y: fsHover.hovered ? 0 : -4
                    Behavior on y { NumberAnimation { duration: Theme.motion.spatialFast; easing.type: Easing.OutBack } }
                }
                onClicked: root.videoFullscreen = false
            }

            states: [
                State {
                    name: "fullscreen"
                    when: root.videoFullscreen
                    ParentChange {
                        target: videoStage
                        parent: fullscreenVideoSlot
                    }
                },
                State {
                    name: "theater"
                    when: root.videoTheater && !root.videoFullscreen
                    ParentChange {
                        target: videoStage
                        parent: theaterVideoSlot
                    }
                }
            ]
            transitions: Transition {
                ParentAnimation {
                    NumberAnimation {
                        properties: "x,y,width,height"
                        duration: Theme.motion.spatialDefault
                        easing.type: Easing.BezierSpline
                        easing.bezierCurve: Theme.motion.emphasized
                    }
                }
            }
        }

        Menu {
            id: qualityMenu
            anchors.fill: parent
            z: 80
            property var heights: []
            onPicked: i => {
                if (i >= 0 && i < heights.length)
                    Player.setVideoQuality(heights[i])
            }
        }
    }

    function _openQualityMenu(anchorBtn) {
        const quals = Player.videoQualities ?? []
        const cur = Player.videoQuality ?? 0
        const items = [{ text: I18n.t("Auto (720p)"), icon: cur === 0 ? "check" : "" }]
        const heights = [0]
        for (let i = 0; i < quals.length; i++) {
            const q = quals[i]
            items.push({ text: q.label ?? (q.height + "p"), icon: cur === q.height ? "check" : "" })
            heights.push(q.height)
        }
        qualityMenu.heights = heights
        const p = anchorBtn.mapToItem(content, 0, 0)
        qualityMenu.open(items, Qt.point(p.x, p.y))
    }
}
