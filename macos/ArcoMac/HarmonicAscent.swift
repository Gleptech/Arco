import AppKit
import CoreGraphics
import CoreAudio

enum HarmonicPosition: String, CaseIterable, Identifiable, Hashable {
    case bottom = "Bottom"
    case top = "Top"
    var id: Self { self }
    var isTop: Bool { self == .top }
}

enum HarmonicBassTravel: String, CaseIterable, Identifiable, Hashable {
    case sides = "Sides"
    case across = "Across"
    case both = "Both"
    var id: Self { self }
    var vertical: Bool { self != .across }
    var horizontal: Bool { self != .sides }
}

struct HarmonicStyle: Equatable {
    static let defaultBloom = 7.0
    static let defaultInset = 2.0
    var position: HarmonicPosition = .bottom
    var inset: Double = HarmonicStyle.defaultInset
    var bloom: Double = HarmonicStyle.defaultBloom
    var bassTravel: HarmonicBassTravel = .both

    var normalized: HarmonicStyle {
        var value = self
        value.inset = inset.isFinite ? min(12, max(0, inset)) : Self.defaultInset
        value.bloom = bloom.isFinite ? min(12, max(2, bloom)) : Self.defaultBloom
        return value
    }
}

/// All five tiny windows sample a single, continuous analytical contour.
/// No composited blur rectangles, disconnected strokes or overlapping joins.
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
        let top = configuredTop > 0 ? configuredTop : (builtIn ? CGFloat(preferences.bottom) : 0)
        let anchorRadius = style.position.isTop ? top : bottom
        let minimum = CGFloat(style.inset + style.bloom + 1)
        radius = min(screen.width / 2, screen.height / 2, max(anchorRadius, minimum))
        let opposingRadius = style.position.isTop ? bottom : top
        farClearance = min(screen.height / 3, max(style.position.isTop ? 18 : 28, opposingRadius + 5))
    }

    var isTop: Bool { style.position.isTop }
    var width: CGFloat { CGFloat(style.bloom) }
    var inset: CGFloat { CGFloat(style.inset) }
    var centerOffset: CGFloat { inset + width / 2 }
    var curveRadius: CGFloat { max(0.01, radius - centerOffset) }
    var halfArc: CGFloat { curveRadius * .pi / 4 }
    var horizontalLength: CGFloat { max(1, halfArc + screen.width / 2 - radius) }
    var verticalLength: CGFloat { max(1, halfArc + sideFrame(right: false).height) }
    var sampleCount: Int { max(2, Int(ceil(horizontalLength + verticalLength)) + 1) }

    func sideFrame(right: Bool) -> CGRect {
        let x = right ? screen.maxX - inset - width : screen.minX + inset
        let y = isTop ? screen.minY + farClearance : screen.minY + radius
        return CGRect(x: x, y: y, width: width,
                      height: max(0, screen.height - radius - farClearance))
    }

    func cornerFrame(right: Bool) -> CGRect {
        CGRect(x: right ? screen.maxX - radius : screen.minX,
               y: isTop ? screen.maxY - radius : screen.minY,
               width: radius, height: radius)
    }

    func acrossFrame() -> CGRect {
        CGRect(x: screen.minX + radius, y: isTop ? screen.maxY - inset - width : screen.minY + inset,
               width: max(0, screen.width - 2 * radius), height: width)
    }

    /// Signed distance along the contour, 0 at the middle of each curve.
    /// Positive goes along the side, negative goes across the anchor edge.
    /// Adjacent windows use exactly the same global-coordinate formula.
    func sample(global point: CGPoint) -> (distance: CGFloat, opacity: CGFloat)? {
        let localX = point.x - screen.minX
        let x = min(localX, screen.width - localX)
        let y = isTop ? screen.maxY - point.y : point.y - screen.minY
        let d: CGFloat
        let s: CGFloat
        if x < radius && y < radius {
            let rx = radius - x, ry = radius - y
            d = abs(hypot(rx, ry) - curveRadius)
            s = (.pi / 4 - atan2(ry, rx)) * curveRadius
        } else if y >= radius && x <= centerOffset + width / 2 {
            d = abs(x - centerOffset)
            s = halfArc + y - radius
        } else if x >= radius && y <= centerOffset + width / 2 {
            d = abs(y - centerOffset)
            s = -halfArc - (x - radius)
        } else {
            return nil
        }
        let u = d / (width / 2)
        guard u < 1 else { return nil }
        // Compact, differentiable white bloom with zero energy at its limit.
        // The curve/straight joins share the same signed-distance field.
        let profile = pow(max(0, 1 - u * u), 1.65)
        return (min(verticalLength, max(-horizontalLength, s)), profile)
    }

    func coordinate(at index: Int) -> Double {
        Double(-horizontalLength + CGFloat(index) * (horizontalLength + verticalLength) / CGFloat(sampleCount - 1))
    }
}

