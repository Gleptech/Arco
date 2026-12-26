import AppKit
import CoreGraphics
import CoreAudio

struct AscentGeometry: Equatable {
    static let edgeWidth: CGFloat = 3
    let screen: CGRect
    let radius: CGFloat
    let topClearance: CGFloat

    init(screen: CGRect, preferences: CornerPreferences) {
        self.screen = screen
        radius = preferences.enabled
            ? DisplayCorner.bottomLeft.frame(in: screen, radius: preferences.radius(for: .bottomLeft)).width
            : 0
        // Leave the factory top corners/menu-bar edge untouched, even at top=0.
        topClearance = min(screen.height / 3, max(28, preferences.enabled ? CGFloat(preferences.top) + 5 : 28))
    }

    var lowerBoundary: CGFloat { max(radius, Self.edgeWidth) }

    func sideFrame(right: Bool) -> CGRect {
        CGRect(x: right ? screen.maxX - Self.edgeWidth : screen.minX,
               y: screen.minY + lowerBoundary,
               width: Self.edgeWidth,
               height: max(0, screen.height - lowerBoundary - topClearance))
    }

    func cornerFrame(right: Bool) -> CGRect {
        let width = min(radius + 18, screen.width / 2)
        return CGRect(x: right ? screen.maxX - width : screen.minX, y: screen.minY,
                      width: width, height: lowerBoundary)
    }
}

@MainActor
private final class GlowPanel: NSPanel {
    override var canBecomeKey: Bool { false }
    override var canBecomeMain: Bool { false }

    init(frame: CGRect, view: NSView) {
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
        // Render the narrow light above the existing black corner-mask panels.
        level = NSWindow.Level(rawValue: NSWindow.Level.statusBar.rawValue + 1)
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary, .ignoresCycle]
        contentView = view
        setFrame(frame, display: true)
    }

    func show(_ visible: Bool) {
        if visible && !isVisible { orderFrontRegardless() }
        if !visible && isVisible { orderOut(nil) }
    }
}

@MainActor
private final class SideGlowView: NSView {
    let right: Bool
    private var values: [CGFloat] = []
    override var isOpaque: Bool { false }

    init(frame: CGRect, right: Bool) {
        self.right = right
        super.init(frame: CGRect(origin: .zero, size: frame.size))
        autoresizingMask = [.width, .height]
    }
    required init?(coder: NSCoder) { return nil }

    func update(_ samples: [CGFloat]) {
        values = samples
        needsDisplay = true
    }

    override func draw(_ dirtyRect: NSRect) {
        guard let ctx = NSGraphicsContext.current?.cgContext else { return }
        ctx.clear(bounds)
        guard values.count > 1 else { return }
        var components = [CGFloat]()
        components.reserveCapacity(values.count * 2)
        for opacity in values {
            components.append(1) // grayscale white only
            components.append(min(max(opacity, 0), 0.72))
        }
        let space = CGColorSpaceCreateDeviceGray()
        guard let gradient = CGGradient(colorSpace: space, colorComponents: components,
                                        locations: nil, count: values.count) else { return }
        // Six half-point strips make a soft cross-edge falloff, with no light
        // outside the physical 3-point window. No additive blending or bloom.
        let profile: [CGFloat] = [1.0, 0.77, 0.49, 0.25, 0.09, 0.015]
        let w = bounds.width / CGFloat(profile.count)
        let start = CGPoint(x: bounds.midX, y: bounds.minY)
        let end = CGPoint(x: bounds.midX, y: bounds.maxY)
        for i in 0..<profile.count {
            let x = right ? bounds.maxX - w * CGFloat(i + 1) : bounds.minX + w * CGFloat(i)
            ctx.saveGState()
            ctx.clip(to: CGRect(x: x, y: bounds.minY, width: w, height: bounds.height))
            ctx.setAlpha(profile[i])
            ctx.drawLinearGradient(gradient, start: start, end: end, options: [])
            ctx.restoreGState()
        }
    }
}

@MainActor
private final class CornerGlowView: NSView {
    let right: Bool
    let radius: CGFloat
    private var bass = 0.0
    private var mid = 0.0
    private var treble = 0.0
    private var time = 0.0
    private var strength = 0.0
    private var reduced = false
    override var isOpaque: Bool { false }

    init(frame: CGRect, radius: CGFloat, right: Bool) {
        self.radius = radius
        self.right = right
        super.init(frame: CGRect(origin: .zero, size: frame.size))
        autoresizingMask = [.width, .height]
    }
    required init?(coder: NSCoder) { return nil }

    func update(bass: Double, mid: Double, treble: Double, time: Double, strength: Double, reduced: Bool) {
        self.bass = bass
        self.mid = mid
        self.treble = treble
        self.time = time
        self.strength = strength
        self.reduced = reduced
        needsDisplay = true
    }

