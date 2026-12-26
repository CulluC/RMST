import Carbon.HIToolbox
import Foundation

enum GlobalHotKeyAction: UInt32, CaseIterable, Sendable {
    case selectRegion = 1   // ⌥⌘S
    case togglePause = 2    // ⌥⌘P
    case toggleHide = 3     // ⌥⌘H
    case toggleOriginal = 4 // ⌥⌘O

    var keyCode: UInt32 {
        switch self {
        case .selectRegion: return UInt32(kVK_ANSI_S)
        case .togglePause: return UInt32(kVK_ANSI_P)
        case .toggleHide: return UInt32(kVK_ANSI_H)
        case .toggleOriginal: return UInt32(kVK_ANSI_O)
        }
    }

    var modifiers: UInt32 {
        UInt32(optionKey | cmdKey)
    }

    var displayShortcut: String {
        switch self {
        case .selectRegion: return "⌥⌘S"
        case .togglePause: return "⌥⌘P"
        case .toggleHide: return "⌥⌘H"
        case .toggleOriginal: return "⌥⌘O"
        }
    }
}

/// Registers system-wide macOS global hotkeys using Carbon `RegisterEventHotKey`.
/// Unlike `CGEventTap`, Carbon hotkeys work globally across all apps WITHOUT requiring
/// Accessibility permission.
@MainActor
final class GlobalHotKeyManager {
    private static let signature: OSType = 0x524D5354 // 'RMST'

    private var eventHandlerRef: EventHandlerRef?
    private var hotKeyRefs: [EventHotKeyRef] = []
    private let onTrigger: (GlobalHotKeyAction) -> Void

    init(onTrigger: @escaping (GlobalHotKeyAction) -> Void) {
        self.onTrigger = onTrigger
    }

    func registerAll() {
        unregisterAll()

        var eventType = EventTypeSpec(
            eventClass: OSType(kEventClassKeyboard),
            eventKind: UInt32(kEventHotKeyPressed)
        )

        let selfPtr = Unmanaged.passUnretained(self).toOpaque()
        let status = InstallEventHandler(
            GetApplicationEventTarget(),
            { _, event, userData -> OSStatus in
                guard let event, let userData else { return OSStatus(eventNotHandledErr) }
                var hotKeyID = EventHotKeyID()
                let err = GetEventParameter(
                    event,
                    EventParamName(kEventParamDirectObject),
                    EventParamType(typeEventHotKeyID),
                    nil,
                    MemoryLayout<EventHotKeyID>.size,
                    nil,
                    &hotKeyID
                )
                guard err == noErr,
                      hotKeyID.signature == GlobalHotKeyManager.signature,
                      let action = GlobalHotKeyAction(rawValue: hotKeyID.id) else {
                    return OSStatus(eventNotHandledErr)
                }

                let manager = Unmanaged<GlobalHotKeyManager>.fromOpaque(userData).takeUnretainedValue()
                Task { @MainActor in
                    manager.onTrigger(action)
                }
                return noErr
            },
            1,
            &eventType,
            selfPtr,
            &eventHandlerRef
        )

        guard status == noErr else { return }

        for action in GlobalHotKeyAction.allCases {
            var ref: EventHotKeyRef?
            let id = EventHotKeyID(signature: Self.signature, id: action.rawValue)
            let regStatus = RegisterEventHotKey(
                action.keyCode,
                action.modifiers,
                id,
                GetApplicationEventTarget(),
                0,
                &ref
            )
            if regStatus == noErr, let ref {
                hotKeyRefs.append(ref)
            }
        }
    }

    func unregisterAll() {
        for ref in hotKeyRefs {
            UnregisterEventHotKey(ref)
        }
        hotKeyRefs.removeAll()
        if let handler = eventHandlerRef {
            RemoveEventHandler(handler)
            eventHandlerRef = nil
        }
    }
}
