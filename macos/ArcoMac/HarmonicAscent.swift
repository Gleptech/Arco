import AppKit
import CoreGraphics
import CoreAudio

enum HarmonicPosition: String, CaseIterable, Identifiable, Hashable {
    case bottom = "Bottom"
    case top = "Top"
    var id: Self { self }
    var isTop: Bool { self == .top }
}

struct HarmonicStyle: Equatable {
    static let defaultBloom = 7.0
    static let defaultInset = 2.0
    var position: HarmonicPosition = .bottom
    var inset: Double = HarmonicStyle.defaultInset
    var bloom: Double = HarmonicStyle.defaultBloom

    var normalized: HarmonicStyle {
        var value = self
        value.inset = inset.isFinite ? min(12, max(0, inset)) : Self.defaultInset
        value.bloom = bloom.isFinite ? min(12, max(2, bloom)) : Self.defaultBloom
        return value
    }
}

struct AscentGeometry: Equatable {
    let screen: CGRect
    let style: HarmonicStyle
    let radius: CGFloat
    let farClearance: CGFloat

    init(screen: CGRect, preferences: CornerPreferences,
         style requested: HarmonicStyle = HarmonicStyle(), builtIn: Bool = true) {
        self.screen = screen
        style = requested.normalized
        let bottom = preferences.enabled ? CGFloat(preferences.bottom) : 0
        let configuredTop = preferences.enabled ? CGFloat(preferences.top) : 0
        // Native top corners on built-in screens already have curvature; use
        // the calibrated lower radius when the software top mask is disabled.
        let top = configuredTop > 0 ? configuredTop : (builtIn ? CGFloat(preferences.bottom) : 0)
        let anchorRadius = style.position.isTop ? top : bottom
        let minimum = CGFloat(style.inset + style.bloom + 1)
        radius = min(screen.width / 2, screen.height / 2, max(anchorRadius, minimum))
        let opposingRadius = style.position.isTop ? bottom : top
        let clearance: CGFloat = style.position.isTop ? 18 : 28
        farClearance = min(screen.height / 3, max(clearance, opposingRadius + 5))
    }

    var isTop: Bool { style.position.isTop }
    var width: CGFloat { CGFloat(style.bloom) }
    var inset: CGFloat { CGFloat(style.inset) }
    var centerOffset: CGFloat { inset + width / 2 }

    func sideFrame(right: Bool) -> CGRect {
        let x = right ? screen.maxX - inset - width : screen.minX + inset
        let y = isTop ? screen.minY + farClearance : screen.minY + radius
        return CGRect(x: x, y: y, width: width,
                      height: max(0, screen.height - radius - farClearance))
    }

    func cornerFrame(right: Bool) -> CGRect {
        let w = min(radius + 18 + width / 2, screen.width / 2)
        return CGRect(x: right ? screen.maxX - w : screen.minX,
                      y: isTop ? screen.maxY - radius : screen.minY,
                      width: w, height: radius)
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
    private var topOrigin: Bool
    private var inset: CGFloat
    private var values: [CGFloat] = []
    override var isOpaque: Bool { false }

    init(frame: CGRect, right: Bool, geometry: AscentGeometry) {
        self.right = right
        topOrigin = geometry.isTop
        inset = geometry.inset
        super.init(frame: CGRect(origin: .zero, size: frame.size))
        autoresizingMask = [.width, .height]
    }
    required init?(coder: NSCoder) { return nil }

    func configure(_ geometry: AscentGeometry) {
        topOrigin = geometry.isTop
        inset = geometry.inset
        needsDisplay = true
    }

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
            components.append(min(max(opacity, 0), 0.85))
        }
        let space = CGColorSpaceCreateDeviceGray()
        guard let gradient = CGGradient(colorSpace: space, colorComponents: components,
                                        locations: nil, count: values.count) else { return }

        // Multiply the lengthwise audio envelope by a continuous widthwise
        // alpha gradient. A transparent border on either side of an inset
        // strip avoids a visible hard seam. The panel bounds cap the bloom.
        let profile: [CGFloat] = inset > 0
            ? [1, 0, 1, 0.55, 1, 1, 1, 0.36, 1, 0]
            : [1, 0.90, 1, 1, 1, 0.68, 1, 0.24, 1, 0]
        guard let cross = CGGradient(colorSpace: space, colorComponents: profile,
                                     locations: [0, 0.23, 0.48, 0.76, 1], count: 5) else { return }
        let start = CGPoint(x: bounds.midX, y: topOrigin ? bounds.maxY : bounds.minY)
        let end = CGPoint(x: bounds.midX, y: topOrigin ? bounds.minY : bounds.maxY)
        let outer = CGPoint(x: right ? bounds.maxX : bounds.minX, y: bounds.midY)
        let inner = CGPoint(x: right ? bounds.minX : bounds.maxX, y: bounds.midY)
        ctx.saveGState()
        ctx.beginTransparencyLayer(auxiliaryInfo: nil)
        ctx.drawLinearGradient(gradient, start: start, end: end, options: [])
        ctx.setBlendMode(.destinationIn)
        ctx.drawLinearGradient(cross, start: outer, end: inner, options: [])
        ctx.setBlendMode(.normal)
        ctx.endTransparencyLayer()
        ctx.restoreGState()
    }
}