    private func point(_ p: CGFloat) -> CGPoint {
        let r = max(0, radius)
        let inside: CGFloat = 0.7
        let curve = max(0, r - inside)
        let arc = curve * .pi / 2
        let distance = p * (arc + 14)
        if distance < arc && curve > 0 {
            let a = CGFloat.pi + distance / curve
            return CGPoint(x: r + cos(a) * curve, y: r + sin(a) * curve)
        }
        return CGPoint(x: max(inside, r) + max(0, distance - arc), y: inside)
    }

    override func draw(_ dirtyRect: NSRect) {
        guard let ctx = NSGraphicsContext.current?.cgContext else { return }
        ctx.clear(bounds)
        let power = min(0.65, strength * max(bass * 0.48, mid * 0.72, treble * 0.43))
        guard power > 0.002 else { return }

        ctx.saveGState()
        defer { ctx.restoreGState() }
        if right {
            ctx.translateBy(x: bounds.width, y: 0)
            ctx.scaleBy(x: -1, y: 1)
        }
        let contour = CGMutablePath()
        contour.move(to: point(0))
        for i in 1...48 { contour.addLine(to: point(CGFloat(i) / 48)) }

        // The curve is a narrow stroke plus an opacity gradient along its
        // short bottom-edge tail. All highlights are clipped to that stroke.
        let space = CGColorSpaceCreateDeviceGray()
        let colors: [CGFloat] = [1, CGFloat(power), 1, CGFloat(power * 0.82), 1, 0]
        if let gradient = CGGradient(colorSpace: space, colorComponents: colors,
                                     locations: [0, 0.65, 1], count: 3) {
            let widths: [CGFloat] = [2.6, 1.6, 0.7]
            let alphas: [CGFloat] = [0.20, 0.34, 0.48]
            for i in 0..<widths.count {
                ctx.saveGState()
                ctx.addPath(contour)
                ctx.setLineWidth(widths[i])
                ctx.setLineCap(.round)
                ctx.setLineJoin(.round)
                ctx.replacePathWithStrokedPath()
                ctx.clip()
                ctx.setAlpha(alphas[i])
                ctx.drawLinearGradient(gradient, start: CGPoint(x: 0, y: 0),
                    end: CGPoint(x: bounds.maxX - 2, y: 0), options: [.drawsBeforeStartLocation])
                ctx.restoreGState()
            }
        }

        // Mids and treble animate within the corner only. Bass has no
        // horizontal traveling pulse; that lives solely in the side strip.
        if !reduced {
            ctx.saveGState()
            ctx.addPath(contour)
            ctx.setLineWidth(2.6)
            ctx.setLineCap(.round)
            ctx.setLineJoin(.round)
            ctx.replacePathWithStrokedPath()
            ctx.clip()
            for (level, speed, spread) in [(mid, 2.1, 8.0), (treble, 5.1, 4.0)] {
                let phase = 0.22 + 0.22 * sin(time * speed + (right ? 0.4 : 0))
                let center = point(CGFloat(phase))
                let opacity = CGFloat(min(0.35, level * strength * 0.25))
                let samples: [CGFloat] = [1, opacity, 1, 0]
                if let highlight = CGGradient(colorSpace: space, colorComponents: samples,
                                              locations: nil, count: 2) {
                    ctx.drawRadialGradient(highlight, startCenter: center, startRadius: 0,
                                           endCenter: center, endRadius: CGFloat(spread), options: [])
                }
            }
            ctx.restoreGState()
        }
    }
}

@MainActor
private final class DisplayGlow {
    let geometry: AscentGeometry
    private var leftSide: GlowPanel?
    private var rightSide: GlowPanel?
    private var leftCorner: GlowPanel?
    private var rightCorner: GlowPanel?

    init(geometry: AscentGeometry) {
        self.geometry = geometry
        for right in [false, true] {
            let frame = geometry.sideFrame(right: right)
            if !frame.isEmpty {
                let panel = GlowPanel(frame: frame, view: SideGlowView(frame: frame, right: right))
                if right { rightSide = panel } else { leftSide = panel }
            }
            let corner = geometry.cornerFrame(right: right)
            if !corner.isEmpty {
                let panel = GlowPanel(frame: corner,
                    view: CornerGlowView(frame: corner, radius: geometry.radius, right: right))
                if right { rightCorner = panel } else { leftCorner = panel }
            }
        }
    }

