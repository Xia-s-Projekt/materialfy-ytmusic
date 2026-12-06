import QtQuick
import QtQuick.Layouts
import Md3
import Materialfy.Core
import ".."

// Home: YouTube Music structure (mood/genre filter chips, 3-row Speed Dial, 4-row Quick Picks
// track grids with Play All, true 16:9 Music Videos / Live Stations, adaptive mixed shelves,
// circular Artists, Moods & Genres, and infinite-scroll continuations) in Materialfy's MD3 aesthetic.
Page {
    id: page

    title: I18n.t("Home")
    showHeader: false

    readonly property bool signedIn: Auth.state === "signedIn"
    readonly property bool compact: width < 760

    ListModel { id: shelfModel }
    property var _pendingShelves: []
    Timer {
        id: shelfAppendTimer
        interval: 16
        repeat: true
        onTriggered: {
            if (page._pendingShelves.length === 0) {
                stop()
                return
            }
            const next = page._pendingShelves.shift()
            const idx = shelfModel.count
            shelfModel.append({ key: next.key ?? "", kind: next.kind ?? "" })
            const loader = shelfRepeater.itemAt(idx)
            if (loader) {
                loader.fingerprint = page._shelfFingerprint(next)
                loader.shelfData = next
            }
            if (page._pendingShelves.length === 0)
                stop()
        }
    }
    function _itemKey(it) {
        if (!it)
            return ""
        return (it.id ?? it.trackId ?? it.uri ?? "") + "|" + (it.title ?? "") + "|" + (it.cover ?? "")
    }
    function _shelfFingerprint(s) {
        const items = s.items ?? []
        const len = items.length
        const first = len > 0 ? _itemKey(items[0]) : ""
        const last = len > 1 ? _itemKey(items[len - 1]) : ""
        return (s.key ?? "") + "|" + (s.kind ?? "") + "|" + (s.title ?? "") + "|" + (s.strapline ?? "") + "|" + (s.headerCover ?? "") + "|" + len + "|" + first + "|" + last
    }
    function _syncShelves() {
        const list = Home.shelves ?? []
        // Update shelfModel in-place / append-only so loadMore() never destroys existing
        // Repeater delegates or resets Flickable.contentY.
        let samePrefix = shelfModel.count <= list.length
        if (samePrefix) {
            for (let i = 0; i < shelfModel.count; ++i) {
                const row = shelfModel.get(i)
                if (row.key !== (list[i].key ?? "") || row.kind !== (list[i].kind ?? "")) {
                    samePrefix = false
                    break
                }
            }
        }
        if (samePrefix) {
            // Append above-the-fold shelves (0..2) immediately; stagger additional shelves
            // 1 per frame (16ms) to eliminate loadMore() frame-drop spikes.
            const immediateEnd = Math.min(list.length, Math.max(shelfModel.count, 2))
            for (let i = shelfModel.count; i < immediateEnd; ++i) {
                shelfModel.append({ key: list[i].key ?? "", kind: list[i].kind ?? "" })
            }
            for (let i = 0; i < immediateEnd; ++i) {
                const loader = shelfRepeater.itemAt(i)
                if (!loader)
                    continue
                const fp = _shelfFingerprint(list[i])
                if (loader.fingerprint !== fp) {
                    loader.fingerprint = fp
                    loader.shelfData = list[i]
                }
            }
            if (list.length > immediateEnd) {
                _pendingShelves = list.slice(immediateEnd)
                shelfAppendTimer.start()
            } else {
                _pendingShelves = []
                shelfAppendTimer.stop()
            }
        } else {
            _pendingShelves = []
            shelfAppendTimer.stop()
            const common = Math.min(shelfModel.count, list.length)
            for (let i = 0; i < common; ++i) {
                const k = list[i].key ?? ""
                const kd = list[i].kind ?? ""
                const row = shelfModel.get(i)
                if (row.key !== k)
                    shelfModel.setProperty(i, "key", k)
                if (row.kind !== kd)
                    shelfModel.setProperty(i, "kind", kd)
            }
            if (shelfModel.count > list.length) {
                shelfModel.remove(list.length, shelfModel.count - list.length)
            } else {
                const immediateEnd = Math.min(list.length, Math.max(shelfModel.count, 2))
                for (let i = shelfModel.count; i < immediateEnd; ++i) {
                    shelfModel.append({ key: list[i].key ?? "", kind: list[i].kind ?? "" })
                }
                if (list.length > immediateEnd) {
                    _pendingShelves = list.slice(immediateEnd)
                    shelfAppendTimer.start()
                }
            }
            const syncCount = shelfModel.count
            for (let i = 0; i < syncCount; ++i) {
                const loader = shelfRepeater.itemAt(i)
                if (!loader)
                    continue
                const fp = _shelfFingerprint(list[i])
                if (loader.fingerprint !== fp) {
                    loader.fingerprint = fp
                    loader.shelfData = list[i]
                }
            }
        }
    }
    Connections {
        target: Home
        function onShelvesChanged() { page._syncShelves() }
    }
    onSignedInChanged: _syncShelves()

    onVisibleChanged: if (visible) Home.refresh(false)
    Component.onCompleted: {
        _syncShelves()
        Home.refresh(false)
    }
    Connections {
        target: Auth
        function onSignedIn() { Home.refresh(false) }
    }

    // Infinite scroll: load next continuation page well before bottom
    Connections {
        target: page.flickable
        enabled: Home.hasMore && !Home.loadingMore && !Home.loading
        function onContentYChanged() {
            const f = page.flickable
            if (f.contentHeight > 0 && f.contentY + f.height >= f.contentHeight - 1000)
                Home.loadMore()
        }
    }

    function notify(text, actionText, onAction) {
        const w = page.Window.window
        if (w && typeof w.notify === "function")
            w.notify(text, actionText ?? "", onAction ?? null)
    }
    function scrollToTop() { flickable.contentY = 0 }

    // ---- Entry actions: open / play / menu ----
    function openEntry(e) {
        const k = e.kind ?? ""
        if (k === "track" || k === "video") {
            Player.rememberTrack(e)
            Player.playUris([e.uri ?? ("ytmusic:track:" + (e.id ?? e.trackId ?? ""))], 0)
        } else if (k === "dj") {
            playEntry(e)
        } else if (k === "liked") {
            router.push("liked")
        } else if (k === "playlist") {
            router.push("playlist", { playlistId: e.id ?? e.playlistId ?? "", playlistTitle: e.title ?? "", cover: e.cover ?? "" })
        } else if (k === "album") {
            router.push("album", { albumId: e.id ?? e.albumId ?? "", cover: e.cover ?? "" })
        } else if (k === "artist") {
            router.push("artist", { artistId: e.id ?? e.artistId ?? "", cover: e.cover ?? "" })
        } else if (k === "show") {
            router.push("show", { showId: e.id ?? e.showId ?? "", cover: e.cover ?? "" })
        } else if (k === "episode") {
            router.push("episode", { episodeId: e.id ?? e.episodeId ?? "" })
        } else if (k === "radio") {
            router.push("radio", { seed: (e.id ?? "") !== "" ? e.id : (e.uri ?? "") })
        } else if (k === "mood") {
            const bid = e.browseId ?? ""
            const params = e.params ?? ""
            if (bid !== "")
                Home.selectChip(bid + ":" + params)
        } else if (e.uri) {
            Catalog.openUri(e.uri)
        }
    }
    function playShelfTracks(items, startIndex) {
        const uris = []
        let targetIdx = 0
        for (let i = 0; i < items.length; ++i) {
            const it = items[i]
            const u = it.uri ?? (it.id || it.trackId ? "ytmusic:track:" + (it.id ?? it.trackId) : "")
            if (u === "")
                continue
            if (i === startIndex)
                targetIdx = uris.length
            Player.rememberTrack(it)
            uris.push(u)
        }
        if (uris.length > 0)
            Player.playUris(uris, targetIdx)
    }
    function isCurrent(e) {
        const k = e.kind ?? ""
        if (k === "track" || k === "video")
            return Player.hasTrack && (e.id ?? e.trackId ?? "") !== "" && Player.trackId === (e.id ?? e.trackId ?? "")
        return Player.hasTrack && (k === "liked" ? Player.source === "liked"
                                   : (e.uri ?? "") !== "" && Player.contextUri === e.uri)
    }
    function playEntry(e, toggle) {
        const k = e.kind ?? ""
        if (isCurrent(e)) {
            if (toggle !== false || !Player.playing)
                Player.togglePlay()
            return
        }
        if (k === "track" || k === "video") {
            Player.rememberTrack(e)
            Player.playUris([e.uri ?? ("ytmusic:track:" + (e.id ?? e.trackId ?? ""))], 0)
        } else if (k === "liked") {
            if (Library.liked && Library.liked.count > 0)
                Player.playFrom(Library.liked, 0)
            else if (e.uri)
                Player.playContext(e.uri, "")
        } else if (k === "radio") {
            Radio.playStation(e.uri, e.title ?? "")
        } else if (e.uri) {
            Player.playContext(e.uri, "")
        }
    }
    function isPlaying(e) {
        return Player.playing && isCurrent(e)
    }
    property var _menuEntry: null
    function showMenu(e, point) {
        _menuEntry = e
        const k = e.kind ?? ""
        if (k === "track" || k === "video") {
            Catalog.requestTrackMenu(e, point.x, point.y)
            return
        }
        const items = [{ id: "play", text: I18n.t("Play"), icon: "play_arrow" }]
        if (k !== "radio" && k !== "artist" && k !== "dj")
            items.push({ id: "shuffle", text: I18n.t("Shuffle play"), icon: "shuffle", enabled: k === "liked" || !!Player.shuffleContext })
        if (k === "playlist" || k === "album" || k === "artist")
            items.push({ id: "radio", text: ({ playlist: I18n.t("Playlist radio"), album: I18n.t("Album radio"), artist: I18n.t("Artist radio") })[k], icon: "radio",
                         enabled: !Radio.locked })
        if (k !== "liked" && k !== "radio" && k !== "dj" && (e.uri ?? "") !== "") {
            const pinned = Library.pinsRevision >= 0 && Library.isPinned(e.uri)
            items.push({ separator: true }, { id: "pin", text: pinned ? I18n.t("Unpin") : I18n.t("Pin in library"), icon: "push_pin", hint: I18n.t("local") },
                       { id: "link", text: I18n.t("Copy link"), icon: "content_copy" })
        }
        tileMenu.open(items, tileMenu.mapFromItem(null, point.x, point.y))
    }
    function _menuAction(id) {
        const e = _menuEntry
        if (!e)
            return
        if (id === "play")
            playEntry(e, false)
        else if (id === "shuffle")
            e.kind === "liked" ? Player.shuffleFrom(Library.liked) : Player.shuffleContext(e.uri)
        else if (id === "radio") {
            Radio.playStation(e.uri, e.title ?? "")
            notify(I18n.t("“{0}” radio", e.title ?? ""))
        } else if (id === "pin") {
            const was = Library.isPinned(e.uri)
            Library.togglePin(e.uri)
            notify(was ? I18n.t("Unpinned") : I18n.t("Pinned — in this app only"))
        } else if (id === "link") {
            Catalog.copyLink(Catalog.uriUrl(e.uri))
            notify(I18n.t("Link copied"))
        }
    }

    // ---- "Radio" scene (optional, controlled by Settings.homeRadioHidden) ----
    RadioOrbit {
        id: orbit
        visible: Settings.homeRadioHidden !== true
        Layout.fillWidth: true
        Layout.topMargin: 8
        Layout.preferredHeight: implicitHeight
        compact: page.compact
        signedIn: page.signedIn
        premium: Auth.premium
        groups: page.signedIn ? Radio.seeds : []
        selected: Radio.selected
        locked: page.signedIn && Radio.locked
        loading: Radio.loading
        playing: Radio.active && Player.playing
        errorText: Radio.errorText
        onPicked: uri => Radio.select(uri)
        onAddRequested: item => finder.open(item)
        onPlayClicked: Radio.play()
        onOpenList: page.router.push("radio", { seed: Radio.selected })
        onSaveRequested: {
            Radio.save()
            page.notify(I18n.t("Saving station as a playlist…"))
        }
        onRefreshRequested: Radio.refresh()
        onConnectRequested: page.router.reset(Auth.premium ? "playback" : "account")
        onMoreRequested: page.router.reset("settings", { section: "playback" })
        onLoginRequested: page.router.reset("account")
    }

    // ---- YouTube Music Mood / Genre Filter Chips ----
    ListView {
        id: chipBar
        visible: (Home.chips ?? []).length > 0
        Layout.fillWidth: true
        Layout.leftMargin: -32
        Layout.rightMargin: -32
        Layout.topMargin: 6
        Layout.bottomMargin: 4
        Layout.preferredHeight: 36
        leftMargin: 32
        rightMargin: 32
        orientation: ListView.Horizontal
        spacing: 8
        clip: true
        boundsBehavior: Flickable.StopAtBounds
        model: Home.chips ?? []
        WheelHandler {
            onWheel: event => {
                const d = event.angleDelta.x !== 0 ? event.angleDelta.x : event.angleDelta.y
                if (d !== 0 && chipBar.contentWidth > chipBar.width) {
                    chipBar.contentX = Math.max(chipBar.originX - chipBar.leftMargin,
                        Math.min(chipBar.originX + chipBar.contentWidth - chipBar.width + chipBar.rightMargin, chipBar.contentX - d))
                    event.accepted = true
                }
            }
        }
        delegate: Chip {
            required property var modelData
            anchors.verticalCenter: parent ? parent.verticalCenter : undefined
            text: modelData.title ?? ""
            selected: Home.activeChip === (modelData.key ?? "")
            onClicked: Home.selectChip(modelData.key ?? "")
        }
    }

    // ---- Shelves ----
    ColumnLayout {
        Layout.fillWidth: true
        visible: true
        spacing: 22

        // Loading skeleton mirroring YT Music structure
        ColumnLayout {
            visible: Home.loading && shelfModel.count === 0
            Layout.fillWidth: true
            spacing: 14
            SectionHeader { text: I18n.t("Speed dial") }
            GridLayout {
                Layout.fillWidth: true
                columns: page.compact ? 3 : 6
                columnSpacing: 10
                rowSpacing: 10
                Repeater {
                    model: page.compact ? 6 : 12
                    Rectangle { Layout.fillWidth: true; Layout.preferredHeight: 112; radius: Theme.shape.medium; color: Theme.surfaceContainerHigh }
                }
            }
            SectionHeader { text: I18n.t("Quick picks") }
            GridLayout {
                Layout.fillWidth: true
                columns: page.compact ? 1 : 2
                columnSpacing: 16
                rowSpacing: 8
                Repeater {
                    model: 8
                    Rectangle { Layout.fillWidth: true; Layout.preferredHeight: 56; radius: Theme.shape.medium; color: Theme.surfaceContainerHigh }
                }
            }
        }

        EmptyState {
            visible: Home.errorText !== "" && shelfModel.count === 0 && !Home.loading
            Layout.fillWidth: true
            Layout.alignment: Qt.AlignHCenter
            Layout.topMargin: 48
            icon: "cloud_off"
            title: I18n.t("Couldn't load shelves")
            text: Home.errorText
            actionText: I18n.t("Retry")
            actionIcon: "refresh"
            onAction: Home.refresh(true)
        }

        Repeater {
            id: shelfRepeater
            model: shelfModel
            Loader {
                id: shelf
                required property string key
                required property string kind
                required property int index
                property var shelfData: ({})
                property string fingerprint
                Layout.fillWidth: true
                sourceComponent: kind === "speed_dial" ? speedDialShelf
                    : kind === "quick_picks" ? quickPicksShelf
                    : kind === "videos" ? videoShelf
                    : kind === "moods" ? moodsShelf
                    : kind === "tracks" ? tracksShelf
                    : rowShelf
            }
        }

        // Infinite-scroll loading footer
        LoadingIndicator {
            Layout.alignment: Qt.AlignHCenter
            Layout.topMargin: 8
            Layout.bottomMargin: 16
            visible: Home.loadingMore
            size: 32
        }
    }

    // ---- Speed Dial: adaptive 2-row (desktop) / 3-row (compact) quick-launch grid ----
    Component {
        id: speedDialShelf
        ColumnLayout {
            id: sdCol
            readonly property var shelfData: parent ? parent.shelfData : ({})
            readonly property var items: shelfData.items ?? []
            readonly property int rowsPerCol: page.compact ? 3 : 2
            readonly property int tileSize: page.compact ? 112 : 136
            readonly property var columns: {
                const list = items
                const cols = []
                for (let i = 0; i < list.length; i += rowsPerCol)
                    cols.push(list.slice(i, i + rowsPerCol))
                return cols
            }
            readonly property bool scrollable: sdStrip.contentWidth > sdStrip.width + 1
            spacing: 10

            RowLayout {
                Layout.fillWidth: true
                Layout.topMargin: 4
                spacing: 8
                Label {
                    Layout.fillWidth: true
                    text: sdCol.shelfData.title ?? I18n.t("Speed dial")
                    type: "headlineSmall"
                    weight: 600
                }
                IconButton {
                    icon: "chevron_left"
                    size: "xs"
                    enabled: sdCol.scrollable && !sdStrip.atXBeginning
                    opacity: sdCol.scrollable ? 1 : 0
                    onClicked: sdStrip.pageBy(-1)
                }
                IconButton {
                    icon: "chevron_right"
                    size: "xs"
                    enabled: sdCol.scrollable && !sdStrip.atXEnd
                    opacity: sdCol.scrollable ? 1 : 0
                    onClicked: sdStrip.pageBy(1)
                }
            }

            ListView {
                id: sdStrip
                Layout.fillWidth: true
                Layout.leftMargin: -32
                Layout.rightMargin: -32
                Layout.preferredHeight: sdCol.rowsPerCol * sdCol.tileSize + (sdCol.rowsPerCol - 1) * 10
                orientation: ListView.Horizontal
                spacing: 10
                leftMargin: 32
                rightMargin: 32
                interactive: false
                clip: true
                reuseItems: true
                cacheBuffer: 200
                model: sdCol.columns
                function pageBy(dir) {
                    const step = Math.max(sdCol.tileSize * 3 + 24, width - 120)
                    const target = Math.max(originX - leftMargin, Math.min(originX + contentWidth - width + rightMargin,
                                            contentX + dir * step))
                    sdAnim.to = target
                    sdAnim.restart()
                }
                NumberAnimation {
                    id: sdAnim
                    target: sdStrip
                    property: "contentX"
                    duration: Theme.reducedMotion === true ? 0 : Theme.motion.spatialDefault
                    easing.type: Easing.BezierSpline
                    easing.bezierCurve: Theme.motion.emphasized
                }
                WheelHandler {
                    acceptedModifiers: Qt.ShiftModifier
                    onWheel: event => {
                        const d = event.angleDelta.y !== 0 ? event.angleDelta.y : event.angleDelta.x
                        sdStrip.contentX = Math.max(sdStrip.originX - sdStrip.leftMargin,
                            Math.min(sdStrip.originX + sdStrip.contentWidth - sdStrip.width + sdStrip.rightMargin, sdStrip.contentX - d))
                    }
                }
                delegate: Column {
                    required property var modelData
                    width: sdCol.tileSize
                    spacing: 10
                    Repeater {
                        model: modelData
                        Item {
                            id: sdTile
                            required property var modelData
                            readonly property bool active: page.isCurrent(modelData)
                            readonly property bool playing: page.isPlaying(modelData)
                            width: sdCol.tileSize
                            height: sdCol.tileSize
                            scale: sdHover.hovered && !Theme.reducedMotion && !Theme.lowPower ? 1.025 : 1.0
                            Behavior on scale { enabled: !Theme.reducedMotion && !Theme.lowPower; NumberAnimation { duration: Theme.motion.spatialFast; easing.type: Easing.OutBack } }

                            MorphImage {
                                anchors.fill: parent
                                source: sdTile.modelData.cover ?? ""
                                shape: sdHover.hovered ? "softSquare" : "square"
                                duration: Theme.reducedMotion || Theme.lowPower ? 0 : Theme.motion.spatialFast
                            }
                            // Bottom scrim for legible 1-line title on artwork
                            Rectangle {
                                anchors.left: parent.left
                                anchors.right: parent.right
                                anchors.bottom: parent.bottom
                                height: parent.height * 0.52
                                radius: Theme.shape.medium
                                gradient: Gradient {
                                    GradientStop { position: 0.0; color: "transparent" }
                                    GradientStop { position: 1.0; color: Qt.rgba(0, 0, 0, 0.80) }
                                }
                            }
                            PlayButton {
                                readonly property bool shown: sdHover.hovered || sdTile.playing
                                anchors.right: parent.right
                                anchors.top: parent.top
                                anchors.margins: 6
                                size: 36
                                visible: opacity > 0
                                opacity: shown ? 1 : 0
                                scale: shown ? 1 : 0.8
                                transform: Translate {
                                    y: (sdHover.hovered || sdTile.playing) ? 0 : 8
                                    Behavior on y { enabled: !Theme.reducedMotion && !Theme.lowPower; NumberAnimation { duration: Theme.motion.spatialFast; easing.type: Easing.OutBack } }
                                }
                                Behavior on opacity { NumberAnimation { duration: Theme.motion.effectsFast } }
                                Behavior on scale { enabled: !Theme.reducedMotion && !Theme.lowPower; NumberAnimation { duration: Theme.motion.spatialFast; easing.type: Easing.OutBack } }
                                playing: sdTile.playing
                                spin: false
                                pausedShape: "square"
                                playingShape: "square"
                                onClicked: page.playEntry(sdTile.modelData)
                            }
                            Label {
                                anchors.left: parent.left
                                anchors.right: parent.right
                                anchors.bottom: parent.bottom
                                anchors.leftMargin: 8
                                anchors.rightMargin: 8
                                anchors.bottomMargin: 7
                                text: sdTile.modelData.title ?? ""
                                type: "labelMedium"
                                weight: 600
                                color: "#FFFFFF"
                                fade: true
                            }
                            HoverHandler { id: sdHover; cursorShape: Qt.PointingHandCursor }
                            TapHandler {
                                acceptedButtons: Qt.LeftButton
                                onTapped: page.openEntry(sdTile.modelData)
                            }
                            TapHandler {
                                acceptedButtons: Qt.RightButton
                                onTapped: point => page.showMenu(sdTile.modelData, sdTile.mapToItem(null, point.position.x, point.position.y))
                            }
                        }
                    }
                }
            }
        }
    }

    // ---- Quick Picks / 4-Row Horizontal Paged Track Grid (YT Music signature) ----
    Component {
        id: quickPicksShelf
        ColumnLayout {
            id: qpCol
            readonly property var shelfData: parent ? parent.shelfData : ({})
            readonly property var items: shelfData.items ?? []
            readonly property int rowsPerCol: Math.max(2, Math.min(4, shelfData.numItemsPerColumn ?? 4))
            readonly property var columns: {
                const list = items
                const cols = []
                for (let i = 0; i < list.length; i += rowsPerCol)
                    cols.push(list.slice(i, i + rowsPerCol))
                return cols
            }
            readonly property bool scrollable: qpStrip.contentWidth > qpStrip.width + 1
            spacing: 10

            RowLayout {
                Layout.fillWidth: true
                Layout.topMargin: 4
                spacing: 10
                MorphImage {
                    visible: (qpCol.shelfData.headerCover ?? "") !== ""
                    Layout.preferredWidth: 36
                    Layout.preferredHeight: 36
                    source: qpCol.shelfData.headerCover ?? ""
                    shape: "circle"
                }
                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 0
                    Label {
                        visible: (qpCol.shelfData.strapline ?? "") !== ""
                        text: qpCol.shelfData.strapline ?? ""
                        type: "labelMedium"
                        color: Theme.fgSurfaceVariant
                    }
                    Label {
                        text: qpCol.shelfData.title ?? ""
                        type: "headlineSmall"
                        weight: 600
                    }
                }
                Button {
                    visible: qpCol.items.length > 0
                    text: I18n.t("Play all")
                    style: "tonal"
                    size: "xs"
                    onClicked: page.playShelfTracks(qpCol.items, 0)
                }
                IconButton {
                    icon: "chevron_left"
                    size: "xs"
                    enabled: qpCol.scrollable && !qpStrip.atXBeginning
                    opacity: qpCol.scrollable ? 1 : 0
                    onClicked: qpStrip.pageBy(-1)
                }
                IconButton {
                    icon: "chevron_right"
                    size: "xs"
                    enabled: qpCol.scrollable && !qpStrip.atXEnd
                    opacity: qpCol.scrollable ? 1 : 0
                    onClicked: qpStrip.pageBy(1)
                }
            }

            ListView {
                id: qpStrip
                Layout.fillWidth: true
                Layout.leftMargin: -32
                Layout.rightMargin: -32
                Layout.preferredHeight: qpCol.rowsPerCol * 56 + (qpCol.rowsPerCol - 1) * 4
                orientation: ListView.Horizontal
                spacing: 18
                leftMargin: 32
                rightMargin: 32
                interactive: false
                clip: true
                reuseItems: true
                cacheBuffer: 200
                model: qpCol.columns
                function pageBy(dir) {
                    const step = page.compact ? width - 48 : 400
                    const target = Math.max(originX - leftMargin, Math.min(originX + contentWidth - width + rightMargin,
                                            contentX + dir * step))
                    qpAnim.to = target
                    qpAnim.restart()
                }
                NumberAnimation {
                    id: qpAnim
                    target: qpStrip
                    property: "contentX"
                    duration: Theme.reducedMotion === true ? 0 : Theme.motion.spatialDefault
                    easing.type: Easing.BezierSpline
                    easing.bezierCurve: Theme.motion.emphasized
                }
                WheelHandler {
                    acceptedModifiers: Qt.ShiftModifier
                    onWheel: event => {
                        const d = event.angleDelta.y !== 0 ? event.angleDelta.y : event.angleDelta.x
                        qpStrip.contentX = Math.max(qpStrip.originX - qpStrip.leftMargin,
                            Math.min(qpStrip.originX + qpStrip.contentWidth - qpStrip.width + qpStrip.rightMargin, qpStrip.contentX - d))
                    }
                }
                delegate: Column {
                    id: qpColItem
                    required property var modelData
                    required property int index
                    readonly property int colOffset: index * qpCol.rowsPerCol
                    width: page.compact ? Math.max(260, page.width - 80) : 384
                    spacing: 4
                    Repeater {
                        model: modelData
                        Item {
                            id: qpRow
                            required property var modelData
                            required property int index
                            readonly property bool active: Player.hasTrack && (modelData.trackId ?? modelData.id ?? "") !== "" && Player.trackId === (modelData.trackId ?? modelData.id ?? "")
                            width: parent.width
                            height: 56

                            Rectangle {
                                anchors.fill: parent
                                radius: Theme.shape.medium
                                color: qpRow.active ? Theme.primaryContainer : qpHover.hovered ? Theme.surfaceContainerHigh : "transparent"
                                Behavior on color { enabled: !Theme.transitioning; ColorAnimation { duration: Theme.motion.effectsFast } }
                            }
                            RowLayout {
                                anchors.fill: parent
                                anchors.leftMargin: 6
                                anchors.rightMargin: 8
                                spacing: 12
                                MorphImage {
                                    Layout.preferredWidth: 44
                                    Layout.preferredHeight: 44
                                    source: qpRow.modelData.cover ?? ""
                                    shape: "square"
                                    duration: 0
                                }
                                ColumnLayout {
                                    Layout.fillWidth: true
                                    spacing: 1
                                    RowLayout {
                                        Layout.fillWidth: true
                                        spacing: 4
                                        Label {
                                            Layout.fillWidth: true
                                            text: qpRow.modelData.title ?? ""
                                            type: "titleSmall"
                                            weight: qpRow.active ? 600 : 500
                                            color: qpRow.active ? Theme.fgPrimaryContainer : Theme.fgSurface
                                            fade: true
                                        }
                                        Rectangle {
                                            visible: qpRow.modelData.explicit === true
                                            implicitWidth: 16
                                            implicitHeight: 16
                                            radius: 4
                                            color: Theme.surfaceContainerHighest
                                            Label { anchors.centerIn: parent; text: "E"; type: "labelSmall"; color: Theme.fgSurfaceVariant }
                                        }
                                    }
                                    Label {
                                        Layout.fillWidth: true
                                        text: qpRow.modelData.subtitle || qpRow.modelData.artists || ""
                                        type: "bodySmall"
                                        color: qpRow.active ? Theme.fgPrimaryContainer : Theme.fgSurfaceVariant
                                        fade: true
                                    }
                                }
                                IconButton {
                                    visible: qpHover.hovered || qpRow.active
                                    icon: "more_horiz"
                                    size: "xs"
                                    onClicked: {
                                        const p = mapToItem(null, 0, height)
                                        page.showMenu(qpRow.modelData, p)
                                    }
                                }
                            }
                            HoverHandler { id: qpHover; cursorShape: Qt.PointingHandCursor }
                            TapHandler {
                                acceptedButtons: Qt.LeftButton
                                onTapped: page.playShelfTracks(qpCol.items, qpColItem.colOffset + qpRow.index)
                            }
                            TapHandler {
                                acceptedButtons: Qt.RightButton
                                onTapped: point => page.showMenu(qpRow.modelData, qpRow.mapToItem(null, point.position.x, point.position.y))
                            }
                        }
                    }
                }
            }
        }
    }

    // ---- 16:9 Music Videos & Live Stations shelf ----
    Component {
        id: videoShelf
        ColumnLayout {
            id: vidCol
            readonly property var shelfData: parent ? parent.shelfData : ({})
            readonly property bool scrollable: vidStrip.contentWidth > vidStrip.width + 1
            readonly property real cardW: page.compact ? 240 : 272
            readonly property real thumbH: Math.round(cardW * 9 / 16)
            spacing: 10

            RowLayout {
                Layout.fillWidth: true
                Layout.topMargin: 4
                spacing: 10
                MorphImage {
                    visible: (vidCol.shelfData.headerCover ?? "") !== ""
                    Layout.preferredWidth: 36
                    Layout.preferredHeight: 36
                    source: vidCol.shelfData.headerCover ?? ""
                    shape: "circle"
                }
                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 0
                    Label {
                        visible: (vidCol.shelfData.strapline ?? "") !== ""
                        text: vidCol.shelfData.strapline ?? ""
                        type: "labelMedium"
                        color: Theme.fgSurfaceVariant
                    }
                    Label {
                        Layout.fillWidth: true
                        text: vidCol.shelfData.title ?? ""
                        type: "headlineSmall"
                        weight: 600
                    }
                }
                IconButton {
                    icon: "chevron_left"
                    size: "xs"
                    enabled: vidCol.scrollable && !vidStrip.atXBeginning
                    opacity: vidCol.scrollable ? 1 : 0
                    onClicked: vidStrip.pageBy(-1)
                }
                IconButton {
                    icon: "chevron_right"
                    size: "xs"
                    enabled: vidCol.scrollable && !vidStrip.atXEnd
                    opacity: vidCol.scrollable ? 1 : 0
                    onClicked: vidStrip.pageBy(1)
                }
            }

            ListView {
                id: vidStrip
                Layout.fillWidth: true
                Layout.leftMargin: -32
                Layout.rightMargin: -32
                Layout.preferredHeight: vidCol.thumbH + 54
                orientation: ListView.Horizontal
                spacing: 18
                leftMargin: 32
                rightMargin: 32
                interactive: false
                clip: true
                reuseItems: true
                cacheBuffer: 200
                model: vidCol.shelfData.items ?? []
                function pageBy(dir) {
                    const target = Math.max(originX - leftMargin, Math.min(originX + contentWidth - width + rightMargin,
                                            contentX + dir * (width - 120)))
                    vidAnim.to = target
                    vidAnim.restart()
                }
                NumberAnimation {
                    id: vidAnim
                    target: vidStrip
                    property: "contentX"
                    duration: Theme.reducedMotion === true ? 0 : Theme.motion.spatialDefault
                    easing.type: Easing.BezierSpline
                    easing.bezierCurve: Theme.motion.emphasized
                }
                WheelHandler {
                    acceptedModifiers: Qt.ShiftModifier
                    onWheel: event => {
                        const d = event.angleDelta.y !== 0 ? event.angleDelta.y : event.angleDelta.x
                        vidStrip.contentX = Math.max(vidStrip.originX - vidStrip.leftMargin,
                            Math.min(vidStrip.originX + vidStrip.contentWidth - vidStrip.width + vidStrip.rightMargin, vidStrip.contentX - d))
                    }
                }
                delegate: Item {
                    id: vidCard
                    required property var modelData
                    width: vidCol.cardW
                    height: vidCol.thumbH + 50
                    ColumnLayout {
                        anchors.fill: parent
                        spacing: 6
                        Item {
                            Layout.preferredWidth: vidCol.cardW
                            Layout.preferredHeight: vidCol.thumbH
                            scale: vidHover.hovered && !Theme.reducedMotion && !Theme.lowPower ? 1.025 : 1.0
                            Behavior on scale { enabled: !Theme.reducedMotion && !Theme.lowPower; NumberAnimation { duration: Theme.motion.spatialFast; easing.type: Easing.OutBack } }
                            MorphImage {
                                anchors.fill: parent
                                source: vidCard.modelData.coverLarge || vidCard.modelData.cover || ""
                                shape: vidHover.hovered ? "softSquare" : "square"
                                duration: Theme.reducedMotion || Theme.lowPower ? 0 : Theme.motion.spatialFast
                            }
                            PlayButton {
                                readonly property bool shown: vidHover.hovered || page.isPlaying(vidCard.modelData)
                                anchors.right: parent.right
                                anchors.bottom: parent.bottom
                                anchors.margins: 8
                                size: 42
                                visible: opacity > 0
                                opacity: shown ? 1 : 0
                                scale: shown ? 1 : 0.8
                                transform: Translate {
                                    y: (vidHover.hovered || page.isPlaying(vidCard.modelData)) ? 0 : 8
                                    Behavior on y { enabled: !Theme.reducedMotion && !Theme.lowPower; NumberAnimation { duration: Theme.motion.spatialFast; easing.type: Easing.OutBack } }
                                }
                                Behavior on opacity { NumberAnimation { duration: Theme.motion.effectsFast } }
                                Behavior on scale { enabled: !Theme.reducedMotion && !Theme.lowPower; NumberAnimation { duration: Theme.motion.spatialFast; easing.type: Easing.OutBack } }
                                playing: page.isPlaying(vidCard.modelData)
                                spin: false
                                pausedShape: "square"
                                playingShape: "square"
                                onClicked: page.playEntry(vidCard.modelData)
                            }
                        }
                        Label {
                            Layout.fillWidth: true
                            text: vidCard.modelData.title ?? ""
                            type: "titleSmall"
                            fade: true
                        }
                        Label {
                            Layout.fillWidth: true
                            Layout.topMargin: -4
                            text: vidCard.modelData.subtitle || vidCard.modelData.artists || ""
                            type: "bodySmall"
                            color: Theme.fgSurfaceVariant
                            fade: true
                        }
                    }
                    HoverHandler { id: vidHover; cursorShape: Qt.PointingHandCursor }
                    TapHandler {
                        acceptedButtons: Qt.LeftButton
                        onTapped: page.openEntry(vidCard.modelData)
                    }
                    TapHandler {
                        acceptedButtons: Qt.RightButton
                        onTapped: point => page.showMenu(vidCard.modelData, vidCard.mapToItem(null, point.position.x, point.position.y))
                    }
                }
            }
        }
    }

    // ---- Moods & Genres: 4-row horizontal compact tonal grid ----
    Component {
        id: moodsShelf
        ColumnLayout {
            id: moodCol
            readonly property var shelfData: parent ? parent.shelfData : ({})
            readonly property var items: shelfData.items ?? []
            readonly property int rowsPerCol: Math.max(2, Math.min(4, shelfData.numItemsPerColumn ?? 4))
            readonly property var columns: {
                const list = items
                const cols = []
                for (let i = 0; i < list.length; i += rowsPerCol)
                    cols.push(list.slice(i, i + rowsPerCol))
                return cols
            }
            readonly property bool scrollable: moodStrip.contentWidth > moodStrip.width + 1
            spacing: 10

            RowLayout {
                Layout.fillWidth: true
                Layout.topMargin: 4
                spacing: 8
                Label {
                    Layout.fillWidth: true
                    text: moodCol.shelfData.title ?? ""
                    type: "headlineSmall"
                    weight: 600
                }
                IconButton {
                    icon: "chevron_left"
                    size: "xs"
                    enabled: moodCol.scrollable && !moodStrip.atXBeginning
                    opacity: moodCol.scrollable ? 1 : 0
                    onClicked: moodStrip.pageBy(-1)
                }
                IconButton {
                    icon: "chevron_right"
                    size: "xs"
                    enabled: moodCol.scrollable && !moodStrip.atXEnd
                    opacity: moodCol.scrollable ? 1 : 0
                    onClicked: moodStrip.pageBy(1)
                }
            }

            ListView {
                id: moodStrip
                Layout.fillWidth: true
                Layout.leftMargin: -32
                Layout.rightMargin: -32
                Layout.preferredHeight: moodCol.rowsPerCol * 44 + (moodCol.rowsPerCol - 1) * 8
                orientation: ListView.Horizontal
                spacing: 10
                leftMargin: 32
                rightMargin: 32
                interactive: false
                clip: true
                reuseItems: true
                cacheBuffer: 200
                model: moodCol.columns
                function pageBy(dir) {
                    const target = Math.max(originX - leftMargin, Math.min(originX + contentWidth - width + rightMargin,
                                            contentX + dir * (width - 120)))
                    moodAnim.to = target
                    moodAnim.restart()
                }
                NumberAnimation {
                    id: moodAnim
                    target: moodStrip
                    property: "contentX"
                    duration: Theme.reducedMotion === true ? 0 : Theme.motion.spatialDefault
                    easing.type: Easing.BezierSpline
                    easing.bezierCurve: Theme.motion.emphasized
                }
                delegate: Column {
                    required property var modelData
                    width: 196
                    spacing: 8
                    Repeater {
                        model: modelData
                        Rectangle {
                            id: moodBtn
                            required property var modelData
                            width: 196
                            height: 44
                            radius: Theme.shape.medium
                            color: moodHover.hovered ? Theme.surfaceContainerHighest : Theme.surfaceContainerHigh
                            clip: true
                            Behavior on color { enabled: !Theme.transitioning; ColorAnimation { duration: Theme.motion.effectsFast } }
                            Rectangle {
                                visible: (moodBtn.modelData.accentColor ?? "") !== ""
                                anchors.left: parent.left
                                anchors.top: parent.top
                                anchors.bottom: parent.bottom
                                width: 5
                                color: moodBtn.modelData.accentColor || Theme.primary
                            }
                            Label {
                                anchors.verticalCenter: parent.verticalCenter
                                anchors.left: parent.left
                                anchors.right: parent.right
                                anchors.leftMargin: 16
                                anchors.rightMargin: 12
                                text: moodBtn.modelData.title ?? ""
                                type: "titleSmall"
                                fade: true
                            }
                            HoverHandler { id: moodHover; cursorShape: Qt.PointingHandCursor }
                            TapHandler {
                                acceptedButtons: Qt.LeftButton
                                onTapped: page.openEntry(moodBtn.modelData)
                            }
                        }
                    }
                }
            }
        }
    }

    // Top tracks: two columns of rows
    Component {
        id: tracksShelf
        ColumnLayout {
            id: tracksCol
            readonly property var shelfData: parent ? parent.shelfData : ({})
            readonly property var tracks: shelfData.items ?? []
            property bool expanded: false
            spacing: 12
            SectionHeader {
                text: tracksCol.shelfData.title ?? ""
                actionText: tracksCol.tracks.length > 8 ? (tracksCol.expanded ? I18n.t("Show less") : I18n.t("Show more")) : ""
                onAction: tracksCol.expanded = !tracksCol.expanded
            }
            GridLayout {
                Layout.fillWidth: true
                Layout.leftMargin: -12
                Layout.rightMargin: -12
                columns: page.compact ? 1 : 2
                columnSpacing: 16
                rowSpacing: 0
                Repeater {
                    model: tracksCol.expanded ? tracksCol.tracks : tracksCol.tracks.slice(0, 8)
                    TrackRow {
                        required property var modelData
                        required property int index
                        Layout.fillWidth: true
                        number: index + 1
                        showAlbum: false
                        track: modelData
                        trackId: modelData.trackId ?? ""
                        title: modelData.title ?? ""
                        version: modelData.version ?? ""
                        artists: modelData.artists ?? ""
                        artistRefs: modelData.artistRefs ?? []
                        albumId: modelData.albumId ?? ""
                        album: modelData.album ?? ""
                        cover: modelData.cover ?? ""
                        uri: modelData.uri ?? ""
                        durationMs: modelData.durationMs ?? 0
                        explicit: modelData.explicit ?? false
                        available: modelData.available ?? true
                        liked: Library.likesRevision >= 0 && Library.isLiked(trackId)
                        current: trackId !== "" && trackId === Player.trackId
                        onActivated: {
                            Player.rememberTrack(modelData)
                            Player.playUris(tracksCol.tracks.map(t => t.uri), index)
                        }
                        onLikeClicked: Library.toggleLike(modelData)
                    }
                }
            }
        }
    }

    // ---- Adaptive Horizontal Carousel (1:1 Albums/Playlists, inline 16:9 Videos at matching height, circular Artists, Episodes) ----
    Component {
        id: rowShelf
        ColumnLayout {
            id: rowCol
            readonly property var shelfData: parent ? parent.shelfData : ({})
            readonly property string kind: shelfData.kind ?? "tiles"
            readonly property bool scrollable: strip.contentWidth > strip.width + 1
            spacing: 10
            RowLayout {
                Layout.fillWidth: true
                Layout.topMargin: 4
                spacing: 10
                z: 1
                MorphImage {
                    visible: (rowCol.shelfData.headerCover ?? "") !== ""
                    Layout.preferredWidth: 36
                    Layout.preferredHeight: 36
                    source: rowCol.shelfData.headerCover ?? ""
                    shape: "circle"
                }
                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 0
                    Label {
                        visible: (rowCol.shelfData.strapline ?? "") !== ""
                        text: rowCol.shelfData.strapline ?? ""
                        type: "labelMedium"
                        color: Theme.fgSurfaceVariant
                    }
                    Label {
                        Layout.fillWidth: true
                        Layout.maximumWidth: Math.ceil(implicitWidth)
                        text: rowCol.shelfData.title ?? ""
                        type: "headlineSmall"
                        weight: 600
                    }
                }
                Item { Layout.fillWidth: true }
                IconButton {
                    icon: "chevron_left"
                    size: "xs"
                    enabled: rowCol.scrollable && !strip.atXBeginning
                    opacity: rowCol.scrollable ? 1 : 0
                    onClicked: strip.pageBy(-1)
                }
                IconButton {
                    icon: "chevron_right"
                    size: "xs"
                    enabled: rowCol.scrollable && !strip.atXEnd
                    opacity: rowCol.scrollable ? 1 : 0
                    onClicked: strip.pageBy(1)
                }
            }
            ListView {
                id: strip
                Layout.fillWidth: true
                Layout.leftMargin: -32
                Layout.rightMargin: -32
                Layout.preferredHeight: rowCol.kind === "episode" ? 104 : rowCol.kind === "artists" ? 204 : 218
                orientation: ListView.Horizontal
                spacing: 18
                leftMargin: 32
                rightMargin: 32
                interactive: false
                clip: true
                reuseItems: true
                cacheBuffer: 200
                model: rowCol.shelfData.items ?? []
                function pageBy(dir) {
                    const target = Math.max(originX - leftMargin, Math.min(originX + contentWidth - width + rightMargin,
                                            contentX + dir * (width - 120)))
                    scrollAnim.to = target
                    scrollAnim.restart()
                }
                NumberAnimation {
                    id: scrollAnim
                    target: strip
                    property: "contentX"
                    duration: Theme.reducedMotion === true ? 0 : Theme.motion.spatialDefault
                    easing.type: Easing.BezierSpline
                    easing.bezierCurve: Theme.motion.emphasized
                }
                WheelHandler {
                    acceptedModifiers: Qt.ShiftModifier
                    onWheel: event => {
                        const d = event.angleDelta.y !== 0 ? event.angleDelta.y : event.angleDelta.x
                        strip.contentX = Math.max(strip.originX - strip.leftMargin,
                            Math.min(strip.originX + strip.contentWidth - strip.width + strip.rightMargin, strip.contentX - d))
                    }
                }
                delegate: Loader {
                    required property var modelData
                    sourceComponent: rowCol.kind === "episode" ? episodeCard
                        : rowCol.kind === "artists" ? artistTile
                        : (modelData.isVideo === true) ? inlineVideoTile
                        : mediaTile
                }
                Component {
                    id: inlineVideoTile
                    Item {
                        id: ivCard
                        readonly property var e: parent ? parent.modelData : ({})
                        width: 284
                        height: 214
                        ColumnLayout {
                            anchors.fill: parent
                            spacing: 6
                            Item {
                                Layout.preferredWidth: 284
                                Layout.preferredHeight: 160
                                scale: ivHover.hovered && !Theme.reducedMotion && !Theme.lowPower ? 1.025 : 1.0
                                Behavior on scale { enabled: !Theme.reducedMotion && !Theme.lowPower; NumberAnimation { duration: Theme.motion.spatialFast; easing.type: Easing.OutBack } }
                                MorphImage {
                                    anchors.fill: parent
                                    source: ivCard.e.coverLarge || ivCard.e.cover || ""
                                    shape: ivHover.hovered ? "softSquare" : "square"
                                    duration: Theme.reducedMotion || Theme.lowPower ? 0 : Theme.motion.spatialFast
                                }
                                PlayButton {
                                    readonly property bool shown: ivHover.hovered || page.isPlaying(ivCard.e)
                                    anchors.right: parent.right
                                    anchors.bottom: parent.bottom
                                    anchors.margins: 8
                                    size: 42
                                    visible: opacity > 0
                                    opacity: shown ? 1 : 0
                                    scale: shown ? 1 : 0.8
                                    transform: Translate {
                                        y: (ivHover.hovered || page.isPlaying(ivCard.e)) ? 0 : 8
                                        Behavior on y { enabled: !Theme.reducedMotion && !Theme.lowPower; NumberAnimation { duration: Theme.motion.spatialFast; easing.type: Easing.OutBack } }
                                    }
                                    Behavior on opacity { NumberAnimation { duration: Theme.motion.effectsFast } }
                                    Behavior on scale { enabled: !Theme.reducedMotion && !Theme.lowPower; NumberAnimation { duration: Theme.motion.spatialFast; easing.type: Easing.OutBack } }
                                    playing: page.isPlaying(ivCard.e)
                                    spin: false
                                    pausedShape: "square"
                                    playingShape: "square"
                                    onClicked: page.playEntry(ivCard.e)
                                }
                            }
                            Label {
                                Layout.fillWidth: true
                                text: ivCard.e.title ?? ""
                                type: "titleSmall"
                                fade: true
                            }
                            Label {
                                Layout.fillWidth: true
                                Layout.topMargin: -4
                                text: ivCard.e.subtitle || ivCard.e.artists || ""
                                type: "bodySmall"
                                color: Theme.fgSurfaceVariant
                                fade: true
                            }
                        }
                        HoverHandler { id: ivHover; cursorShape: Qt.PointingHandCursor }
                        TapHandler {
                            acceptedButtons: Qt.LeftButton
                            onTapped: page.openEntry(ivCard.e)
                        }
                        TapHandler {
                            acceptedButtons: Qt.RightButton
                            onTapped: point => page.showMenu(ivCard.e, ivCard.mapToItem(null, point.position.x, point.position.y))
                        }
                    }
                }
                Component {
                    id: mediaTile
                    MediaTile {
                        readonly property var e: parent ? parent.modelData : ({})
                        size: 160
                        cover: e.cover ?? ""
                        coverKind: e.kind === "album" || e.kind === "artist" ? e.kind : ""
                        coverArtist: e.kind === "artist" ? (e.title ?? "") : (e.subtitle ?? "").split(" • ")[0]
                        coverTitle: e.kind === "album" ? (e.title ?? "") : ""
                        title: e.title ?? ""
                        subtitle: e.subtitle ?? ""
                        round: e.kind === "artist"
                        shape: e.kind === "artist" ? "circle" : "square"
                        hoverShape: e.kind === "artist" ? "cookie12" : "softSquare"
                        explicit: e.explicit === true
                        badge: e.kind === "radio" ? I18n.t("RADIO") : ""
                        placeholderIcon: ({ playlist: "queue_music", album: "album", artist: "person", show: "podcasts", radio: "radio", dj: "graphic_eq" })[e.kind] ?? "album"
                        showPlay: true
                        playing: page.isPlaying(e)
                        onClicked: page.openEntry(e)
                        onPlayClicked: page.playEntry(e)
                        onMenuRequested: p => page.showMenu(e, p)
                    }
                }
                Component {
                    id: artistTile
                    MediaTile {
                        readonly property var a: parent ? parent.modelData : ({})
                        size: 148
                        round: true
                        cover: a.cover ?? ""
                        coverKind: "artist"
                        coverArtist: a.name || a.title || ""
                        title: a.name || a.title || ""
                        subtitle: a.subtitle || I18n.t("Artist")
                        placeholderIcon: "person"
                        onClicked: Catalog.openArtist(a.artistId || a.id || "")
                        onMenuRequested: p => page.showMenu({ kind: "artist", uri: a.uri ?? "", title: a.name || a.title || "", id: a.artistId || a.id || "" }, p)
                    }
                }
                Component {
                    id: episodeCard
                    EpisodeCard {
                        readonly property var ep: parent ? parent.modelData : ({})
                        episode: ep
                        onClicked: Catalog.openEpisode(ep.episodeId || ep.id || "")
                    }
                }
            }
        }
    }

    RadioSeedFinder {
        id: finder
        parent: page
        anchors.fill: parent
        z: 40
        onPicked: (uri, title) => Radio.select(uri)
    }
    Menu {
        id: tileMenu
        parent: page
        anchors.fill: parent
        z: 50
        onTriggered: (id, item) => page._menuAction(id)
    }
}