@MainActor
private final class CornerGlowView: NSView {
    let right: Bool
    private var geometry: AscentGeometry
    private var bass = 0.0
    private var mid = 0.0
    private var treble = 0.0
    private var time = 0.0
    private var strength = 0.0
    private var reduced = false
    override var isOpaque: Bool { false }

    init(frame: CGRect, geometry: AscentGeometry, right: Bool) {
        self.geometry = geometry
        self.right = right
        super.init(frame: CGRect(origin: .zero, size: frame.size))
        autoresizingMask = [.width, .height]
    }
    required init?(coder: NSCoder) { return nil }

    func configure(_ geometry: AscentGeometry) {
        self.geometry = geometry
        needsDisplay = true
    }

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
        let r = max(0, geometry.radius)
        let inside = geometry.centerOffset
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
        let power = min(0.78, strength * max(bass * 0.65, mid * 0.94, treble * 0.58))
        guard power > 0.002 else { return }

        ctx.saveGState()
        defer { ctx.restoreGState() }
        if right {
            ctx.translateBy(x: bounds.width, y: 0)
            ctx.scaleBy(x: -1, y: 1)
        }
        if geometry.isTop {
            ctx.translateBy(x: 0, y: bounds.height)
            ctx.scaleBy(x: 1, y: -1)
        }
        let contour = CGMutablePath()
        contour.move(to: point(0))
        for i in 1...48 { contour.addLine(to: point(CGFloat(i) / 48)) }

