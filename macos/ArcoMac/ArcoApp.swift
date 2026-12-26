import AppKit
import SwiftUI
import Darwin

enum ArcoSettingsPage: String, CaseIterable, Hashable {
    case corners = "Corners"
    case harmonic = "Harmonic"
}

@MainActor
final class SettingsModel: ObservableObject {
    @Published var enabled: Bool { didSet { changed() } }
    @Published var top: Double {
        didSet { changed(); if top != oldValue { measurement(.topRadius) } }
    }
    @Published var bottom: Double {
        didSet { changed(); if bottom != oldValue { measurement(.bottomRadius) } }
    }
    @Published var externalDisplays: Bool { didSet { changed() } }
    // Audio capture is opt-in for this run only; intensity is remembered.
    @Published var harmonicEnabled = false { didSet { onHarmonicChange?() } }
    @Published var harmonicIntensity: Double {
        didSet {
            defaults.set(harmonicIntensity, forKey: "harmonicIntensity")
            onHarmonicChange?()
        }
    }
    @Published var harmonicPosition: HarmonicPosition {
        didSet {
            defaults.set(harmonicPosition.rawValue, forKey: "harmonicPosition")
            appearanceChanged()
        }
    }
    @Published var harmonicInset: Double {
        didSet {
            defaults.set(harmonicInset, forKey: "harmonicInset")
            appearanceChanged()
            if harmonicInset != oldValue { measurement(.inset) }
        }
    }
    @Published var harmonicBloom: Double {
        didSet {
            defaults.set(harmonicBloom, forKey: "harmonicBloom")
            appearanceChanged()
            if harmonicBloom != oldValue { measurement(.bloom) }
        }
    }
    @Published var harmonicBassTravel: HarmonicBassTravel {
        didSet {
            defaults.set(harmonicBassTravel.rawValue, forKey: "harmonicBassTravel")
            appearanceChanged()
        }
    }
    @Published var harmonicMode: HarmonicMode {
        didSet { defaults.set(harmonicMode.rawValue, forKey: "harmonicMode"); appearanceChanged() }
    }
    @Published var harmonicProfile: HarmonicProfile {
        didSet { defaults.set(harmonicProfile.rawValue, forKey: "harmonicProfile"); appearanceChanged() }
    }
    @Published var harmonicResponsiveness: Double {
        didSet { defaults.set(harmonicResponsiveness, forKey: "harmonicResponsiveness"); appearanceChanged() }
    }
    @Published var harmonicSideReach: Double {
        didSet { defaults.set(harmonicSideReach, forKey: "harmonicSideReach"); appearanceChanged() }
    }
    @Published var harmonicDiffusion: Double {
        didSet { defaults.set(harmonicDiffusion, forKey: "harmonicDiffusion"); appearanceChanged() }
    }
    @Published var guidesEnabled: Bool {
        didSet {
            defaults.set(guidesEnabled, forKey: "measurementGuides")
            if !guidesEnabled { onGuideDismiss?() }
        }
    }
    @Published var harmonicStatus = "Off · no system audio access in use"
    @Published var settingsPage: ArcoSettingsPage = .corners

