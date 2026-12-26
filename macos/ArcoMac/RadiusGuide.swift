import AppKit
import CoreGraphics

enum MeasurementKind: Equatable {
    case topRadius, bottomRadius, inset, bloom
    var isAudio: Bool { self == .inset || self == .bloom }
}

struct MeasurementGeometry {
    let radius: CGFloat
    let style: HarmonicStyle
    let scale: CGFloat
    let kind: MeasurementKind
    var value: CGFloat {
        switch kind {
        case .topRadius, .bottomRadius: return radius
        case .inset: return CGFloat(style.inset)
        case .bloom: return CGFloat(style.bloom)
        }
    }
    var title: String {
        let name: String
        switch kind {
        case .topRadius, .bottomRadius: name = "Radius"
        case .inset: name = "Inset"
        case .bloom: name = "Bloom"
        }
        return "\(name)  \(Int(value.rounded())) pt  ·  \(Int((value * scale).rounded())) px"
    }

    // Arco Windows Radius Guide geometry: the marker trace is 10 logical
    // points inside the bounding edge, with pairs growing out from the arc.
    func marker(_ distance: CGFloat) -> (CGPoint, CGPoint) {
        let growth = max(0, radius - 10)
        let center = growth + 10
        let arc = growth * .pi / 4
        if distance < -arc { return (CGPoint(x: 10, y: center - distance - arc), CGPoint(x: 0, y: -1)) }
        if distance > arc { return (CGPoint(x: center + distance - arc, y: 10), CGPoint(x: 1, y: 0)) }
        if growth > 0.001 {
            let a = CGFloat.pi / 4 + distance / growth
            return (CGPoint(x: center - growth * cos(a), y: center - growth * sin(a)),
                    CGPoint(x: sin(a), y: -cos(a)))
        }
        return (CGPoint(x: 10, y: 10), CGPoint(x: 0.707, y: -0.707))
    }
}

@MainActor
private final class MeasurementView: NSView {
    let corner: DisplayCorner
    var geometry: MeasurementGeometry
    var progress: CGFloat = 0
    var phase: Double = 0
    var reduced = false
    override var isFlipped: Bool { true }
    override var isOpaque: Bool { false }

    init(frame: CGRect, corner: DisplayCorner, geometry: MeasurementGeometry) {
        self.corner = corner
        self.geometry = geometry
        super.init(frame: CGRect(origin: .zero, size: frame.size))
        autoresizingMask = [.width, .height]
    }
    required init?(coder: NSCoder) { return nil }

    private func point(_ p: CGPoint) -> CGPoint {
        CGPoint(x: corner.isRight ? bounds.width - p.x : p.x,
                y: corner.isTop ? p.y : bounds.height - p.y)
    }

    private func line(_ context: CGContext, from: CGPoint, to: CGPoint, opacity: CGFloat = 0.8) {
        let a = point(from), b = point(to)
        context.saveGState()
        context.setLineCap(.round)
        context.move(to: a); context.addLine(to: b)
        context.setStrokeColor(CGColor(gray: 0, alpha: 0.70 * opacity))
        context.setLineWidth(2.2); context.strokePath()
        context.move(to: a); context.addLine(to: b)
        context.setStrokeColor(CGColor(gray: 1, alpha: opacity))
        context.setLineWidth(0.85); context.strokePath()
        context.restoreGState()
    }