        // The curve is a narrow stroke plus an opacity gradient along its
        // short horizontal tail. All highlights are clipped to that stroke.
        let space = CGColorSpaceCreateDeviceGray()
        let colors: [CGFloat] = [1, CGFloat(power), 1, CGFloat(power * 0.82), 1, 0]
        if let gradient = CGGradient(colorSpace: space, colorComponents: colors,
                                     locations: [0, 0.65, 1], count: 3) {
            // Closely-spaced opacity layers soften the cross-curve falloff;
            // the outermost layer is faint, and the center stays diffuse.
            let widths: [CGFloat] = [1, 0.84, 0.67, 0.50, 0.33, 0.17].map { $0 * geometry.width }
            let alphas: [CGFloat] = [0.06, 0.10, 0.16, 0.23, 0.29, 0.36]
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
                    end: CGPoint(x: min(bounds.maxX, max(geometry.centerOffset, geometry.radius) + 14), y: 0), options: [.drawsBeforeStartLocation])
                ctx.restoreGState()
            }
        }

        // Mids and treble animate within the corner only. Bass has no
        // horizontal traveling pulse; that lives solely in the side strip.
        if !reduced {
            ctx.saveGState()
            ctx.addPath(contour)
            ctx.setLineWidth(geometry.width)
            ctx.setLineCap(.round)
            ctx.setLineJoin(.round)
            ctx.replacePathWithStrokedPath()
            ctx.clip()
            for (level, speed, spread) in [(mid, 2.1, 8.0), (treble, 5.1, 4.0)] {
                let phase = 0.22 + 0.22 * sin(time * speed + (right ? 0.4 : 0))
                let center = point(CGFloat(phase))
                let opacity = CGFloat(min(0.38, level * strength * 0.32))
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
    private(set) var geometry: AscentGeometry
    private var leftSide: GlowPanel?
    private var rightSide: GlowPanel?
    private var leftCorner: GlowPanel?
    private var rightCorner: GlowPanel?

    init(geometry: AscentGeometry) {
        self.geometry = geometry
        configure(geometry)
    }

    func configure(_ geometry: AscentGeometry) {
        self.geometry = geometry
        for right in [false, true] {
            let sideFrame = geometry.sideFrame(right: right)
            var side = right ? rightSide : leftSide
            if sideFrame.isEmpty {
                side?.close()
                side = nil
            } else if let panel = side {
                (panel.contentView as? SideGlowView)?.configure(geometry)
                if panel.frame != sideFrame { panel.setFrame(sideFrame, display: true) }
            } else {
                side = GlowPanel(frame: sideFrame, view: SideGlowView(frame: sideFrame, right: right, geometry: geometry))
            }
            if right { rightSide = side } else { leftSide = side }

            let cornerFrame = geometry.cornerFrame(right: right)
            var corner = right ? rightCorner : leftCorner
            if cornerFrame.isEmpty {
                corner?.close()
                corner = nil
            } else if let panel = corner {
                (panel.contentView as? CornerGlowView)?.configure(geometry)
                if panel.frame != cornerFrame { panel.setFrame(cornerFrame, display: true) }
            } else {
                corner = GlowPanel(frame: cornerFrame, view: CornerGlowView(frame: cornerFrame, geometry: geometry, right: right))
            }
            if right { rightCorner = corner } else { leftCorner = corner }
        }
    }

    func update(pulses: [AscentPulse], bass: Double, mid: Double, treble: Double,
                now: Double, intensity: Double, reduced: Bool) {
        let height = Double(geometry.sideFrame(right: false).height)
        let strength = min(0.85, intensity * 1.35)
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
                let fade = pow(max(0, 1 - y / 85), 2)
                let bassOrigin = bass * 0.30 * pow(max(0, 1 - y / 26), 2)
                let midMovement = reduced ? 0.5 : 0.5 + 0.5 * sin(y * 0.19 - now * 4.0)
                let highMovement = reduced ? 0.5 : 0.5 + 0.5 * sin(y * 0.43 - now * 8.5)
                let detail = fade * (mid * (0.32 + 0.22 * midMovement) + treble * (0.12 + 0.21 * highMovement))
                var traveling = 0.0
                if !reduced {
                    // Maximum, never additive, so successive hits cannot turn
                    // the whole edge into a bright static white strip.
                    for pulse in pulses {
                        traveling = max(traveling, pulse.value(at: p, now: now))
                    }
                }
                let fadeAtEnd = min(1, max(0, (1 - p) * 14))
                values.append(CGFloat(min(0.85, strength * max(bassOrigin, detail, traveling) * fadeAtEnd)))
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
    private var intensity = 0.40
    private var style = HarmonicStyle()
    private var preferences = CornerPreferences()
    private var lastStatus = ""
    private var sleeping = false
    private var routeListener: AudioObjectPropertyListenerBlock?

    func configure(enabled requested: Bool, intensity value: Double, style requestedStyle: HarmonicStyle,
                   preferences: CornerPreferences) {
        let changed = requested != enabled
        enabled = requested
        intensity = value.isFinite ? min(max(value, 0), 1) : 0.40
        let newStyle = requestedStyle.normalized
        if style.position != newStyle.position { pulses.removeAll() }
        style = newStyle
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
            desired[id] = AscentGeometry(screen: screen.frame, preferences: preferences, style: style,
                                          builtIn: CGDisplayIsBuiltin(id) != 0)
        }
        for id in Array(displays.keys) where desired[id] == nil {
            displays.removeValue(forKey: id)?.close()
        }
        for (id, geometry) in desired where displays[id]?.geometry != geometry {
            if let existing = displays[id] {
                existing.configure(geometry)
            } else {
                displays[id] = DisplayGlow(geometry: geometry)
            }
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
        let preferences = CornerPreferences()
        let g = AscentGeometry(screen: screen, preferences: preferences)
        let left = g.sideFrame(right: false), right = g.sideFrame(right: true)
        let old = AscentGeometry(screen: screen, preferences: preferences,
                                 style: HarmonicStyle(position: .bottom, inset: 0, bloom: 3))
        let top = AscentGeometry(screen: screen, preferences: preferences,
                                 style: HarmonicStyle(position: .top, inset: 4, bloom: 10))
        let clamped = HarmonicStyle(position: .bottom, inset: 100, bloom: 50).normalized
        let checks: [(Bool, String)] = [
            (left.width == 7 && right.width == 7, "adjustable default bloom is 7 pt"),
            (left.minX == screen.minX + 2 && right.maxX == screen.maxX - 2, "symmetric edge offsets"),
            (left.maxY <= screen.maxY - 28, "opposite top edge remains untouched"),
            (left.minY == screen.minY + 17, "bottom ascent follows calibrated radius"),
            (g.cornerFrame(right: false).width < 42, "short corner tail only"),
            (old.sideFrame(right: false).minX == screen.minX && old.width == 3, "original edge placement selectable"),
            (top.cornerFrame(right: false).maxY == screen.maxY, "top origin anchored to display"),
            (top.sideFrame(right: false).maxY == screen.maxY - top.radius, "top-origin side begins at curve"),
            (top.sideFrame(right: false).minY >= screen.minY + 18, "top origin stops before opposite corner"),
            (clamped.inset == 12 && clamped.bloom == 12, "bounded inset and bloom"),
            (top.sideFrame(right: true).maxX == screen.maxX - 4, "mirrored top right offset")
        ]
        var ok = true
        for (result, name) in checks {
            print("\(result ? "PASS" : "FAIL"): \(name)")
            ok = ok && result
        }
        return ok
    }
}
