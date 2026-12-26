import AppKit
import CoreGraphics

@MainActor
private final class CornerMaskView: NSView {
    private let corner: DisplayCorner

    init(corner: DisplayCorner, frame: CGRect) {
        self.corner = corner
        super.init(frame: frame)
        autoresizingMask = [.width, .height]
    }

    required init?(coder: NSCoder) { return nil }
    override var isFlipped: Bool { true }
    override var isOpaque: Bool { false }

    override func draw(_ dirtyRect: NSRect) {
        // AppKit rasterizes the vector path at each window's backing scale.
        NSGraphicsContext.current?.shouldAntialias = true
        NSColor.black.setFill()
        corner.mask(in: bounds.size).fill()
    }

    override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        needsDisplay = true
    }
}

@MainActor
private final class CornerPanel: NSPanel {
    override var canBecomeKey: Bool { false }
    override var canBecomeMain: Bool { false }

    init(frame: CGRect, corner: DisplayCorner) {
        super.init(contentRect: frame, styleMask: [.borderless, .nonactivatingPanel],
                   backing: .buffered, defer: false)
        isOpaque = false
        backgroundColor = .clear
        hasShadow = false
        ignoresMouseEvents = true
        hidesOnDeactivate = false
        isFloatingPanel = true
        isMovable = false
        isReleasedWhenClosed = false
        animationBehavior = .none
        // Above normal desktop windows and the Dock, not the screen-saver level.
        level = .statusBar
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary, .ignoresCycle]
        contentView = CornerMaskView(corner: corner, frame: CGRect(origin: .zero, size: frame.size))
        setFrame(frame, display: true)
    }
}

@MainActor
final class OverlayController {
    private struct Key: Hashable {
        let display: CGDirectDisplayID
        let corner: DisplayCorner
    }

    private var panels: [Key: CornerPanel] = [:]

    func apply(_ preferences: CornerPreferences) {
        guard preferences.enabled else { removeAll(); return }
        var desired: [Key: CGRect] = [:]
        let screens = NSScreen.screens

        for screen in screens {
            guard let number = screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber else {
                continue
            }
            let display = CGDirectDisplayID(number.uint32Value)
            if !preferences.externalDisplays && CGDisplayIsBuiltin(display) == 0 { continue }

            // Use frame, NOT visibleFrame: rounded corners belong to the physical
            // display boundary, independent of menu bar and Dock positions.
            for corner in DisplayCorner.allCases {
                let frame = corner.frame(in: screen.frame, radius: preferences.radius(for: corner))
                if !frame.isEmpty {
                    desired[Key(display: display, corner: corner)] = frame
                }
            }
        }

        for key in Array(panels.keys) where desired[key] == nil {
            panels.removeValue(forKey: key)?.close()
        }
        for (key, frame) in desired {
            if let panel = panels[key] {
                if panel.frame != frame {
                    panel.setFrame(frame, display: true)
                    panel.contentView?.needsDisplay = true
                }
                if !panel.isVisible { panel.orderFrontRegardless() }
            } else {
                let panel = CornerPanel(frame: frame, corner: key.corner)
                panels[key] = panel
                panel.orderFrontRegardless()
            }
        }
    }

    func refreshSpaces(_ preferences: CornerPreferences) {
        apply(preferences)
        for panel in panels.values { panel.orderFrontRegardless() }
    }

    func removeAll() {
        for panel in panels.values { panel.close() }
        panels.removeAll()
    }
}
