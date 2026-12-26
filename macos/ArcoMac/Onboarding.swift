import AppKit
import SwiftUI

enum OnboardingStep: Int, CaseIterable {
    case welcome, corners, harmonic, ready
    var next: Self? { Self(rawValue: rawValue + 1) }
    var previous: Self? { Self(rawValue: rawValue - 1) }
}

enum OnboardingCompletion {
    static let key = "onboardingCompleted.v1"
    static func isComplete(_ defaults: UserDefaults = .standard) -> Bool {
        defaults.bool(forKey: key)
    }
    static func complete(_ defaults: UserDefaults = .standard) {
        defaults.set(true, forKey: key)
    }
}

private struct ArcoSetupMark: Shape {
    func path(in rect: CGRect) -> Path {
        let w = rect.width, h = rect.height
        var p = Path()
        p.move(to: CGPoint(x: w * 0.14, y: h * 0.10))
        p.addLine(to: CGPoint(x: w * 0.14, y: h * 0.63))
        p.addQuadCurve(to: CGPoint(x: w * 0.38, y: h * 0.87), control: CGPoint(x: w * 0.14, y: h * 0.87))
        p.addLine(to: CGPoint(x: w * 0.62, y: h * 0.87))
        p.addQuadCurve(to: CGPoint(x: w * 0.86, y: h * 0.63), control: CGPoint(x: w * 0.86, y: h * 0.87))
        p.addLine(to: CGPoint(x: w * 0.86, y: h * 0.10))
        return p
    }
}

private struct SetupDisplay: View {
    let bottom: Double
    let top: Double
    let enabled: Bool
    let harmonic: Bool
    let style: HarmonicStyle

    var body: some View {
        Canvas { context, size in
            let height = size.height - 12
            let width = min(size.width - 24, height * 1.88)
            let frame = CGRect(x: (size.width - width) / 2, y: 6, width: width, height: height)
            let body = Path(roundedRect: frame, cornerRadius: 13)
            context.fill(body, with: .color(Color(white: 0.065)))
            context.stroke(body, with: .color(Color(white: 0.34)), lineWidth: 1)
            let screen = frame.insetBy(dx: 6, dy: 6)
            let tr = min(28, CGFloat(enabled ? max(17, top) : 17) * 0.55)
            let br = min(28, CGFloat(enabled ? bottom : 0) * 0.55)
            let x = screen.minX, y = screen.minY, w = screen.width, h = screen.height
            var display = Path()
            display.move(to: CGPoint(x: x + tr, y: y))
            display.addLine(to: CGPoint(x: x + w - tr, y: y))
            display.addQuadCurve(to: CGPoint(x: x + w, y: y + tr), control: CGPoint(x: x + w, y: y))
            display.addLine(to: CGPoint(x: x + w, y: y + h - br))
            display.addQuadCurve(to: CGPoint(x: x + w - br, y: y + h), control: CGPoint(x: x + w, y: y + h))
            display.addLine(to: CGPoint(x: x + br, y: y + h))
            display.addQuadCurve(to: CGPoint(x: x, y: y + h - br), control: CGPoint(x: x, y: y + h))
            display.addLine(to: CGPoint(x: x, y: y + tr))
            display.addQuadCurve(to: CGPoint(x: x + tr, y: y), control: CGPoint(x: x, y: y))
            display.closeSubpath()
            context.fill(display, with: .linearGradient(
                Gradient(colors: [Color(white: 0.25), Color(white: 0.085)]),
                startPoint: screen.origin, endPoint: CGPoint(x: screen.maxX, y: screen.maxY)))
            if harmonic {
                var clipped = context
                clipped.clip(to: display)
                let a = style.normalized
                let inset = CGFloat(a.inset) * 0.55
                let stroke = CGFloat(a.bloom) * 0.55
                let radius = max(3, (a.position.isTop ? tr : br) - inset)
                for right in [false, true] {
                    func p(_ u: CGFloat, _ v: CGFloat) -> CGPoint {
                        CGPoint(x: right ? screen.maxX - inset - u : screen.minX + inset + u,
                                y: a.position.isTop ? screen.minY + inset + v : screen.maxY - inset - v)
                    }
                    var path = Path()
                    path.move(to: p(0, 64))
                    path.addLine(to: p(0, radius))
                    path.addQuadCurve(to: p(radius, 0), control: p(0, 0))
                    path.addLine(to: p(a.bassTravel.horizontal ? screen.width * 0.29 : radius + 12, 0))
                    for (scale, opacity) in [(1.0, 0.12), (0.66, 0.32), (0.32, 0.55)] {
                        clipped.stroke(path, with: .color(.white.opacity(opacity)),
                            style: StrokeStyle(lineWidth: max(0.4, stroke * CGFloat(scale)),
                                               lineCap: .round, lineJoin: .round))
                    }
                }
            }
        }
        .accessibilityHidden(true)
    }
}