    func update(pulses: [AscentPulse], bass: Double, mid: Double, treble: Double,
                now: Double, intensity: Double, reduced: Bool) {
        let height = Double(geometry.sideFrame(right: false).height)
        let strength = intensity * 0.72
        // Do not rasterize anything during silence or a zero-intensity session.
        if strength == 0 || (pulses.isEmpty && max(bass, mid, treble) < 0.003) {
            for panel in [leftSide, rightSide, leftCorner, rightCorner].compactMap({ $0 }) {
                panel.show(false)
            }
            return
        }
        let sidePanels = [leftSide, rightSide].compactMap { $0 }
        if height > 0 {
            let n = 120
            var values = [CGFloat]()
            values.reserveCapacity(n)
            for i in 0..<n {
                let p = Double(i) / Double(n - 1)
                let y = p * height
                let fade = pow(max(0, 1 - y / 70), 2)
                let bassOrigin = bass * 0.20 * pow(max(0, 1 - y / 20), 2)
                let midMovement = reduced ? 0.5 : 0.5 + 0.5 * sin(y * 0.19 - now * 4.0)
                let highMovement = reduced ? 0.5 : 0.5 + 0.5 * sin(y * 0.43 - now * 8.5)
                let detail = fade * (mid * (0.24 + 0.20 * midMovement) + treble * (0.07 + 0.16 * highMovement))
                var traveling = 0.0
                if !reduced {
                    // Maximum, never additive, so successive hits cannot turn
                    // the whole edge into a bright static white strip.
                    for pulse in pulses {
                        traveling = max(traveling, pulse.value(at: p, now: now))
                    }
                }
                let fadeAtTop = min(1, max(0, (1 - p) * 14))
                values.append(CGFloat(min(0.72, strength * max(bassOrigin, detail, traveling) * fadeAtTop)))
            }
            let visible = (values.max() ?? 0) > 0.003
            for panel in sidePanels {
                if visible { (panel.contentView as? SideGlowView)?.update(values) }
                panel.show(visible)
            }
        }

        let cornerVisible = strength * max(bass, mid, treble) > 0.006
        for panel in [leftCorner, rightCorner].compactMap({ $0 }) {
            if cornerVisible {
                (panel.contentView as? CornerGlowView)?.update(bass: bass, mid: mid, treble: treble,
                    time: now, strength: strength, reduced: reduced)
            }
            panel.show(cornerVisible)
        }
    }

    func refreshSpaces() {
        for p in [leftSide, rightSide, leftCorner, rightCorner].compactMap({ $0 }) where p.isVisible {
            p.orderFrontRegardless()
        }
    }

    func close() {
        for p in [leftSide, rightSide, leftCorner, rightCorner].compactMap({ $0 }) { p.close() }
    }
}

@MainActor
final class HarmonicController: NSObject {
    var onStatus: ((String) -> Void)?
    private var session: AudioCaptureSession?
    private var timer: Timer?
    private var displays: [CGDirectDisplayID: DisplayGlow] = [:]
    private var pulses: [AscentPulse] = []
    private var seen: UInt64 = 0
    private var bass = 0.0, mid = 0.0, treble = 0.0
    private var lastTick = 0.0
    private var enabled = false
    private var intensity = 0.25
    private var preferences = CornerPreferences()
    private var lastStatus = ""
    private var sleeping = false
    private var routeListener: AudioObjectPropertyListenerBlock?

    func configure(enabled requested: Bool, intensity value: Double, preferences: CornerPreferences) {
        let changed = requested != enabled
        enabled = requested
        intensity = value.isFinite ? min(max(value, 0), 1) : 0.25
        self.preferences = preferences
        if !enabled {
            if changed { endCapture() }
            setStatus("Off · no system audio access in use")
        } else if !sleeping {
            if changed { beginCapture() }
            if session != nil { reconcile() }
        }
    }

    private func setStatus(_ text: String) {
        guard text != lastStatus else { return }
        lastStatus = text
        onStatus?(text)
    }

    private func beginCapture() {
        guard enabled, !sleeping, session == nil else { return }
        if #available(macOS 14.2, *) {
            let source = SystemAudioTap()
            setStatus("Starting system audio…")
            do {
                try source.start()
                session = source
                seen = 0
                lastTick = ProcessInfo.processInfo.systemUptime
                reconcile()
                installRouteListener()
                let frameTimer = Timer(timeInterval: 1 / 60, target: self,
                                       selector: #selector(tick(_:)), userInfo: nil, repeats: true)
                frameTimer.tolerance = 0.003
                RunLoop.main.add(frameTimer, forMode: .common)
                timer = frameTimer
                setStatus("Waiting for audio…")
            } catch {
                source.stop()
                setStatus("\(error.localizedDescription) Toggle off/on to retry.")
            }
        } else {
            setStatus("Harmonic Ascent requires macOS 14.2 or later.")
        }
    }