private enum EdgeTile: CaseIterable, Hashable {
    case leftSide, rightSide, leftCorner, rightCorner, across

    func frame(_ g: AscentGeometry) -> CGRect {
        switch self {
        case .leftSide: return g.sideFrame(right: false)
        case .rightSide: return g.sideFrame(right: true)
        case .leftCorner: return g.cornerFrame(right: false)
        case .rightCorner: return g.cornerFrame(right: true)
        case .across: return g.acrossFrame()
        }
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
private final class HarmonicTileView: NSView {
    private struct Pixel {
        var index = 0
        var fraction: Float = 0
        var opacity: Float = 0
    }
    private let tile: EdgeTile
    private var geometry: AscentGeometry
    private var lookup: [Pixel] = []
    private var pixelWidth = 0
    private var pixelHeight = 0
    private var pixels: [UInt8] = []
    private var values: [Float] = []
    private var backingScale: CGFloat = 0
    private let colorSpace = CGColorSpaceCreateDeviceRGB()
    override var isOpaque: Bool { false }

    init(tile: EdgeTile, geometry: AscentGeometry) {
        self.tile = tile
        self.geometry = geometry
        super.init(frame: CGRect(origin: .zero, size: tile.frame(geometry).size))
        autoresizingMask = [.width, .height]
    }
    required init?(coder: NSCoder) { return nil }

    func configure(_ geometry: AscentGeometry) {
        self.geometry = geometry
        lookup.removeAll()
        values.removeAll()
        needsDisplay = true
    }

    override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        lookup.removeAll()
        needsDisplay = true
    }

    func update(_ levels: [Float]) {
        values = levels
        needsDisplay = true
    }

    private func rebuild(scale: CGFloat) {
        let frame = tile.frame(geometry)
        pixelWidth = max(1, Int((bounds.width * scale).rounded()))
        pixelHeight = max(1, Int((bounds.height * scale).rounded()))
        backingScale = scale
        guard pixelWidth * pixelHeight < 1_500_000 else { lookup = []; pixels = []; return }
        lookup = Array(repeating: Pixel(), count: pixelWidth * pixelHeight)
        pixels = Array(repeating: 0, count: pixelWidth * pixelHeight * 4)
        let kernelScale = CGFloat(geometry.sampleCount - 1) / (geometry.horizontalLength + geometry.verticalLength)
        let dx = frame.width / CGFloat(pixelWidth)
        let dy = frame.height / CGFloat(pixelHeight)
        for row in 0..<pixelHeight {
            let y = frame.maxY - (CGFloat(row) + 0.5) * dy
            for column in 0..<pixelWidth {
                let x = frame.minX + (CGFloat(column) + 0.5) * dx
                guard let p = geometry.sample(global: CGPoint(x: x, y: y)) else { continue }
                let location = (p.distance + geometry.horizontalLength) * kernelScale
                let i = min(geometry.sampleCount - 2, max(0, Int(floor(location))))
                lookup[row * pixelWidth + column] = Pixel(index: i,
                    fraction: Float(min(1, max(0, location - CGFloat(i)))), opacity: Float(p.opacity))
            }
        }
    }

    override func draw(_ dirtyRect: NSRect) {
        guard let ctx = NSGraphicsContext.current?.cgContext else { return }
        ctx.clear(bounds)
        guard values.count == geometry.sampleCount, bounds.width > 0, bounds.height > 0 else { return }
        let scale = window?.backingScaleFactor ?? 1
        if lookup.isEmpty || scale != backingScale ||
            pixelWidth != Int((bounds.width * scale).rounded()) ||
            pixelHeight != Int((bounds.height * scale).rounded()) {
            rebuild(scale: scale)
        }
        guard !lookup.isEmpty else { return }
        // Render at backing-pixel resolution; interpolate scalar opacity rather
        // than scaling a low-resolution image. All channels are premultiplied white.
        for (i, p) in lookup.enumerated() {
            let j = i * 4
            if p.opacity <= 0 {
                pixels[j] = 0; pixels[j+1] = 0; pixels[j+2] = 0; pixels[j+3] = 0
                continue
            }
            let v = values[p.index] + (values[p.index + 1] - values[p.index]) * p.fraction
            let a = UInt8(min(255, max(0, (v * p.opacity * 255).rounded())))
            pixels[j] = a; pixels[j+1] = a; pixels[j+2] = a; pixels[j+3] = a
        }
        let data = Data(pixels)
        guard let provider = CGDataProvider(data: data as CFData),
              let image = CGImage(width: pixelWidth, height: pixelHeight,
                    bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: pixelWidth * 4,
                    space: colorSpace,
                    bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue).union(.byteOrder32Big),
                    provider: provider, decode: nil, shouldInterpolate: false,
                    intent: .defaultIntent) else { return }
        ctx.interpolationQuality = .none
        ctx.draw(image, in: bounds)
    }
}