    private let defaults: UserDefaults
    private var updating = false
    private var updatingAppearance = false
    var onChange: ((CornerPreferences) -> Void)?
    var onHarmonicChange: (() -> Void)?
    var onMeasurement: ((MeasurementKind, Bool?) -> Void)?
    var onGuideDismiss: (() -> Void)?

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        let p = CornerPreferences(defaults: defaults)
        enabled = p.enabled
        top = p.top
        bottom = p.bottom
        externalDisplays = p.externalDisplays
        defaults.register(defaults: [
            "harmonicIntensity": 0.40,
            "harmonicPosition": HarmonicPosition.bottom.rawValue,
            "harmonicInset": HarmonicStyle.defaultInset,
            "harmonicBloom": HarmonicStyle.defaultBloom,
            "harmonicBassTravel": HarmonicBassTravel.both.rawValue,
            "harmonicMode": HarmonicMode.ascent.rawValue,
            "harmonicProfile": HarmonicProfile.adaptive.rawValue,
            "harmonicResponsiveness": 0.45,
            "harmonicSideReach": 0.75,
            "harmonicDiffusion": 0.65,
            "measurementGuides": true
        ])
        let savedIntensity = defaults.double(forKey: "harmonicIntensity")
        harmonicIntensity = savedIntensity.isFinite ? min(max(savedIntensity, 0), 1) : 0.40
        let savedStyle = HarmonicStyle(
            position: HarmonicPosition(rawValue: defaults.string(forKey: "harmonicPosition") ?? "") ?? .bottom,
            inset: defaults.double(forKey: "harmonicInset"),
            bloom: defaults.double(forKey: "harmonicBloom"),
            bassTravel: HarmonicBassTravel(rawValue: defaults.string(forKey: "harmonicBassTravel") ?? "") ?? .both).normalized
        harmonicPosition = savedStyle.position
        harmonicInset = savedStyle.inset
        harmonicBloom = savedStyle.bloom
        harmonicBassTravel = savedStyle.bassTravel
        harmonicMode = HarmonicMode(rawValue: defaults.string(forKey: "harmonicMode") ?? "") ?? .ascent
        let savedTuning = IntelligenceTuning(profile: HarmonicProfile(rawValue: defaults.string(forKey: "harmonicProfile") ?? "") ?? .adaptive,
            responsiveness: defaults.double(forKey: "harmonicResponsiveness"),
            sideReach: defaults.double(forKey: "harmonicSideReach"),
            diffusion: defaults.double(forKey: "harmonicDiffusion")).normalized
        harmonicProfile = savedTuning.profile
        harmonicResponsiveness = savedTuning.responsiveness
        harmonicSideReach = savedTuning.sideReach
        harmonicDiffusion = savedTuning.diffusion
        guidesEnabled = defaults.bool(forKey: "measurementGuides")
    }

    var preferences: CornerPreferences {
        var p = CornerPreferences()
        p.enabled = enabled
        p.top = CornerPreferences.normalizedRadius(top)
        p.bottom = CornerPreferences.normalizedRadius(bottom)
        p.externalDisplays = externalDisplays
        return p
    }

    var harmonicStyle: HarmonicStyle {
        HarmonicStyle(position: harmonicPosition, inset: harmonicInset, bloom: harmonicBloom,
                      bassTravel: harmonicBassTravel).normalized
    }

    var intelligenceTuning: IntelligenceTuning {
        IntelligenceTuning(profile: harmonicProfile, responsiveness: harmonicResponsiveness,
                           sideReach: harmonicSideReach, diffusion: harmonicDiffusion).normalized
    }

    func resetPlacement() {
        updatingAppearance = true
        harmonicPosition = .bottom
        harmonicInset = HarmonicStyle.defaultInset
        harmonicBloom = HarmonicStyle.defaultBloom
        updatingAppearance = false
        appearanceChanged()
        measurement(.bloom)
    }

    func measurement(_ kind: MeasurementKind, editing: Bool? = nil) {
        guard guidesEnabled, !updating, !updatingAppearance else { return }
        onMeasurement?(kind, editing)
    }

    private func appearanceChanged() {
        guard !updatingAppearance else { return }
        onHarmonicChange?()
    }

    func resetRadii() {
        updating = true
        top = 0
        bottom = CornerPreferences.defaultBottom
        updating = false
        changed()
        measurement(.bottomRadius)
    }

    private func changed() {
        guard !updating else { return }
        preferences.save(to: defaults)
        onChange?(preferences)
    }
}

@MainActor
struct SettingsView: View {
    @ObservedObject var model: SettingsModel

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack(spacing: 12) {
                Image(systemName: "macbook")
                    .font(.system(size: 29, weight: .light))
                VStack(alignment: .leading, spacing: 3) {
                    Text("Arco").font(.system(size: 24, weight: .semibold))
                    Text(model.settingsPage == .corners ? "Display corners" : "Audio-reactive edges")
                        .font(.subheadline).foregroundStyle(.secondary)
                }
                Spacer()
                if model.settingsPage == .corners {
                    Toggle("Enable rounding", isOn: $model.enabled)
                        .toggleStyle(.switch)
                        .labelsHidden()
                        .accessibilityLabel("Enable rounding")
                }
            }