    override func draw(_ dirtyRect: NSRect) {
        guard let ctx = NSGraphicsContext.current?.cgContext else { return }
        ctx.clear(bounds)
        guard progress > 0.001 else { return }
        ctx.saveGState()
        ctx.setAlpha(progress)
        defer { ctx.restoreGState() }

        if geometry.kind.isAudio {
            // Actual size marks, independent of the animated audio signal.
            let offset = CGFloat(geometry.style.inset)
            let width = CGFloat(geometry.style.bloom)
            let start = min(bounds.height - 48, max(geometry.radius + 12, 32))
            let end = start + 24
            for x in [offset, offset + width] {
                line(ctx, from: CGPoint(x: max(0.5, x), y: start),
                     to: CGPoint(x: max(0.5, x), y: end), opacity: 0.70)
            }
            let measured = geometry.kind == .inset ? offset : width
            let origin = geometry.kind == .inset ? 0 : offset
            line(ctx, from: CGPoint(x: max(0.5, origin), y: end + 3),
                 to: CGPoint(x: max(0.5, origin + measured), y: end + 3))
            line(ctx, from: CGPoint(x: max(0.5, origin), y: end),
                 to: CGPoint(x: max(0.5, origin), y: end + 6))
            line(ctx, from: CGPoint(x: max(0.5, origin + measured), y: end),
                 to: CGPoint(x: max(0.5, origin + measured), y: end + 6))
        } else {
            let growth = max(0, geometry.radius - 10)
            let extent = 28 + 35 * min(1, growth / 22)
            // 5 pt maximum capsule thickness, 10 pt pitch, as in Windows.
            // Contrast outline replaces desktop sampling (no screen permission).
            for i in -6...6 {
                let n = CGFloat(abs(i))
                let d = n * 10 / extent
                if i != 0 && (d >= 1 || geometry.radius < 5) { continue }
                if i == 0 && geometry.radius < 5 { continue }
                let emergence = i == 0 ? 1 : min(1, max(0, (growth - (n - 1) * 2.6) / 5.5))
                if emergence <= 0 { continue }
                let distance = CGFloat(i) * 10 * emergence * (reduced ? 1 : progress)
                let (p, tangent) = geometry.marker(distance)
                let center = point(p)
                let dx = corner.isRight ? -tangent.x : tangent.x
                let dy = corner.isTop ? tangent.y : -tangent.y
                let wave = reduced ? 0 : exp(-pow((Double(d) - phase) / 0.24, 2))
                let weight = i == 0 ? 1 : max(0, (1 - d)) * emergence
                let opacity = i == 0 ? 0.93 : min(0.92, 0.18 + 0.55 * weight + 0.22 * CGFloat(wave))
                let width: CGFloat = i == 0 ? 7 : 4 + 3 * weight
                let thick: CGFloat = i == 0 ? 4.5 : max(1.5, 4.2 * weight)
                ctx.saveGState()
                ctx.translateBy(x: center.x, y: center.y)
                ctx.rotate(by: atan2(dy, dx))
                let rect = CGRect(x: -width / 2, y: -thick / 2, width: width, height: thick)
                let shape = CGPath(roundedRect: rect, cornerWidth: thick / 2, cornerHeight: thick / 2, transform: nil)
                ctx.addPath(shape)
                ctx.setStrokeColor(CGColor(gray: 0, alpha: opacity * 0.65))
                ctx.setLineWidth(1.25)
                ctx.strokePath()
                ctx.addPath(shape)
                ctx.setFillColor(CGColor(gray: 1, alpha: opacity))
                ctx.fillPath()
                ctx.restoreGState()
            }
            let y = min(bounds.height - 42, max(geometry.radius + 20, 32))
            let radius = max(0.5, geometry.radius)
            line(ctx, from: CGPoint(x: 0.5, y: y), to: CGPoint(x: radius, y: y), opacity: 0.65)
            for x in [0.5, radius] {
                line(ctx, from: CGPoint(x: x, y: y - 3), to: CGPoint(x: x, y: y + 3), opacity: 0.65)
            }
        }

        // Compact legible label with a contrast backing, never mirrored.
        let attrs: [NSAttributedString.Key: Any] = [
            .font: NSFont.monospacedDigitSystemFont(ofSize: 10, weight: .medium),
            .foregroundColor: NSColor.white
        ]
        let text = NSAttributedString(string: geometry.title, attributes: attrs)
        let size = text.size()
        let labelX = corner.isRight ? bounds.width - size.width - 18 : 14
        let labelY = corner.isTop ? bounds.height - 23 : 5
        let label = CGRect(x: labelX, y: labelY, width: size.width + 8, height: 19)
        NSColor(calibratedWhite: 0.05, alpha: 0.77).setFill()
        NSBezierPath(roundedRect: label, xRadius: 4, yRadius: 4).fill()
        text.draw(at: CGPoint(x: label.minX + 4, y: label.minY + 3))
    }
}

@MainActor
private final class MeasurementPanel: NSPanel {
    override var canBecomeKey: Bool { false }
    override var canBecomeMain: Bool { false }
    init(frame: CGRect, view: MeasurementView) {
        super.init(contentRect: frame, styleMask: [.borderless, .nonactivatingPanel],
                   backing: .buffered, defer: false)
        isOpaque = false
        backgroundColor = .clear
        hasShadow = false
        ignoresMouseEvents = true
        hidesOnDeactivate = false
        isFloatingPanel = true
        isReleasedWhenClosed = false
        animationBehavior = .none
        level = NSWindow.Level(rawValue: NSWindow.Level.statusBar.rawValue + 2)
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary, .ignoresCycle]
        contentView = view
    }
}

@MainActor
final class RadiusGuideController: NSObject {
    private struct Key: Hashable {
        let display: CGDirectDisplayID
        let corner: DisplayCorner
    }
    private var panels: [Key: MeasurementPanel] = [:]
    private var timer: Timer?
    private var kind: MeasurementKind?
    private var began = 0.0
    private var lastChange = 0.0
    private var hold = false
    private var alpha: CGFloat = 0
    private var fadeFrom: CGFloat?
    private var fadeStart = 0.0
    private var preferences = CornerPreferences()
    private var style = HarmonicStyle()