@MainActor
private final class DisplayGlow {
    private(set) var geometry: AscentGeometry
    private var panels: [EdgeTile: GlowPanel] = [:]

    init(geometry: AscentGeometry) {
        self.geometry = geometry
        configure(geometry)
    }

    func configure(_ geometry: AscentGeometry) {
        self.geometry = geometry
        for tile in EdgeTile.allCases {
            let frame = tile.frame(geometry)
            if frame.isEmpty {
                panels.removeValue(forKey: tile)?.close()
            } else if let panel = panels[tile] {
                (panel.contentView as? HarmonicTileView)?.configure(geometry)
                if panel.frame != frame { panel.setFrame(frame, display: true) }
            } else {
                panels[tile] = GlowPanel(frame: frame, view: HarmonicTileView(tile: tile, geometry: geometry))
            }
        }
    }

    func update(pulses: [AscentPulse], bass: Double, mid: Double, treble: Double,
                now: Double, intensity: Double, reduced: Bool,
                intelligence: HarmonicIntelligenceMotion, mix: Double,
                tuning: IntelligenceTuning, sideReach: Double) {
        let strength = min(0.88, intensity * 1.50)
        if strength == 0 || (pulses.isEmpty && (mix < 0.001 || intelligence.waves.isEmpty) && max(bass, mid, treble, intelligence.sustain) < 0.003) {
            for panel in panels.values { panel.show(false) }
            return
        }
        var values = [Float]()
        values.reserveCapacity(geometry.sampleCount)
        var sideMax: Float = 0, cornerMax: Float = 0, acrossMax: Float = 0
        let halfArc = Double(geometry.halfArc)
        let acrossEnabled = geometry.style.bassTravel.horizontal
        let sideEnabled = geometry.style.bassTravel.vertical
        let horizontalLength = Double(geometry.horizontalLength)
        let verticalLength = Double(geometry.verticalLength)
        // Prepare time-dependent values once per frame, not for every pixel.
        let acrossWaves = mix < 0.999 && acrossEnabled && !reduced ? pulses.compactMap { $0.acrossWave(now: now) } : []
        let adaptiveFields = mix > 0.001 && !reduced ? intelligence.waves.map { $0.field } : []
        let sideLimit = halfArc + max(0, verticalLength - halfArc) * sideReach
        let fadeLength = min(55, max(12, sideLimit * 0.24))
        for index in 0..<geometry.sampleCount {
            let s = geometry.coordinate(at: index)
            let distance = abs(s)
            let fromCenter = (s + horizontalLength) / horizontalLength
            let sidePosition = min(1, distance / verticalLength)
            let directionEnabled = s >= 0 ? sideEnabled : acrossEnabled

            // Sustained low frequencies stay at the origin of the selected path.
            let cornerBass = sideEnabled ? bass * 0.59 * exp(-pow(distance / 39, 2)) : 0
            let centerBass = acrossEnabled ? bass * 0.22 * exp(-pow((s + horizontalLength) / 48, 2)) : 0
            let localFade = pow(max(0, 1 - distance / 88), 2)
            let midWave = reduced ? 0.55 : 0.55 + 0.45 * sin(s * 0.17 - now * 4)
            let highWave = reduced ? 0.50 : 0.50 + 0.50 * sin(s * 0.40 - now * 8.2)
            let detail = localFade * max(mid * (0.29 + 0.32 * midWave),
                                             treble * (0.10 + 0.29 * highWave))
            // Across wraps around the rounded corner, then feather-fades in
            // the first few points of the side. No clip at the curve midpoint.
            let cornerExit = 1 - AcrossWave.ease((s - halfArc) / 32)
            var across = 0.0
            for wave in acrossWaves {
                across = max(across, wave.value(at: fromCenter) * cornerExit)
            }
            let farFade = AcrossWave.ease((1 - sidePosition) * 14)
            let sideEntry = 1 - AcrossWave.ease(-s / max(12, halfArc + 10))
            var side = 0.0
            if mix < 0.999 && !reduced && sideEnabled && sideEntry > 0 {
                for pulse in pulses {
                    side = max(side, pulse.value(at: max(0, s) / verticalLength, now: now))
                }
                side *= sideEntry * farFade
            }
            // Local details remain softly attached to the chosen corners.
            let allow = directionEnabled ? 1.0 : 1 - AcrossWave.ease(distance / max(1, halfArc + 10))
            let localLevel = max(cornerBass * sideEntry, detail * allow) * (s >= 0 ? farFade : 1)
            let legacy = max(localLevel, centerBass, across, side)
            // Intelligence stays on the same signed-distance field. Only
            // longitudinal energy changes; bloom/inset never grow inward.
            var adaptive = 0.0
            if mix > 0.001 {
                let exit = AcrossWave.ease((sideLimit - s) / fadeLength)
                var waveLevel = 0.0
                for field in adaptiveFields {
                    waveLevel = max(waveLevel, field.value(at: fromCenter) * exit)
                }
                let center = intelligence.sustain * 0.16 * exp(-pow((s + horizontalLength) / 54, 2))
                // Real mid/treble envelopes, localized; no synthetic oscillators.
                let texture = localFade * max(mid * 0.19, treble * 0.12) * exit
                adaptive = max(waveLevel, center, texture) * tuning.profile.brightness
            }
            let level = Float(min(0.88, strength * (legacy * (1 - mix) + adaptive * mix)))
            values.append(level)
            if s > halfArc { sideMax = max(sideMax, level) }
            else if s < -halfArc { acrossMax = max(acrossMax, level) }
            else { cornerMax = max(cornerMax, level) }
        }
        for (tile, panel) in panels {
            let visible: Bool
            switch tile {
            case .leftSide, .rightSide: visible = sideMax > 0.002
            case .leftCorner, .rightCorner: visible = cornerMax > 0.002
            case .across: visible = acrossMax > 0.002
            }
            if visible { (panel.contentView as? HarmonicTileView)?.update(values) }
            panel.show(visible)
        }
    }