            Picker("Settings", selection: $model.settingsPage) {
                ForEach(ArcoSettingsPage.allCases, id: \.self) { page in
                    Text(page.rawValue).tag(page)
                }
            }
            .pickerStyle(.segmented)
            .labelsHidden()

            ScrollView {
                VStack(alignment: .leading) {
                    if model.settingsPage == .corners {
                        cornerSettings
                    } else {
                        harmonicSettings
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .scrollIndicators(.hidden)
        }
        .padding(24)
        .frame(width: 440, height: 570, alignment: .topLeading)
    }

    private var cornerSettings: some View {
        VStack(alignment: .leading, spacing: 14) {
            // A small native illustration updates alongside the actual display.
            ZStack {
                RoundedRectangle(cornerRadius: 10)
                    .fill(Color(nsColor: .controlBackgroundColor))
                RoundedRectangle(cornerRadius: 8)
                    .fill(.black)
                    .frame(width: 206, height: 118)
                Canvas { context, size in
                    let screen = CGRect(x: 0, y: 0, width: size.width, height: size.height)
                    context.fill(Path(screen), with: .linearGradient(
                        Gradient(colors: [Color(red: 0.30, green: 0.37, blue: 0.48),
                                          Color(red: 0.52, green: 0.60, blue: 0.67)]),
                        startPoint: .zero, endPoint: CGPoint(x: size.width, y: size.height)))
                    if model.enabled {
                        for corner in DisplayCorner.allCases {
                            let r = CGFloat(corner.isTop ? model.top : model.bottom) * 0.45
                            guard r > 0 else { continue }
                            let ox = corner.isRight ? size.width - r : 0
                            let oy = corner.isTop ? 0 : size.height - r
                            var path = Path()
                            let k: CGFloat = 0.5522847498307936
                            func point(_ x: CGFloat, _ y: CGFloat) -> CGPoint {
                                CGPoint(x: ox + (corner.isRight ? r - x : x),
                                        y: oy + (corner.isTop ? y : r - y))
                            }
                            path.move(to: point(0, 0))
                            path.addLine(to: point(r, 0))
                            path.addCurve(to: point(0, r),
                                          control1: point(r * (1 - k), 0),
                                          control2: point(0, r * (1 - k)))
                            path.closeSubpath()
                            context.fill(path, with: .color(.black))
                        }
                    }
                }
                .frame(width: 196, height: 108)
                .accessibilityHidden(true)
            }
            .frame(height: 132)

            VStack(spacing: 14) {
                radiusControl("Bottom corners", value: $model.bottom, kind: .bottomRadius)
                radiusControl("Top corners", value: $model.top, kind: .topRadius)
            }
            .disabled(!model.enabled)
            Toggle("Apply to external displays", isOn: $model.externalDisplays)
            Toggle("Show size guides", isOn: $model.guidesEnabled)

            Divider()
            HStack {
                Text("0 pt leaves a corner unchanged.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                Spacer()
                Button("Reset radii") { model.resetRadii() }
            }

        }
    }

    private var harmonicSettings: some View {
        VStack(alignment: .leading, spacing: 15) {
            Toggle("Harmonic visualizer", isOn: $model.harmonicEnabled)
                .toggleStyle(.switch)
                .fontWeight(.medium)
            Text(model.harmonicStatus)
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)

            HStack {
                Text("Position")
                Spacer()
                Picker("Position", selection: $model.harmonicPosition) {
                    ForEach(HarmonicPosition.allCases) { position in
                        Text(position.rawValue).tag(position)
                    }
                }
                .pickerStyle(.segmented)
                .labelsHidden()
                .frame(width: 170)
                .accessibilityLabel("Visualizer position")
            }

            HStack {
                Text("Motion")
                Spacer()
                Picker("Motion", selection: $model.harmonicMode) {
                    ForEach(HarmonicMode.allCases) { Text($0.rawValue).tag($0) }
                }
                .pickerStyle(.segmented).labelsHidden().frame(width: 215)
            }
            if model.harmonicMode == .intelligence {
                Text("Harmonic Intelligence")
                    .font(.subheadline.weight(.medium))
                Picker("Motion personality", selection: $model.harmonicProfile) {
                    ForEach(HarmonicProfile.allCases) { Text($0.rawValue).tag($0) }
                }
                .pickerStyle(.segmented).labelsHidden()
                appearanceSlider("Responsiveness", value: $model.harmonicResponsiveness,
                                 range: 0...1, step: 0.05, unit: "%", scale: 100)
                appearanceSlider("Maximum side reach", value: $model.harmonicSideReach,
                                 range: 0...1, step: 0.05, unit: "%", scale: 100)
                appearanceSlider("Silk diffusion", value: $model.harmonicDiffusion,
                                 range: 0...1, step: 0.05, unit: "%", scale: 100)
            } else {
                HStack {
                    Text("Bass travel")
                    Spacer()
                    Picker("Bass travel", selection: $model.harmonicBassTravel) {
                        ForEach(HarmonicBassTravel.allCases) { direction in
                            Text(direction.rawValue).tag(direction)
                        }
                    }
                    .pickerStyle(.segmented)
                    .labelsHidden()
                    .frame(width: 215)
                    .accessibilityLabel("Bass travel direction")
                }
                Text(model.harmonicBassTravel == .across ? "Center out · bass follows the selected edge" :
                     model.harmonicBassTravel == .both ? "Center out + corner-to-side travel" : "Corners out · bass travels along the sides")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            appearanceSlider("Intensity", value: $model.harmonicIntensity,
                             range: 0...1, step: 0.05, unit: "%", scale: 100)
            appearanceSlider("Edge inset", value: $model.harmonicInset,
                             range: 0...12, step: 1, guide: .inset)
            appearanceSlider("Bloom width", value: $model.harmonicBloom,
                             range: 2...12, step: 1, guide: .bloom)

            Divider()
            HStack {
                Text("0 pt inset hugs the bezel.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                Spacer()
                Button("Reset placement") { model.resetPlacement() }
            }
        }
    }

    private func appearanceSlider(_ title: String, value: Binding<Double>,
                                  range: ClosedRange<Double>, step: Double,
                                  unit: String = " pt", scale: Double = 1, guide: MeasurementKind? = nil) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            HStack {
                Text(title)
                Spacer()
                Text("\(Int((value.wrappedValue * scale).rounded()))\(unit)")
                    .monospacedDigit()
                    .foregroundStyle(.secondary)
            }
            Slider(value: value, in: range, step: step, onEditingChanged: { editing in
                if let guide { model.measurement(guide, editing: editing) }
            })
            .accessibilityLabel(title)
        }
    }

    private func radiusControl(_ title: String, value: Binding<Double>, kind: MeasurementKind) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            HStack {
                Text(title)
                Spacer()
                Text("\(Int(value.wrappedValue)) pt")
                    .monospacedDigit()
                    .foregroundStyle(.secondary)
            }
            Slider(value: value, in: 0...CornerPreferences.maxRadius, step: 1, onEditingChanged: { editing in
                model.measurement(kind, editing: editing)
            })
                .accessibilityLabel(title)
                .accessibilityValue("\(Int(value.wrappedValue)) points")
        }
    }
}

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    private let model = SettingsModel()
    private let overlay = OverlayController()
    private let harmonic = HarmonicController()
    private let guides = RadiusGuideController()
    private var statusItem: NSStatusItem!
    private var toggleItem: NSMenuItem!
    private var harmonicItem: NSMenuItem!
    private var settingsWindow: NSWindow?
    private var onboardingWindow: NSWindow?

    func applicationDidFinishLaunching(_ notification: Notification) {
        configureMenuBar()

        model.onChange = { [weak self] preferences in
            guard let self else { return }
            self.overlay.apply(preferences)
            self.syncMenu(preferences)
            self.syncHarmonic()
        }
        harmonic.onStatus = { [weak self] status in self?.model.harmonicStatus = status }
        model.onHarmonicChange = { [weak self] in self?.syncHarmonic() }
        model.onMeasurement = { [weak self] kind, editing in
            guard let self else { return }
            if editing == false { self.guides.release(kind); return }
            self.guides.show(kind, preferences: self.model.preferences,
                             style: self.model.harmonicStyle, holding: editing)
        }
        model.onGuideDismiss = { [weak self] in self?.guides.stop() }
        overlay.apply(model.preferences)
        syncMenu(model.preferences)
        syncHarmonic()

        NotificationCenter.default.addObserver(self, selector: #selector(displaysChanged(_:)),
            name: NSApplication.didChangeScreenParametersNotification, object: nil)
        NotificationCenter.default.addObserver(self, selector: #selector(windowClosed(_:)),
            name: NSWindow.willCloseNotification, object: nil)
        let workspace = NSWorkspace.shared.notificationCenter
        workspace.addObserver(self, selector: #selector(spacesChanged(_:)),
            name: NSWorkspace.activeSpaceDidChangeNotification, object: nil)
        workspace.addObserver(self, selector: #selector(didWake(_:)),
            name: NSWorkspace.didWakeNotification, object: nil)
        workspace.addObserver(self, selector: #selector(willSleep(_:)),
            name: NSWorkspace.willSleepNotification, object: nil)

        if !OnboardingCompletion.isComplete() {
            showOnboarding()
        }
    }

    private func configureMenuBar() {
        statusItem = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        if let button = statusItem.button {
            let icon = NSImage(size: NSSize(width: 18, height: 15), flipped: false) { _ in
                let path = NSBezierPath()
                path.lineWidth = 1.5
                path.lineCapStyle = .round
                path.move(to: NSPoint(x: 2.5, y: 13))
                path.line(to: NSPoint(x: 2.5, y: 5.8))
                path.curve(to: NSPoint(x: 6.5, y: 1.8),
                           controlPoint1: NSPoint(x: 2.5, y: 3.6),
                           controlPoint2: NSPoint(x: 4.3, y: 1.8))
                path.line(to: NSPoint(x: 11.5, y: 1.8))
                path.curve(to: NSPoint(x: 15.5, y: 5.8),
                           controlPoint1: NSPoint(x: 13.7, y: 1.8),
                           controlPoint2: NSPoint(x: 15.5, y: 3.6))
                path.line(to: NSPoint(x: 15.5, y: 13))
                NSColor.black.setStroke()
                path.stroke()
                return true
            }
            icon.isTemplate = true
            button.image = icon
            button.toolTip = "Arco — display corners"
            button.setAccessibilityLabel("Arco")
        }
        let menu = NSMenu(title: "Arco")
        toggleItem = NSMenuItem(title: "Enable rounding", action: #selector(toggleRounding), keyEquivalent: "")
        toggleItem.target = self
        menu.addItem(toggleItem)
        harmonicItem = NSMenuItem(title: "Harmonic Ascent", action: #selector(toggleHarmonic), keyEquivalent: "")
        harmonicItem.target = self
        menu.addItem(harmonicItem)
        let harmonicSettings = NSMenuItem(title: "Harmonic Settings…", action: #selector(showHarmonicSettings), keyEquivalent: "")
        harmonicSettings.target = self
        menu.addItem(harmonicSettings)

        let settings = NSMenuItem(title: "Settings…", action: #selector(showSettings), keyEquivalent: ",")
        settings.target = self
        menu.addItem(settings)
        let setup = NSMenuItem(title: "Setup…", action: #selector(showOnboarding), keyEquivalent: "")
        setup.target = self
        menu.addItem(setup)
        menu.addItem(.separator())

        let quit = NSMenuItem(title: "Quit Arco", action: #selector(quitArco), keyEquivalent: "q")
        quit.target = self
        menu.addItem(quit)
        statusItem.menu = menu
    }

    private func syncMenu(_ preferences: CornerPreferences) {
        toggleItem.state = preferences.enabled ? .on : .off
        statusItem.button?.toolTip = preferences.enabled ? "Arco — rounding enabled" : "Arco — rounding disabled"
    }

    @objc private func toggleRounding() { model.enabled.toggle() }
    @objc private func toggleHarmonic() { model.harmonicEnabled.toggle() }

    private func syncHarmonic() {
        harmonicItem.title = model.harmonicMode == .intelligence ? "Harmonic Intelligence" : "Harmonic Ascent"
        harmonicItem.state = model.harmonicEnabled ? .on : .off
        harmonic.configure(enabled: model.harmonicEnabled, intensity: model.harmonicIntensity,
                           style: model.harmonicStyle, preferences: model.preferences,
                           mode: model.harmonicMode, tuning: model.intelligenceTuning)
    }

    @objc private func showHarmonicSettings() {
        model.settingsPage = .harmonic
        showSettings()
    }

    @objc private func showOnboarding() {
        if let window = onboardingWindow, window.isVisible {
            NSApp.activate(ignoringOtherApps: true)
            window.makeKeyAndOrderFront(nil)
            return
        }
        settingsWindow?.orderOut(nil)
        guides.stop()
        let controller = NSHostingController(rootView: OnboardingView(model: model) { [weak self] in
            OnboardingCompletion.complete()
            self?.guides.stop()
            self?.onboardingWindow?.close()
            self?.onboardingWindow = nil
        })
        let window = NSWindow(contentViewController: controller)
        window.title = "Set up Arco"
        window.styleMask = [.titled, .closable, .miniaturizable]
        window.isReleasedWhenClosed = false
        window.center()
        onboardingWindow = window
        NSApp.activate(ignoringOtherApps: true)
        window.makeKeyAndOrderFront(nil)
    }

    @objc private func showSettings() {
        onboardingWindow?.orderOut(nil)
        guides.stop()
        if settingsWindow == nil {
            let controller = NSHostingController(rootView: SettingsView(model: model))
            let window = NSWindow(contentViewController: controller)
            window.title = "Arco"
            window.styleMask = [.titled, .closable, .miniaturizable]
            window.isReleasedWhenClosed = false
            window.center()
            settingsWindow = window
        }
        NSApp.activate(ignoringOtherApps: true)
        settingsWindow?.makeKeyAndOrderFront(nil)
    }

    @objc private func windowClosed(_ notification: Notification) {
        guard let window = notification.object as? NSWindow else { return }
        if window === settingsWindow || window === onboardingWindow { guides.stop() }
    }

    @objc private func displaysChanged(_ notification: Notification) {
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            self.overlay.apply(self.model.preferences)
            self.harmonic.reconcile()
            self.guides.refresh()
        }
    }

    @objc private func spacesChanged(_ notification: Notification) {
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            self.overlay.refreshSpaces(self.model.preferences)
            self.harmonic.refreshSpaces()
            self.guides.refresh()
        }
    }

    @objc private func willSleep(_ notification: Notification) {
        harmonic.sleep()
        guides.stop()
    }

    @objc private func didWake(_ notification: Notification) {
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            self.overlay.refreshSpaces(self.model.preferences)
            self.harmonic.wake()
        }
    }

    @objc private func quitArco() { NSApp.terminate(nil) }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { false }

    func applicationWillTerminate(_ notification: Notification) {
        NotificationCenter.default.removeObserver(self)
        NSWorkspace.shared.notificationCenter.removeObserver(self)
        harmonic.stop()
        guides.stop()
        overlay.removeAll()
    }
}

@main
@MainActor
enum ArcoMain {
    static func main() {
        if CommandLine.arguments.contains("--self-test") {
            let geometry = GeometrySelfTests.run()
            let audio = HarmonicSelfTests.run()
            let edges = AscentGeometryTests.run()
            let guide = RadiusGuideTests.run()
            let setup = OnboardingTests.run()
            exit(geometry && audio && edges && guide && setup ? 0 : 1)
        }

        // LaunchServices normally prevents duplicates; this also covers direct
        // executable launches with the same app bundle identifier.
        if let identifier = Bundle.main.bundleIdentifier,
           NSRunningApplication.runningApplications(withBundleIdentifier: identifier)
            .contains(where: { $0.processIdentifier != ProcessInfo.processInfo.processIdentifier }) {
            return
        }

        let app = NSApplication.shared
        app.setActivationPolicy(.accessory)
        let delegate = AppDelegate()
        app.delegate = delegate
        withExtendedLifetime(delegate) { app.run() }
    }
}
