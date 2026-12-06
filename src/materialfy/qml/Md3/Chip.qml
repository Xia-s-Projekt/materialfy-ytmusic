import QtQuick

// MD3 filter chip. The selected state is set from outside and does not toggle itself,
// so a group of chips works like radio buttons: selected: model === current; onClicked: current = model.
Item {
    id: root

    property string text
    property string icon
    property bool selected: false
    readonly property alias pressed: area.pressed

    signal clicked()

    implicitHeight: 32
    // without text — a square chip with a single icon
    readonly property bool _iconOnly: text === "" && _leading
    implicitWidth: _iconOnly ? 32 : _leftPad + content.implicitWidth + 16
    readonly property bool _leading: selected || icon !== ""
    readonly property real _leftPad: _iconOnly ? 7 : _leading ? 10 : 16   // for the icon — up to its visible outline

    property real cornerRadius: area.pressed ? 4 : 8
    Behavior on cornerRadius { NumberAnimation { duration: Theme.motion.spatialFast; easing.type: Easing.OutBack } }
    Behavior on implicitWidth { NumberAnimation { duration: Theme.motion.spatialFast; easing.type: Easing.OutCubic } }
    scale: area.pressed && !Theme.reducedMotion && !Theme.lowPower ? 0.95 : 1.0
    Behavior on scale { enabled: !Theme.reducedMotion && !Theme.lowPower; NumberAnimation { duration: Theme.motion.spatialFast; easing.type: Easing.OutBack } }

    Rectangle {
        anchors.fill: parent
        radius: root.cornerRadius
        color: root.selected ? Theme.secondaryContainer : "transparent"
        border.width: root.selected ? 0 : 1
        border.color: Theme.outlineVariant
        Behavior on color { enabled: !Theme.transitioning; ColorAnimation { duration: Theme.motion.effectsDefault } }
    }

    Row {
        id: content
        anchors.left: parent.left
        anchors.leftMargin: root._leftPad
        anchors.verticalCenter: parent.verticalCenter
        spacing: 6

        Icon {
            visible: root._leading
            tight: true
            name: root.selected ? "check" : root.icon
            size: 18
            color: root.selected ? Theme.fgSecondaryContainer : Theme.primary
            anchors.verticalCenter: parent.verticalCenter
        }
        Label {
            visible: root.text !== ""
            text: root.text
            type: "labelLarge"
            color: root.selected ? Theme.fgSecondaryContainer : Theme.fgSurfaceVariant
            anchors.verticalCenter: parent.verticalCenter
        }
    }

    StateLayer {
        id: area
        anchors.fill: parent
        radius: root.cornerRadius
        color: root.selected ? Theme.fgSecondaryContainer : Theme.fgSurfaceVariant
        onClicked: root.clicked()
    }
}
