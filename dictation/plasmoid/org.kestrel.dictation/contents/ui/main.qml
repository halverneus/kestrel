import QtQuick
import QtQuick.Layouts
import org.kde.plasma.plasmoid
import org.kde.plasma.core as PlasmaCore
import org.kde.plasma.components as PlasmaComponents3
import org.kde.plasma.extras as PlasmaExtras
import org.kde.kirigami as Kirigami

PlasmoidItem {
    id: root

    DictationService { id: dictation }

    readonly property string iconName: {
        switch (dictation.state) {
        case "listening": return dictation.busy ? "microphone-sensitivity-high" : "mic-on"
        case "loading":
        case "downloading": return "mic-on"
        case "error": return "mic-off"
        default: return "mic-off"
        }
    }

    Plasmoid.icon: iconName
    Plasmoid.title: i18n("Dictation")
    Plasmoid.status: {
        if (dictation.state === "error") return PlasmaCore.Types.NeedsAttentionStatus
        if (dictation.state === "idle") return PlasmaCore.Types.PassiveStatus
        return PlasmaCore.Types.ActiveStatus
    }

    toolTipMainText: i18n("Dictation")
    toolTipSubText: {
        const head = dictation.active ? i18n("Listening") : (dictation.statusText || i18n("Off"))
        return head + "\n" + i18n("Meta+D to start or stop. Middle-click to toggle.")
    }

    compactRepresentation: MouseArea {
        acceptedButtons: Qt.LeftButton | Qt.MiddleButton
        hoverEnabled: true
        onClicked: mouse => {
            if (mouse.button === Qt.MiddleButton) dictation.toggle()
            else root.expanded = !root.expanded
        }
        Kirigami.Icon {
            anchors.fill: parent
            source: root.iconName
            active: parent.containsMouse
        }
    }

    fullRepresentation: PlasmaExtras.Representation {
        Layout.preferredWidth: Kirigami.Units.gridUnit * 20
        Layout.preferredHeight: implicitHeight
        collapseMarginsHint: true

        header: PlasmaExtras.PlasmoidHeading {
            RowLayout {
                anchors.fill: parent
                Kirigami.Heading {
                    Layout.fillWidth: true
                    level: 1
                    text: i18n("Dictation")
                }
                PlasmaComponents3.Switch {
                    id: onOff
                    checked: dictation.active
                    enabled: dictation.available
                    Accessible.name: i18n("Dictation (Meta+D)")
                    // Act on the service's state, not the switch's, then hand
                    // the switch back to the service (a click breaks the binding).
                    onToggled: {
                        if (dictation.active) dictation.stop(); else dictation.start()
                        checked = Qt.binding(() => dictation.active)
                    }
                }
            }
        }

        contentItem: ColumnLayout {
            spacing: Kirigami.Units.smallSpacing

            PlasmaExtras.PlaceholderMessage {
                Layout.fillWidth: true
                visible: !dictation.available
                iconName: "mic-off"   // Plasma's PlaceholderMessage, not Kirigami's (icon.name)
                text: i18n("The dictation service isn't running")
                explanation: i18n("Start it with: systemctl --user start kestrel-dictation")
            }

            PlasmaComponents3.Label {
                Layout.fillWidth: true
                visible: dictation.available
                wrapMode: Text.WordWrap
                text: dictation.busy ? i18n("Writing down what you said…") : dictation.statusText
                color: dictation.state === "error" ? Kirigami.Theme.negativeTextColor : Kirigami.Theme.textColor
            }

            PlasmaComponents3.ProgressBar {
                Layout.fillWidth: true
                visible: dictation.state === "downloading"
                from: 0; to: 1
                value: dictation.downloadProgress
            }

            Kirigami.Separator {
                Layout.fillWidth: true
                visible: dictation.lastText.length > 0
            }

            PlasmaComponents3.Label {
                Layout.fillWidth: true
                visible: dictation.lastText.length > 0
                text: i18n("Last heard")
                font: Kirigami.Theme.smallFont
                opacity: 0.7
            }
            PlasmaComponents3.Label {
                Layout.fillWidth: true
                visible: dictation.lastText.length > 0
                wrapMode: Text.WordWrap
                maximumLineCount: 4
                elide: Text.ElideRight
                text: dictation.lastText
                textFormat: Text.PlainText
            }

            RowLayout {
                Layout.fillWidth: true
                Layout.topMargin: Kirigami.Units.smallSpacing
                PlasmaComponents3.Label {
                    Layout.fillWidth: true
                    text: i18n("Meta+D starts and stops dictation anywhere.")
                    font: Kirigami.Theme.smallFont
                    opacity: 0.7
                    wrapMode: Text.WordWrap
                }
                PlasmaComponents3.ToolButton {
                    icon.name: "configure"
                    text: i18n("Configure…")
                    onClicked: Plasmoid.internalAction("configure").trigger()
                }
            }
        }
    }
}