    func refreshSpaces() {
        for p in panels.values where p.isVisible { p.orderFrontRegardless() }
    }

    func close() { for p in panels.values { p.close() }; panels.removeAll() }
}

@MainActor
final class HarmonicController: NSObject {
    var onStatus: ((String) -> Void)?
    private var session: AudioCaptureSession?
    private var timer: Timer?
    private var displays: [CGDirectDisplayID: DisplayGlow] = [:]
    private var pulses: [AscentPulse] = []
    private var seen: UInt64 = 0
    private var adaptiveSeen: UInt64 = 0
    private var intelligence = HarmonicIntelligenceMotion()
    private var mode: HarmonicMode = .ascent
    private var tuning = IntelligenceTuning()
    private var modeMix = 0.0
    private var sideReach = 0.75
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
                   preferences: CornerPreferences, mode requestedMode: HarmonicMode,
                   tuning requestedTuning: IntelligenceTuning) {
        let changed = requested != enabled
        enabled = requested
        intensity = value.isFinite ? min(max(value, 0), 1) : 0.40
        let newStyle = requestedStyle.normalized
        if style.position != newStyle.position || style.bassTravel != newStyle.bassTravel { pulses.removeAll() }
        mode = requestedMode
        tuning = requestedTuning.normalized
        // While off, adopt the selected settings without a startup flash.
        if changed { modeMix = mode == .intelligence ? 1 : 0; sideReach = tuning.sideReach }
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
                adaptiveSeen = 0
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
        intelligence = HarmonicIntelligenceMotion()
        adaptiveSeen = 0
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
            }
        }
        var adaptiveHit: Double? = nil
        if active && reading.adaptiveSerial != adaptiveSeen {
            adaptiveSeen = reading.adaptiveSerial
            if adaptiveSeen != 0 { adaptiveHit = reading.adaptiveImpact }
        }
        intelligence.advance(dt: dt, bass: active ? reading.adaptiveBass : 0,
                             impact: adaptiveHit, tuning: tuning, reduced: reduced)
        let targetMix: Double = mode == .intelligence ? 1 : 0
        modeMix = reduced ? targetMix : modeMix + (targetMix - modeMix) * (1 - exp(-dt / 0.095))
        if abs(modeMix - targetMix) < 0.001 { modeMix = targetMix }
        sideReach += (tuning.sideReach - sideReach) * (1 - exp(-dt / 0.12))
        pulses.removeAll { now - $0.birth >= $0.lifetime }
        if reduced { pulses.removeAll() }
        for display in displays.values {
            display.update(pulses: pulses, bass: bass, mid: mid, treble: treble, now: now,
                           intensity: intensity, reduced: reduced, intelligence: intelligence,
                           mix: modeMix, tuning: tuning, sideReach: sideReach)
        }
        if active { setStatus("Live · system audio") }
        else { setStatus("Waiting for audio · play music or check permission") }
    }
}


