// Baude's notifier on macOS: posts its notifications through Notification Center as an app of its own (Baude's name and
// logo on the banner, an Open button, a Bot's picture attached), where osascript's are credited to Script Editor.
// Compiled by rust/frontend-gpui/build.rs into Baude, which puts it on the Mac as an app, signs it and runs it
// (rust/frontend-gpui/src/shell/notifier.rs).
//
// Run with --serve by Baude, it reads one JSON object a line on stdin and writes one a line on stdout:
//   in:  {"op": "post", "n": this post's number, "key", "title", "body", "open_label", "picture"?: a PNG's path,
//         "chat": what a click says back, "open": [the command that starts Baude on that chat]}
//   out: {"event": "posted", "n"}; {"event": "failed", "n", "error"}: not shown (not allowed to, or not asked yet);
//        {"event": "clicked", "chat"}: a click on one of its notifications, whichever run of Baude posted it
// It quits when stdin closes. Started by macOS for a click while no Baude serves it, it runs that notification's "open"
// and quits.
import AppKit
import UserNotifications

let center = UNUserNotificationCenter.current()
let serving = CommandLine.arguments.contains("--serve")
let parent = getppid()

func emit(_ obj: [String: Any]) {
    DispatchQueue.main.async {
        guard let data = try? JSONSerialization.data(withJSONObject: obj) else { return }
        FileHandle.standardOutput.write(data + Data("\n".utf8))
    }
}

final class Notifier: NSObject, NSApplicationDelegate, UNUserNotificationCenterDelegate {
    // (each Open button's wording, kept for the next launch: a category's registered before a click can reach it)
    var labels = Set(UserDefaults.standard.stringArray(forKey: "labels") ?? [])

    var opened = false

    func applicationWillFinishLaunching(_ note: Notification) {
        center.delegate = self  // (before launching ends: a click that launched this is delivered then)
        registerCategories()
    }

    func applicationDidFinishLaunching(_ note: Notification) {
        guard serving else {
            DispatchQueue.main.asyncAfter(deadline: .now() + 10) { NSApp.terminate(nil) }
            return
        }
        Thread.detachNewThread {
            while let line = readLine(strippingNewline: true) {
                guard let data = line.data(using: .utf8),
                      let msg = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] else { continue }
                DispatchQueue.main.async { self.handle(msg) }
            }
            DispatchQueue.main.async { NSApp.terminate(nil) }
        }
    }

    func handle(_ msg: [String: Any]) {
        guard msg["op"] as? String == "post", let key = msg["key"] as? String, let n = msg["n"] as? Int else { return }
        center.getNotificationSettings { settings in
            // (Notification Center takes a post from an app that isn't allowed any, and shows nothing: said to have failed)
            switch settings.authorizationStatus {
            case .denied: emit(["event": "failed", "n": n, "error": "notifications are off for this app"])
            case .notDetermined:
                center.requestAuthorization(options: [.alert]) { _, _ in }
                emit(["event": "failed", "n": n, "error": "macOS is asking whether to allow them"])
            default: DispatchQueue.main.async { self.post(key, n, msg) }
            }
        }
    }

    func registerCategories() {
        // (one category for each Open button's wording: the button's label is the category's)
        center.setNotificationCategories(Set(labels.map { label in
            UNNotificationCategory(identifier: "open:" + label, actions: [
                UNNotificationAction(identifier: "open", title: label, options: [.foreground])
            ], intentIdentifiers: [])
        }))
    }

    func category(_ label: String) -> String {
        if !labels.contains(label) {
            labels.insert(label)
            UserDefaults.standard.set(Array(labels).sorted(), forKey: "labels")
            registerCategories()
        }
        return "open:" + label
    }

    func post(_ key: String, _ n: Int, _ msg: [String: Any]) {
        let content = UNMutableNotificationContent()
        content.title = msg["title"] as? String ?? ""
        content.body = msg["body"] as? String ?? ""
        content.threadIdentifier = key
        content.categoryIdentifier = category(msg["open_label"] as? String ?? "Open")
        content.userInfo = ["chat": msg["chat"] ?? [:], "open": msg["open"] ?? []]
        var copy: URL?
        if let picture = msg["picture"] as? String, !picture.isEmpty {
            // (Notification Center moves an attachment's file into its own store: a copy of it goes)
            let file = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString + ".png")
            copy = file
            do {
                try FileManager.default.copyItem(at: URL(fileURLWithPath: picture), to: file)
                content.attachments = [try UNNotificationAttachment(identifier: "picture", url: file)]
            } catch {
                FileHandle.standardError.write(Data("baude: the notifier: the picture: \(error)\n".utf8))
                try? FileManager.default.removeItem(at: file)
            }
        }
        center.add(UNNotificationRequest(identifier: key, content: content, trigger: nil)) { err in
            if err != nil { copy.map { try? FileManager.default.removeItem(at: $0) } }
            emit(err.map { ["event": "failed", "n": n, "error": "\($0)"] } ?? ["event": "posted", "n": n])
        }
    }

    func userNotificationCenter(_ c: UNUserNotificationCenter, willPresent n: UNNotification,
                                withCompletionHandler done: @escaping (UNNotificationPresentationOptions) -> Void) {
        done([.banner, .list])
    }

    func userNotificationCenter(_ c: UNUserNotificationCenter, didReceive r: UNNotificationResponse,
                                withCompletionHandler done: @escaping () -> Void) {
        defer { done() }
        guard r.actionIdentifier == "open" || r.actionIdentifier == UNNotificationDefaultActionIdentifier else { return }
        let info = r.notification.request.content.userInfo
        if serving {  // (the Baude it serves opens it, whichever run posted it)
            NSRunningApplication(processIdentifier: parent)?.activate()  // (Baude in front, not this one)
            emit(["event": "clicked", "chat": info["chat"] ?? [:]])
            return
        }
        // (one Baude, however many are clicked before it's up)
        if !opened, let open = info["open"] as? [String], let program = open.first {
            opened = true
            let run = Process()
            run.executableURL = URL(fileURLWithPath: program)
            run.arguments = Array(open.dropFirst())
            try? run.run()
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + 1) { NSApp.terminate(nil) }
    }
}

let app = NSApplication.shared
let notifier = Notifier()
app.delegate = notifier
app.setActivationPolicy(.accessory)
app.run()