    func show(_ kind: MeasurementKind, preferences: CornerPreferences,
              style: HarmonicStyle, holding: Bool? = nil) {
        let now = ProcessInfo.processInfo.systemUptime
        if self.kind != kind { began = now; hold = false; fadeFrom = nil }
        self.kind = kind
        self.preferences = preferences
        self.style = style
        if let holding { hold = holding }
        lastChange = now
        if fadeFrom != nil { fadeFrom = nil; began = now - 0.22 * Double(alpha) }
        if timer == nil {
            began = now
            alpha = 0
            let clock = Timer(timeInterval: 1 / 60, target: self, selector: #selector(tick(_:)),
                              userInfo: nil, repeats: true)
            clock.tolerance = 0.003
            timer = clock
            RunLoop.main.add(clock, forMode: .common)
        }
        reconcile()
    }

    func release(_ kind: MeasurementKind) {
        guard self.kind == kind else { return }
        hold = false
        lastChange = ProcessInfo.processInfo.systemUptime
    }

    private func reconcile() {
        guard let kind else { return }
        let top = kind == .topRadius || (kind.isAudio && style.position.isTop)
        let corners: [DisplayCorner] = top ? [.topLeft, .topRight] : [.bottomLeft, .bottomRight]
        var active = Set<Key>()
        for screen in NSScreen.screens {
            guard let n = screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber else { continue }
            let id = CGDirectDisplayID(n.uint32Value)
            if !preferences.externalDisplays && CGDisplayIsBuiltin(id) == 0 { continue }
            let radius = kind.isAudio
                ? AscentGeometry(screen: screen.frame, preferences: preferences, style: style,
                    builtIn: CGDisplayIsBuiltin(id) != 0).radius
                : preferences.radius(for: corners[0])
            let frameWidth = min(196, screen.frame.width / 2)
            let frameHeight = min(145, screen.frame.height / 2)
            for corner in corners {
                let key = Key(display: id, corner: corner)
                active.insert(key)
                let frame = CGRect(x: corner.isRight ? screen.frame.maxX - frameWidth : screen.frame.minX,
                    y: corner.isTop ? screen.frame.maxY - frameHeight : screen.frame.minY,
                    width: frameWidth, height: frameHeight)
                let g = MeasurementGeometry(radius: radius, style: style, scale: screen.backingScaleFactor, kind: kind)
                if let panel = panels[key] {
                    (panel.contentView as? MeasurementView)?.geometry = g
                    if panel.frame != frame { panel.setFrame(frame, display: true) }
                } else {
                    let view = MeasurementView(frame: frame, corner: corner, geometry: g)
                    let panel = MeasurementPanel(frame: frame, view: view)
                    panels[key] = panel
                    panel.orderFrontRegardless()
                }
            }
        }
        for key in Array(panels.keys) where !active.contains(key) {
            panels.removeValue(forKey: key)?.close()
        }
    }

    @objc private func tick(_ timer: Timer) {
        let now = ProcessInfo.processInfo.systemUptime
        let reduced = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
        // A canceled slider gesture must never strand a measurement overlay.
        if hold && now - lastChange > 8 { hold = false }
        if !hold && now - lastChange >= 0.65 && fadeFrom == nil {
            fadeStart = now
            fadeFrom = alpha
        }
        if let from = fadeFrom {
            let t = min(1, (now - fadeStart) / 0.35)
            alpha = from * CGFloat(1 - t * t * (3 - 2 * t))
            if t >= 1 { stop(); return }
        } else {
            let t = min(1, (now - began) / 0.22)
            alpha = reduced ? 1 : CGFloat(1 - pow(1 - t, 3))
        }
        let phase = ((now - began) / 0.8).truncatingRemainder(dividingBy: 1)
        for panel in panels.values {
            guard let view = panel.contentView as? MeasurementView else { continue }
            view.progress = alpha
            view.reduced = reduced
            view.phase = phase
            view.needsDisplay = true
        }
    }

    func refresh() { if kind != nil { reconcile() }; for panel in panels.values { panel.orderFrontRegardless() } }

    func stop() {
        timer?.invalidate()
        timer = nil
        for panel in panels.values { panel.close() }
        panels.removeAll()
        kind = nil; fadeFrom = nil; hold = false; alpha = 0
    }
}

enum RadiusGuideTests {
    static func run() -> Bool {
        let g = MeasurementGeometry(radius: 17, style: HarmonicStyle(), scale: 2, kind: .bottomRadius)
        let b = MeasurementGeometry(radius: 17, style: HarmonicStyle(position: .bottom, inset: 2, bloom: 7),
                                    scale: 2, kind: .bloom)
        let zero = g.marker(0).0
        let checks = [
            (g.title == "Radius  17 pt  ·  34 px", "retina radius measurement"),
            (b.title == "Bloom  7 pt  ·  14 px", "retina bloom measurement"),
            (abs(zero.x - zero.y) < 0.001, "guide origin follows calibrated curve"),
            (g.marker(-20).0.x == 10 && g.marker(20).0.y == 10, "guide follows both edges")
        ]
        var ok = true
        for (result, label) in checks { print("\(result ? "PASS" : "FAIL"): \(label)"); ok = ok && result }
        return ok
    }
}
