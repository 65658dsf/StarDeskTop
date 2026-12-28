import AppKit
import Carbon.HIToolbox
import IOKit.ps

struct Monitor: Identifiable, Equatable {
    let id: String
    let title: String
    let primary: Bool

    @MainActor static func identifier(_ screen: NSScreen) -> String {
        let number = (screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber)?.uint32Value ?? 0
        if let uuid = CGDisplayCreateUUIDFromDisplayID(number)?.takeRetainedValue() {
            return CFUUIDCreateString(nil, uuid) as String
        }
        return String(number)
    }
    @MainActor static func connected() -> [Monitor] {
        NSScreen.screens.enumerated().map { index, screen in
            let size = screen.frame.size
            return Monitor(id: identifier(screen),
                title: "\(index+1) · \(screen.localizedName) · \(Int(size.width)) × \(Int(size.height))",
                primary: index == 0)
        }
    }
}

// The player also owns a sensor so that closing the manager does not disable
// energy saving. Pausing by hand remains independent of these conditions.
@MainActor
final class EnergySensor {
    private var locked = false
    private var inactive = false
    private var observers: [(NotificationCenter, NSObjectProtocol)] = []
    private var report: (reason: String?, battery: Bool) = (nil, false)
    private var checked = -1.0
    private var lastPolicy: PlaybackPolicy?

    init() {
        let distributed = DistributedNotificationCenter.default()
        let workspace = NSWorkspace.shared.notificationCenter
        for (name, value) in [("com.apple.screenIsLocked", true), ("com.apple.screenIsUnlocked", false)] {
            let token = distributed.addObserver(forName: Notification.Name(name), object: nil, queue: .main) { [weak self] _ in
                Task { @MainActor in self?.locked = value; self?.checked = -1 }
            }
            observers.append((distributed, token))
        }
        for (name, value) in [(NSWorkspace.sessionDidResignActiveNotification, true), (NSWorkspace.sessionDidBecomeActiveNotification, false)] {
            let token = workspace.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                Task { @MainActor in self?.inactive = value; self?.checked = -1 }
            }
            observers.append((workspace, token))
        }
    }
    deinit { for (center, token) in observers { center.removeObserver(token) } }
    private func battery() -> Bool {
        guard let info = IOPSCopyPowerSourcesInfo()?.takeRetainedValue(),
              let source = IOPSGetProvidingPowerSourceType(info)?.takeUnretainedValue() else { return false }
        return (source as String) == "Battery Power"
    }
    private func fullscreen() -> Bool {
        guard let front = NSWorkspace.shared.frontmostApplication,
              front.bundleIdentifier != Bundle.main.bundleIdentifier,
              front.bundleIdentifier != "com.apple.finder",
              let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] else { return false }
        let bounds = NSScreen.screens.compactMap { screen -> CGRect? in
            guard let number = screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber else { return nil }
            return CGDisplayBounds(number.uint32Value)
        }
        for info in windows {
            guard (info[kCGWindowOwnerPID as String] as? NSNumber)?.int32Value == front.processIdentifier,
                  (info[kCGWindowLayer as String] as? NSNumber)?.intValue == 0,
                  let raw = info[kCGWindowBounds as String] as? NSDictionary,
                  let rect = CGRect(dictionaryRepresentation: raw as CFDictionary) else { continue }
            if bounds.contains(where: { rect.contains($0.insetBy(dx: 1, dy: 1)) }) { return true }
        }
        return false
    }
    func sample(_ policy: PlaybackPolicy) -> (reason: String?, battery: Bool) {
        let now = ProcessInfo.processInfo.systemUptime
        if policy == lastPolicy && now - checked < 0.8 { return report }
        checked = now
        lastPolicy = policy
        let onBattery = policy.battery != .normal && battery()
        let full = policy.fullscreen && !locked && fullscreen()
        report = (policy.reason(locked: locked || inactive, onBattery: onBattery, full: full), onBattery)
        return report
    }
}

final class GlobalKeys {
    private var refs = [EventHotKeyRef]()
    private var handler: EventHandlerRef?
    private var dispatch: (@MainActor (String) -> Void)?
    // Carbon's virtual key codes refer to physical ANSI letter keys.
    static let codes: [UInt32] = [0,11,8,2,14,3,5,4,34,38,40,37,46,45,31,35,12,15,1,17,32,9,13,7,16,6]
    static let modifiers: [String: UInt32] = ["⌃⌥": UInt32(controlKey | optionKey),
        "⌘⇧": UInt32(cmdKey | shiftKey), "⌘⌥": UInt32(cmdKey | optionKey), "⌃⇧": UInt32(controlKey | shiftKey)]
    private static let signature: OSType = 0x5354444B
    func clear() {
        for key in refs { UnregisterEventHotKey(key) }
        refs.removeAll()
        if let handler { RemoveEventHandler(handler) }
        handler = nil
        dispatch = nil
    }
    deinit { clear() }
    @MainActor func install(_ keys: [Shortcut], action: @escaping @MainActor (String) -> Void) -> String? {
        clear()
        guard Shortcut.valid(keys) else { return "快捷键配置无效" }
        dispatch = action
        var spec = EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed))
        let callback: EventHandlerUPP = { _, event, data in
            guard let event, let data else { return OSStatus(eventNotHandledErr) }
            var id = EventHotKeyID()
            let err = GetEventParameter(event, EventParamName(kEventParamDirectObject), EventParamType(typeEventHotKeyID),
                nil, MemoryLayout<EventHotKeyID>.size, nil, &id)
            guard err == noErr, id.signature == GlobalKeys.signature,
                  Int(id.id) < Shortcut.actions.count else { return OSStatus(eventNotHandledErr) }
            let owner = Unmanaged<GlobalKeys>.fromOpaque(data).takeUnretainedValue()
            let command = Shortcut.actions[Int(id.id)]
            DispatchQueue.main.async { owner.dispatch?(command) }
            return noErr
        }
        guard InstallEventHandler(GetApplicationEventTarget(), callback, 1, &spec,
                Unmanaged.passUnretained(self).toOpaque(), &handler) == noErr else {
            clear()
            return "无法接收系统快捷键"
        }
        for (index, key) in keys.enumerated() {
            var ref: EventHotKeyRef?
            let id = EventHotKeyID(signature: Self.signature, id: UInt32(index))
            guard let i = Shortcut.letters.firstIndex(of: key.key), let modifiers = Self.modifiers[key.modifiers],
                  RegisterEventHotKey(Self.codes[i], modifiers, id, GetApplicationEventTarget(), 0, &ref) == noErr,
                  let ref else {
                clear()
                return "\(key.modifiers)\(key.key) 未能注册，请更改冲突的组合。"
            }
            refs.append(ref)
        }
        return nil
    }
}