    private func installRouteListener() {
        guard routeListener == nil else { return }
        var address = AudioObjectPropertyAddress(mSelector: kAudioHardwarePropertyDefaultOutputDevice,
            mScope: kAudioObjectPropertyScopeGlobal, mElement: kAudioObjectPropertyElementMain)
        let block: AudioObjectPropertyListenerBlock = { [weak self] _, _ in
            DispatchQueue.main.async {
                guard let self, self.enabled, !self.sleeping else { return }
                self.endCapture()
                self.beginCapture()
            }
        }
        if AudioObjectAddPropertyListenerBlock(AudioObjectID(kAudioObjectSystemObject),
                                              &address, DispatchQueue.main, block) == noErr {
            routeListener = block
        }
    }

    private func removeRouteListener() {
        guard let block = routeListener else { return }
        var address = AudioObjectPropertyAddress(mSelector: kAudioHardwarePropertyDefaultOutputDevice,
            mScope: kAudioObjectPropertyScopeGlobal, mElement: kAudioObjectPropertyElementMain)
        _ = AudioObjectRemovePropertyListenerBlock(AudioObjectID(kAudioObjectSystemObject),
                                                  &address, DispatchQueue.main, block)
        routeListener = nil
    }

    func reconcile() {
        guard enabled, session != nil, !sleeping else { return }
        var desired: [CGDirectDisplayID: AscentGeometry] = [:]
        for screen in NSScreen.screens {
            guard let number = screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? NSNumber else { continue }
            let id = CGDirectDisplayID(number.uint32Value)
            if !preferences.externalDisplays && CGDisplayIsBuiltin(id) == 0 { continue }
            desired[id] = AscentGeometry(screen: screen.frame, preferences: preferences)
        }
        for id in Array(displays.keys) where desired[id] == nil {
            displays.removeValue(forKey: id)?.close()
        }
        for (id, geometry) in desired where displays[id]?.geometry != geometry {
            displays.removeValue(forKey: id)?.close()
            displays[id] = DisplayGlow(geometry: geometry)
        }
    }

    func refreshSpaces() {
        reconcile()
        for display in displays.values { display.refreshSpaces() }
    }

    func sleep() {
        sleeping = true
        endCapture()
        if enabled { setStatus("Paused while Mac sleeps") }
    }

    func wake() {
        sleeping = false
        if enabled { beginCapture() }
    }

    func stop() {
        enabled = false
        endCapture()
    }

    private func endCapture() {
        timer?.invalidate()
        timer = nil
        removeRouteListener()
        session?.stop()
        session = nil
        for display in displays.values { display.close() }
        displays.removeAll()
        pulses.removeAll()
        bass = 0; mid = 0; treble = 0
        seen = 0
    }

    @objc private func tick(_ timer: Timer) {
        guard let session else { return }
        let now = ProcessInfo.processInfo.systemUptime
        let dt = min(max(now - lastTick, 0), 0.20)
        lastTick = now
        let reading = session.read()
        let fresh = now - reading.timestamp < 0.30
        let active = fresh && reading.rms > 0.0008
        let reduced = NSWorkspace.shared.accessibilityDisplayShouldReduceMotion

        // A stalled/muted/protected audio stream is silence, not a reason to
        // animate from fabricated data. Let previous pulses decay naturally.
        let decay = exp(-dt / 0.15)
        bass = active ? reading.bass : bass * decay
        mid = active ? reading.mid : mid * decay
        treble = active ? reading.treble : treble * decay
        if active && reading.serial != seen {
            seen = reading.serial
            if !reduced && reading.serial != 0 {
                pulses.append(AscentPulse(birth: now, impact: reading.impact))
                if pulses.count > 6 { pulses.removeFirst(pulses.count - 6) }
            }
        }
        pulses.removeAll { now - $0.birth >= $0.duration }
        if reduced { pulses.removeAll() }
        for display in displays.values {
            display.update(pulses: pulses, bass: bass, mid: mid, treble: treble, now: now,
                           intensity: intensity, reduced: reduced)
        }
        if active { setStatus("Live · system audio") }
        else { setStatus("Waiting for audio · play music or check permission") }
    }
}

enum AscentGeometryTests {
    static func run() -> Bool {
        let screen = CGRect(x: -1440, y: -120, width: 1440, height: 900)
        let g = AscentGeometry(screen: screen, preferences: CornerPreferences())
        let left = g.sideFrame(right: false), right = g.sideFrame(right: true)
        let checks: [(Bool, String)] = [
            (left.width == 3 && right.width == 3, "side glow never wider than 3 pt"),
            (left.minX == screen.minX && right.maxX == screen.maxX, "strips at physical edges"),
            (left.maxY <= screen.maxY - 28, "top edge remains untouched"),
            (left.minY == screen.minY + 17, "ascent follows calibrated radius"),
            (g.cornerFrame(right: false).width < 40, "short bottom corner region only")
        ]
        var ok = true
        for (result, name) in checks {
            print("\(result ? "PASS" : "FAIL"): \(name)")
            ok = ok && result
        }
        return ok
    }
}