enum AscentGeometryTests {
    static func run() -> Bool {
        let screen = CGRect(x: -1440, y: -120, width: 1440, height: 900)
        let prefs = CornerPreferences()
        let g = AscentGeometry(screen: screen, preferences: prefs)
        let left = g.sideFrame(right: false), right = g.sideFrame(right: true)
        let inset = g.centerOffset
        let nearCurve = g.sample(global: CGPoint(x: screen.minX + inset, y: screen.minY + g.radius - 0.001))
        let nearSide = g.sample(global: CGPoint(x: screen.minX + inset, y: screen.minY + g.radius + 0.001))
        let nearHorizontal = g.sample(global: CGPoint(x: screen.minX + g.radius + 0.001, y: screen.minY + inset))
        let nearCurveBottom = g.sample(global: CGPoint(x: screen.minX + g.radius - 0.001, y: screen.minY + inset))
        let top = AscentGeometry(screen: screen, preferences: prefs,
                      style: HarmonicStyle(position: .top, inset: 4, bloom: 10))
        let old = AscentGeometry(screen: screen, preferences: prefs,
                      style: HarmonicStyle(position: .bottom, inset: 0, bloom: 3))
        let checks: [(Bool, String)] = [
            (left.width == 7 && right.width == 7, "7 pt default bloom"),
            (left.minX == screen.minX + 2 && right.maxX == screen.maxX - 2, "symmetric inset"),
            (left.maxY <= screen.maxY - 28, "opposite edge remains untouched"),
            (g.acrossFrame().minX == screen.minX + g.radius, "bottom traveling strip starts at radius"),
            (g.acrossFrame().maxX == screen.maxX - g.radius, "bottom traveling strip meets both curves"),
            (abs((nearCurve?.distance ?? -1000) - (nearSide?.distance ?? 1000)) < 0.01, "continuous side distance at join"),
            (abs((nearCurve?.opacity ?? -1) - (nearSide?.opacity ?? 1)) < 0.01, "continuous side opacity at join"),
            (abs((nearHorizontal?.distance ?? -1000) - (nearCurveBottom?.distance ?? 1000)) < 0.01, "continuous bottom distance at join"),
            (abs((nearHorizontal?.opacity ?? -1) - (nearCurveBottom?.opacity ?? 1)) < 0.01, "continuous bottom opacity at join"),
            (top.cornerFrame(right: false).maxY == screen.maxY, "top position mirrored"),
            (old.width == 3 && old.sideFrame(right: false).minX == screen.minX, "original appearance remains selectable"),
            (HarmonicStyle(position: .bottom, inset: 100, bloom: 100).normalized.bloom == 12, "bounded bloom")
        ]
        var ok = true
        for (result, name) in checks {
            print("\(result ? "PASS" : "FAIL"): \(name)")
            ok = ok && result
        }
        return ok
    }
}
