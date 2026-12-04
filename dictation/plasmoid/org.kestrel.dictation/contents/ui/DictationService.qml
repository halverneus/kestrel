// The dictation service's state, mirrored from D-Bus, plus its commands.
// Shared by the tray applet and its settings page.
import QtQuick
import org.kde.plasma.workspace.dbus as DBus

QtObject {
    id: svc

    readonly property string serviceName: "org.kestrel.Dictation"
    readonly property string objectPath: "/org/kestrel/Dictation"
    readonly property string interfaceName: "org.kestrel.Dictation1"

    readonly property bool available: watcher.registered

    // Plain JS values; see unwrap().
    property string state: "idle"
    property bool busy: false
    property string statusText: ""
    property string lastText: ""
    property real downloadProgress: 0
    property string model: ""
    property var modelIds: []
    property var modelNames: []
    property var installedModels: []
    property string inputDevice: "Default"
    property var inputDevices: ["Default"]
    property string language: "auto"
    property real sensitivity: 0.5
    property string output: "type"
    property string outputFile: ""
    property string vocabulary: ""
    property string replacements: ""

    readonly property bool active: state === "listening" || state === "loading"
    readonly property bool modelInstalled: installedModels.indexOf(model) !== -1

    property DBus.DBusServiceWatcher watcher: DBus.DBusServiceWatcher {
        busType: DBus.BusType.Session
        watchedService: svc.serviceName
        onRegisteredChanged: if (registered) props.updateAll()
    }

    property DBus.Properties props: DBus.Properties {
        busType: DBus.BusType.Session
        service: svc.serviceName
        path: svc.objectPath
        iface: svc.interfaceName
        onRefreshed: svc.apply(props.properties)
        onPropertiesChanged: (ifaceName, changed, invalidated) => {
            if (ifaceName === svc.interfaceName) svc.apply(changed)
        }
    }

    // Typed D-Bus values (UINT32 and friends) arrive wrapped as {value: …}.
    function unwrap(v) {
        return (v !== null && typeof v === "object" && v.value !== undefined) ? v.value : v
    }

    function apply(map) {
        const names = {
            State: "state", Busy: "busy", StatusText: "statusText", LastText: "lastText",
            DownloadProgress: "downloadProgress", Model: "model", ModelIds: "modelIds",
            ModelNames: "modelNames", InstalledModels: "installedModels",
            InputDevice: "inputDevice", InputDevices: "inputDevices", Language: "language",
            Sensitivity: "sensitivity", Output: "output", OutputFile: "outputFile",
            Vocabulary: "vocabulary", Replacements: "replacements",
        }
        for (const key in names) {
            const v = map[key]
            if (v !== undefined && v !== null) svc[names[key]] = svc.unwrap(v)
        }
    }

    function call(member, args) {
        DBus.SessionBus.asyncCall({
            service: svc.serviceName,
            path: svc.objectPath,
            iface: svc.interfaceName,
            member: member,
            arguments: args || [],
        })
    }

    function toggle() { call("Toggle") }
    function start() { call("Start") }
    function stop() { call("Stop") }
    function downloadModel() { call("DownloadModel") }
    function refreshDevices() { call("RefreshDevices") }
    function setModel(id) { call("SetModel", [String(id)]) }
    function setInputDevice(name) { call("SetInputDevice", [String(name)]) }
    function setLanguage(code) { call("SetLanguage", [String(code)]) }
    function setSensitivity(v) { call("SetSensitivity", [Number(v).toFixed(2)]) }
    function setOutput(mode) { call("SetOutput", [String(mode)]) }
    function setOutputFile(path) { call("SetOutputFile", [String(path)]) }
    function setVocabulary(text) { call("SetVocabulary", [String(text)]) }
    function setReplacements(text) { call("SetReplacements", [String(text)]) }
}
