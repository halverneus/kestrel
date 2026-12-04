// Settings live in the dictation service, not in the applet's config, so
// every change is sent straight over D-Bus and takes effect at once.
import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs as Dialogs
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kcmutils as KCM

KCM.SimpleKCM {
    DictationService { id: dictation }

    readonly property var languages: [
        { code: "auto", name: i18n("Detect automatically") },
        { code: "en", name: "English" },
        { code: "es", name: "Español" },
        { code: "fr", name: "Français" },
        { code: "de", name: "Deutsch" },
        { code: "pt", name: "Português" },
        { code: "it", name: "Italiano" },
        { code: "ja", name: "日本語" },
        { code: "zh", name: "中文" },
    ]

    Component.onCompleted: dictation.refreshDevices()

    ColumnLayout {
    Kirigami.InlineMessage {
        id: offline
        Layout.fillWidth: true
        visible: !dictation.available
        type: Kirigami.MessageType.Warning
        text: i18n("The dictation service isn't running, so settings can't be changed.")
    }

    Kirigami.FormLayout {
        Layout.fillWidth: true
        enabled: dictation.available

        QQC2.ComboBox {
            id: modelBox
            Kirigami.FormData.label: i18n("Speech model:")
            model: dictation.modelNames
            currentIndex: dictation.modelIds.indexOf(dictation.model)
            onActivated: index => {
                dictation.setModel(dictation.modelIds[index])
                currentIndex = Qt.binding(() => dictation.modelIds.indexOf(dictation.model))
            }
        }

        RowLayout {
            QQC2.Label {
                text: dictation.state === "downloading"
                      ? i18n("Downloading… %1%", Math.round(dictation.downloadProgress * 100))
                      : (dictation.modelInstalled ? i18n("Downloaded") : i18n("Not downloaded yet"))
                opacity: 0.7
            }
            QQC2.Button {
                visible: !dictation.modelInstalled && dictation.state !== "downloading"
                icon.name: "download"
                text: i18n("Download")
                onClicked: dictation.downloadModel()
            }
        }
        QQC2.ProgressBar {
            visible: dictation.state === "downloading"
            Layout.fillWidth: true
            from: 0; to: 1
            value: dictation.downloadProgress
        }

        QQC2.ComboBox {
            Kirigami.FormData.label: i18n("Language:")
            visible: !dictation.model.endsWith(".en")
            model: languages.map(l => l.name)
            currentIndex: Math.max(0, languages.findIndex(l => l.code === dictation.language))
            onActivated: index => {
                dictation.setLanguage(languages[index].code)
                currentIndex = Qt.binding(() => Math.max(0, languages.findIndex(l => l.code === dictation.language)))
            }
        }

        Item { Kirigami.FormData.isSection: true }

        QQC2.ComboBox {
            Kirigami.FormData.label: i18n("Microphone:")
            Layout.fillWidth: true
            model: dictation.inputDevices
            currentIndex: Math.max(0, dictation.inputDevices.indexOf(dictation.inputDevice))
            onActivated: index => {
                dictation.setInputDevice(dictation.inputDevices[index])
                currentIndex = Qt.binding(() => Math.max(0, dictation.inputDevices.indexOf(dictation.inputDevice)))
            }
        }

        ColumnLayout {
            Kirigami.FormData.label: i18n("Sensitivity:")
            Kirigami.FormData.buddyFor: slider
            QQC2.Slider {
                id: slider
                Layout.fillWidth: true
                from: 0.05; to: 1; stepSize: 0.05
                value: dictation.sensitivity
                // Commit on release: every step would be a D-Bus call and a config write.
                onPressedChanged: if (!pressed) {
                    dictation.setSensitivity(value)
                    value = Qt.binding(() => dictation.sensitivity)
                }
            }
            RowLayout {
                QQC2.Label { text: i18n("Hears whispers"); opacity: 0.7; font: Kirigami.Theme.smallFont }
                Item { Layout.fillWidth: true }
                QQC2.Label { text: i18n("Ignores background noise"); opacity: 0.7; font: Kirigami.Theme.smallFont }
            }
        }

        Item { Kirigami.FormData.isSection: true }

        QQC2.RadioButton {
            Kirigami.FormData.label: i18n("Send text to:")
            text: i18n("The window I'm typing in")
            checked: dictation.output === "type"
            onToggled: if (checked) dictation.setOutput("type")
        }
        QQC2.RadioButton {
            text: i18n("The end of a file")
            checked: dictation.output === "file"
            onToggled: if (checked) dictation.setOutput("file")
        }
        RowLayout {
            visible: dictation.output === "file"
            Layout.fillWidth: true
            QQC2.TextField {
                id: fileField
                Layout.fillWidth: true
                text: dictation.outputFile
                placeholderText: i18n("No file chosen")
                onEditingFinished: {
                    dictation.setOutputFile(text)
                    text = Qt.binding(() => dictation.outputFile)
                }
            }
            QQC2.Button {
                icon.name: "document-open"
                text: i18n("Choose…")
                onClicked: fileDialog.open()
            }
        }

        Kirigami.Separator {
            Kirigami.FormData.isSection: true
            Kirigami.FormData.label: i18n("Words")
        }

        ColumnLayout {
            Kirigami.FormData.label: i18n("Names and words:")
            Layout.fillWidth: true
            QQC2.TextArea {
                Layout.fillWidth: true
                Layout.minimumHeight: Kirigami.Units.gridUnit * 4
                text: dictation.vocabulary
                placeholderText: i18n("One per line, spelled the way you want them typed")
                onEditingFinished: {
                    dictation.setVocabulary(text)
                    text = Qt.binding(() => dictation.vocabulary)
                }
            }
            QQC2.Label {
                Layout.fillWidth: true
                text: i18n("Dictation listens for these and spells them this way.")
                font: Kirigami.Theme.smallFont
                opacity: 0.7
                wrapMode: Text.WordWrap
            }
        }

        ColumnLayout {
            Kirigami.FormData.label: i18n("Always replace:")
            Layout.fillWidth: true
            QQC2.TextArea {
                Layout.fillWidth: true
                Layout.minimumHeight: Kirigami.Units.gridUnit * 4
                text: dictation.replacements
                placeholderText: i18n("Cross -> Krahs")
                onEditingFinished: {
                    dictation.setReplacements(text)
                    text = Qt.binding(() => dictation.replacements)
                }
            }
            QQC2.Label {
                Layout.fillWidth: true
                text: i18n("One per line: what it hears -> what to type. Whole words only, any capitalization.")
                font: Kirigami.Theme.smallFont
                opacity: 0.7
                wrapMode: Text.WordWrap
            }
        }

        Item { Kirigami.FormData.isSection: true }

        RowLayout {
            Kirigami.FormData.label: i18n("Shortcut:")
            QQC2.Label { text: i18n("Meta+D starts and stops dictation") }
            QQC2.Button {
                icon.name: "preferences-desktop-keyboard-shortcut"
                text: i18n("Change…")
                onClicked: KCM.KCMLauncher.openSystemSettings("kcm_keys")
            }
        }
    }

    }

    Dialogs.FileDialog {
        id: fileDialog
        title: i18n("Append dictation to")
        fileMode: Dialogs.FileDialog.SaveFile
        nameFilters: [i18n("Text files (*.txt *.md *.org)"), i18n("All files (*)")]
        options: Dialogs.FileDialog.DontConfirmOverwrite
        onAccepted: dictation.setOutputFile(decodeURIComponent(selectedFile.toString().replace(/^file:\/\//, "")))
    }
}