@MainActor
struct OnboardingView: View {
    @ObservedObject var model: SettingsModel
    var onFinish: () -> Void
    @State private var step = OnboardingStep.welcome
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        VStack(alignment: .leading, spacing: 18) {
            HStack(spacing: 10) {
                ArcoSetupMark().stroke(.primary, style: StrokeStyle(lineWidth: 1.7, lineCap: .round))
                    .frame(width: 22, height: 19)
                Text("Arco").font(.system(size: 20, weight: .semibold))
                Spacer()
                HStack(spacing: 5) {
                    ForEach(OnboardingStep.allCases, id: \.rawValue) { item in
                        Capsule().fill(item.rawValue <= step.rawValue ? Color.primary.opacity(0.8) : Color.secondary.opacity(0.2))
                            .frame(width: 21, height: 3)
                    }
                }
                .accessibilityLabel("Step \(step.rawValue + 1) of \(OnboardingStep.allCases.count)")
            }
            Divider()
            ScrollView {
                VStack(alignment: .leading, spacing: 18) {
                    switch step {
                    case .welcome: welcome
                    case .corners: corners
                    case .harmonic: harmonic
                    case .ready: ready
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .id(step.rawValue)
                .transition(.opacity)
            }
            .scrollIndicators(.hidden)
            Divider()
            HStack(spacing: 12) {
                if let previous = step.previous {
                    Button("Back") { change(to: previous) }
                }
                Button("Skip setup") { onFinish() }.buttonStyle(.plain).foregroundStyle(.secondary)
                Spacer()
                Button(step == .ready ? "Finish" : (step == .welcome ? "Get started" : "Continue")) {
                    if let next = step.next { change(to: next) } else { onFinish() }
                }
                .keyboardShortcut(.defaultAction)
                .buttonStyle(.borderedProminent)
                .controlSize(.large)
            }
        }
        .padding(26)
        .frame(width: 560, height: 590)
    }

    private func change(to next: OnboardingStep) {
        if reduceMotion { step = next }
        else { withAnimation(.easeInOut(duration: 0.18)) { step = next } }
    }

    private func heading(_ title: String, _ subtitle: String) -> some View {
        VStack(alignment: .leading, spacing: 7) {
            Text(title).font(.system(size: 29, weight: .semibold))
            Text(subtitle).font(.system(size: 14)).foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private var welcome: some View {
        VStack(alignment: .leading, spacing: 20) {
            heading("A softer edge.", "Match the display’s corners and give music a subtle system-wide presence.")
            SetupDisplay(bottom: model.bottom, top: model.top, enabled: model.enabled,
                         harmonic: false, style: model.harmonicStyle)
                .frame(height: 225)
            Text("Your existing settings are preserved. You can change everything later from the menu bar.")
                .font(.subheadline).foregroundStyle(.secondary)
        }
    }

    private var corners: some View {
        VStack(alignment: .leading, spacing: 13) {
            heading("Match your display.", "Move the sliders and watch the size guides appear at the actual corners.")
            SetupDisplay(bottom: model.bottom, top: model.top, enabled: model.enabled,
                         harmonic: false, style: model.harmonicStyle)
                .frame(height: 124)
            Toggle("Rounded corners", isOn: $model.enabled).toggleStyle(.switch)
            sizeSlider("Bottom radius", value: $model.bottom, range: 0...64, kind: .bottomRadius)
                .disabled(!model.enabled)
            sizeSlider("Top radius", value: $model.top, range: 0...64, kind: .topRadius)
                .disabled(!model.enabled)
            HStack {
                Toggle("Show size guides", isOn: $model.guidesEnabled)
                Spacer()
                Button("Reset radii") { model.resetRadii() }
            }
            Toggle("Apply to external displays", isOn: $model.externalDisplays)
        }
    }

    private var harmonic: some View {
        VStack(alignment: .leading, spacing: 12) {
            heading("Sound at the edges.", "Optional. Arco reads the system audio locally without recording or changing playback.")
            SetupDisplay(bottom: model.bottom, top: model.top, enabled: model.enabled,
                         harmonic: true, style: model.harmonicStyle)
                .frame(height: 106)
            Text("Placement illustration").font(.caption).foregroundStyle(.secondary)
            if #available(macOS 14.2, *) {
                HStack {
                    Button(model.harmonicEnabled ? "Turn off audio response" : "Enable system audio response") {
                        model.harmonicEnabled.toggle()
                    }
                    Spacer()
                    Text(model.harmonicStatus).font(.caption).foregroundStyle(.secondary)
                        .multilineTextAlignment(.trailing)
                }
            } else {
                Text("Harmonic Ascent requires macOS 14.2 or later.").font(.caption).foregroundStyle(.secondary)
            }
            HStack {
                Text("Position")
                Spacer()
                Picker("Position", selection: $model.harmonicPosition) {
                    ForEach(HarmonicPosition.allCases) { Text($0.rawValue).tag($0) }
                }.pickerStyle(.segmented).labelsHidden().frame(width: 160)
            }
            HStack {
                Text("Motion")
                Spacer()
                Picker("Motion", selection: $model.harmonicMode) {
                    ForEach(HarmonicMode.allCases) { Text($0.rawValue).tag($0) }
                }.pickerStyle(.segmented).labelsHidden().frame(width: 210)
            }
            if model.harmonicMode == .ascent {
                HStack {
                    Text("Bass travel")
                    Spacer()
                    Picker("Bass travel", selection: $model.harmonicBassTravel) {
                        ForEach(HarmonicBassTravel.allCases) { Text($0.rawValue).tag($0) }
                    }.pickerStyle(.segmented).labelsHidden().frame(width: 210)
                }
            } else {
                Text("Adaptive center-out motion follows bass energy and carries it around the corners.")
                    .font(.caption).foregroundStyle(.secondary)
            }
            sizeSlider("Intensity", value: $model.harmonicIntensity, range: 0...1, kind: nil, scale: 100, suffix: "%")
            sizeSlider("Bloom width", value: $model.harmonicBloom, range: 2...12, kind: .bloom)
            Text("Edge inset and other controls are in Harmonic Settings.")
                .font(.caption).foregroundStyle(.secondary)
        }
    }

    private var ready: some View {
        VStack(alignment: .leading, spacing: 22) {
            heading("You're set.", "Arco lives in the menu bar, with no Dock icon.")
            HStack(spacing: 12) {
                ArcoSetupMark().stroke(.primary, style: StrokeStyle(lineWidth: 1.8, lineCap: .round))
                    .frame(width: 24, height: 20)
                VStack(alignment: .leading, spacing: 4) {
                    Text("Arco menu bar icon").fontWeight(.medium)
                    Text("Select Settings, Harmonic Settings or Setup at any time.")
                        .font(.subheadline).foregroundStyle(.secondary)
                }
            }
            .padding(18)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Color.primary.opacity(0.055), in: RoundedRectangle(cornerRadius: 12))
            Text(model.harmonicEnabled
                 ? "Audio response is enabled for this session. Your appearance settings will be remembered."
                 : "Audio response is off. Enable it whenever you're ready.")
                .font(.subheadline).foregroundStyle(.secondary)
        }
    }

    private func sizeSlider(_ label: String, value: Binding<Double>, range: ClosedRange<Double>,
                            kind: MeasurementKind?, scale: Double = 1, suffix: String = " pt") -> some View {
        VStack(alignment: .leading, spacing: 5) {
            HStack {
                Text(label)
                Spacer()
                Text("\(Int((value.wrappedValue * scale).rounded()))\(suffix)")
                    .monospacedDigit().foregroundStyle(.secondary)
            }
            Slider(value: value, in: range, step: scale == 100 ? 0.05 : 1, onEditingChanged: { editing in
                if let kind { model.measurement(kind, editing: editing) }
            }).accessibilityLabel(label)
        }
    }
}

enum OnboardingTests {
    static func run() -> Bool {
        guard let defaults = UserDefaults(suiteName: "com.gleptech.arco.setup.test.\(UUID().uuidString)") else { return false }
        // Separate temporary suite: never touch the user's saved selections.
        let before = !OnboardingCompletion.isComplete(defaults)
        defaults.set(31, forKey: "bottomRadius")
        OnboardingCompletion.complete(defaults)
        let checks = [
            (before && OnboardingCompletion.isComplete(defaults), "first-launch completion saved"),
            (defaults.integer(forKey: "bottomRadius") == 31, "setup preserves existing radius"),
            (OnboardingStep.welcome.previous == nil && OnboardingStep.ready.next == nil, "bounded onboarding navigation"),
            (OnboardingStep.corners.next == .harmonic, "audio setup is optional step before finish")
        ]
        for key in ["bottomRadius", OnboardingCompletion.key] { defaults.removeObject(forKey: key) }
        var ok = true
        for (result, label) in checks { print("\(result ? "PASS" : "FAIL"): \(label)"); ok = ok && result }
        return ok
    }
}
