import Foundation
import CoreAudio
import AudioToolbox

// The audio callback reduces PCM to three envelopes and a bass-onset counter.
// Nothing writes, plays back, stores, or transmits the source audio.
struct BandEnergy {
    var bass = 0.0
    var mid = 0.0
    var treble = 0.0
    var rms = 0.0
}

private struct Biquad {
    let b0: Double, b1: Double, b2: Double, a1: Double, a2: Double
    private var z1 = 0.0
    private var z2 = 0.0

    init(rate: Double, cutoff: Double, highPass: Bool) {
        let f = min(max(cutoff, 10), rate * 0.45)
        let w = 2 * Double.pi * f / rate
        let c = cos(w)
        let alpha = sin(w) / (2 * sqrt(0.5))
        let inv = 1 / (1 + alpha)
        let b = highPass ? (1 + c) * 0.5 : (1 - c) * 0.5
        b0 = b * inv
        b1 = (highPass ? -2 : 2) * b * inv
        b2 = b * inv
        a1 = -2 * c * inv
        a2 = (1 - alpha) * inv
    }

    mutating func process(_ x: Double) -> Double {
        let y = b0 * x + z1
        z1 = b1 * x - a1 * y + z2
        z2 = b2 * x - a2 * y
        return y
    }
}

private struct BandFilter {
    private var high: Biquad
    private var low: Biquad

    init(rate: Double, lower: Double, upper: Double) {
        high = Biquad(rate: rate, cutoff: lower, highPass: true)
        low = Biquad(rate: rate, cutoff: upper, highPass: false)
    }

    mutating func process(_ x: Double) -> Double {
        let highPassed = high.process(x)
        return low.process(highPassed)
    }
}

struct ChannelAnalysis {
    private var bass: BandFilter
    private var mid: BandFilter
    private var treble: BandFilter

    init(rate: Double) {
        bass = BandFilter(rate: rate, lower: 30, upper: 180)
        mid = BandFilter(rate: rate, lower: 180, upper: 2_500)
        treble = BandFilter(rate: rate, lower: 2_500, upper: 12_000)
    }

    mutating func process(_ x: Double) -> BandEnergy {
        let s = x.isFinite ? min(max(x, -4), 4) : 0
        let b = bass.process(s), m = mid.process(s), h = treble.process(s)
        return BandEnergy(bass: b * b, mid: m * m, treble: h * h, rms: s * s)
    }
}

struct MeterReading {
    var bass = 0.0
    var mid = 0.0
    var treble = 0.0
    var rms = 0.0
    var serial: UInt64 = 0
    var impact = 0.0
    var timestamp = -1.0
    var adaptiveBass = 0.0
    var adaptiveSerial: UInt64 = 0
    var adaptiveImpact = 0.0
}

struct BandMeter {
    private(set) var reading = MeterReading()
    private var bassBaseline = 0.0
    private var previousBass = 0.0
    private var lastOnset = -10.0
    private var adaptiveReference = 0.003
    private var lastAdaptiveOnset = -10.0

    static func normalized(_ rms: Double, floor: Double, ceiling: Double) -> Double {
        guard rms.isFinite, rms > 0 else { return 0 }
        let db = 20 * log10(max(rms, 0.000_000_1))
        return min(max((db - floor) / (ceiling - floor), 0), 1)
    }

    private func envelope(_ old: Double, _ target: Double, dt: Double) -> Double {
        let tau = target > old ? 0.040 : 0.185
        return old + (target - old) * (1 - exp(-dt / tau))
    }

    mutating func update(_ energy: BandEnergy, duration: Double, now: Double) {
        let dt = min(max(duration, 0.001), 0.25)
        let gate = energy.rms > 0.0008
        let b = gate ? Self.normalized(energy.bass, floor: -53, ceiling: -14) : 0
        let m = gate ? Self.normalized(energy.mid, floor: -56, ceiling: -15) : 0
        let h = gate ? Self.normalized(energy.treble, floor: -60, ceiling: -17) : 0

        // Compare real bass transients with an adaptive baseline; no synthetic
        // clocks, tempo assumptions, random pulses, or volume-only beat events.
        let raw = gate ? energy.bass : 0
        if raw > max(0.0025, bassBaseline * 1.22, previousBass * 1.045),
           now - lastOnset >= 0.13 {
            reading.serial &+= 1
            let relative = raw / max(bassBaseline, 0.0025)
            let transientBoost = min(0.25, max(0, (relative - 1.15) * 0.16))
            reading.impact = min(1, max(0.12, b * 1.10 + 0.10 + transientBoost))
            lastOnset = now
        }
        // A slowly decaying peak reference adapts to the current track's
        // dynamics. Separate onset detection keeps the legacy mode unchanged.
        adaptiveReference = max(0.003, raw, adaptiveReference * exp(-dt / 6))
        let relativeLevel = min(1, sqrt(raw / adaptiveReference))
        let adaptiveLevel = gate ? 0.64 * relativeLevel + 0.36 * b : 0
        reading.adaptiveBass = envelope(reading.adaptiveBass, adaptiveLevel, dt: dt)
        if raw > max(0.00035, bassBaseline * 1.18, previousBass * 1.055),
           now - lastAdaptiveOnset >= 0.13 {
            let novelty = min(1, max(0, (raw / max(bassBaseline, 0.00035) - 1) / 2))
            reading.adaptiveImpact = min(1, max(0.10, 0.78 * adaptiveLevel + 0.22 * novelty))
            reading.adaptiveSerial &+= 1
            lastAdaptiveOnset = now
        }
        bassBaseline += (raw - bassBaseline) * (1 - exp(-dt / 0.60))
        previousBass = raw
        reading.bass = envelope(reading.bass, b, dt: dt)
        reading.mid = envelope(reading.mid, m, dt: dt)
        reading.treble = envelope(reading.treble, h, dt: dt)
        reading.rms = energy.rms
        reading.timestamp = now
    }
}

private final class AudioAnalyzer: @unchecked Sendable {
    private let rate: Double
    private var left: ChannelAnalysis
    private var right: ChannelAnalysis
    private var meter = BandMeter()
    private let lock = NSLock()
    private var latest = MeterReading()

    init(rate: Double) {
        self.rate = rate
        left = ChannelAnalysis(rate: rate)
        right = ChannelAnalysis(rate: rate)
    }

    // Invoked only by one serial HAL callback queue. No audio allocations,
    // dispatch to UI, blocking locks, or per-sample object creation.
    func consume(_ input: UnsafePointer<AudioBufferList>) {
        let buffers = UnsafeMutableAudioBufferListPointer(UnsafeMutablePointer(mutating: input))
        guard let first = buffers.first, let data = first.mData else { return }
        let channels = Int(first.mNumberChannels)
        guard channels > 0 else { return }
        let stride = MemoryLayout<Float>.stride
        let firstCount = Int(first.mDataByteSize) / stride
        var frames = firstCount / channels
        guard frames > 0 else { return }
        let a = data.assumingMemoryBound(to: Float.self)
        var planarRight: UnsafePointer<Float>?
        if channels == 1, buffers.count > 1, let other = buffers[1].mData,
           buffers[1].mNumberChannels == 1 {
            planarRight = UnsafePointer(other.assumingMemoryBound(to: Float.self))
            frames = min(frames, Int(buffers[1].mDataByteSize) / stride)
        }
        guard frames > 0 else { return }

        let stereo = channels > 1 || planarRight != nil
        var total = BandEnergy()
        for i in 0..<frames {
            let sample = left.process(Double(a[i * channels]))
            total.bass += sample.bass
            total.mid += sample.mid
            total.treble += sample.treble
            total.rms += sample.rms
            if stereo {
                let r = channels > 1 ? a[i * channels + 1] : (planarRight?[i] ?? 0)
                let sampleR = right.process(Double(r))
                total.bass += sampleR.bass
                total.mid += sampleR.mid
                total.treble += sampleR.treble
                total.rms += sampleR.rms
            }
        }
        let n = Double(frames) * (stereo ? 2 : 1)
        let energy = BandEnergy(bass: sqrt(total.bass / n), mid: sqrt(total.mid / n),
                                treble: sqrt(total.treble / n), rms: sqrt(total.rms / n))
        meter.update(energy, duration: Double(frames) / rate, now: ProcessInfo.processInfo.systemUptime)
        // Skip publication for this buffer rather than blocking the audio thread.
        if lock.try() {
            latest = meter.reading
            lock.unlock()
        }
    }

    func read() -> MeterReading {
        lock.lock()
        defer { lock.unlock() }
        return latest
    }
}

protocol AudioCaptureSession: AnyObject {
    func start() throws
    func stop()
    func read() -> MeterReading
}

private struct AudioTapFailure: LocalizedError {
    let message: String
    var errorDescription: String? { message }
}

@available(macOS 14.2, *)
final class SystemAudioTap: AudioCaptureSession {
    private var tap = AudioObjectID(kAudioObjectUnknown)
    private var aggregate = AudioObjectID(kAudioObjectUnknown)
    private var proc: AudioDeviceIOProcID?
    private var started = false
    private var analyzer: AudioAnalyzer?
    private let ioQueue = DispatchQueue(label: "com.gleptech.arco.audio-meter", qos: .userInitiated)

    private func verify(_ status: OSStatus, _ step: String) throws {
        guard status == noErr else {
            throw AudioTapFailure(message: "\(step) (Core Audio \(status)).")
        }
    }

    func start() throws {
        stop()
        do {
            let description = CATapDescription(stereoGlobalTapButExcludeProcesses: [])
            description.name = "Arco Harmonic Ascent"
            description.isPrivate = true
            description.muteBehavior = .unmuted
            description.uuid = UUID()
            try verify(AudioHardwareCreateProcessTap(description, &tap), "Cannot create system audio tap")

            var format = AudioStreamBasicDescription()
            var size = UInt32(MemoryLayout<AudioStreamBasicDescription>.size)
            var address = AudioObjectPropertyAddress(mSelector: kAudioTapPropertyFormat,
                mScope: kAudioObjectPropertyScopeGlobal, mElement: kAudioObjectPropertyElementMain)
            try verify(AudioObjectGetPropertyData(tap, &address, 0, nil, &size, &format), "Cannot read tap format")
            guard format.mFormatID == kAudioFormatLinearPCM,
                  format.mFormatFlags & kAudioFormatFlagIsFloat != 0,
                  format.mBitsPerChannel == 32,
                  format.mSampleRate.isFinite, format.mSampleRate >= 8_000,
                  format.mSampleRate <= 384_000 else {
                throw AudioTapFailure(message: "Unsupported system-audio format.")
            }

            // Tap-only, private device: never change the user's default output,
            // include a physical output, route audio, or mute the playing app.
            let dictionary: [String: Any] = [
                kAudioAggregateDeviceNameKey: "Arco Audio Analysis",
                kAudioAggregateDeviceUIDKey: "com.gleptech.arco.tap.\(UUID().uuidString)",
                kAudioAggregateDeviceIsPrivateKey: true,
                kAudioAggregateDeviceIsStackedKey: false,
                kAudioAggregateDeviceTapAutoStartKey: true,
                kAudioAggregateDeviceTapListKey: [[
                    kAudioSubTapUIDKey: description.uuid.uuidString,
                    kAudioSubTapDriftCompensationKey: true
                ]]
            ]
            try verify(AudioHardwareCreateAggregateDevice(dictionary as CFDictionary, &aggregate),
                       "Cannot create private audio device")
            let worker = AudioAnalyzer(rate: format.mSampleRate)
            analyzer = worker
            try verify(AudioDeviceCreateIOProcIDWithBlock(&proc, aggregate, ioQueue) {
                _, input, _, _, _ in
                worker.consume(input)
            }, "Cannot attach system-audio analysis")
            guard let proc else { throw AudioTapFailure(message: "Missing audio callback.") }
            try verify(AudioDeviceStart(aggregate, proc), "Cannot start system audio; check audio permission")
            started = true
        } catch {
            stop()
            throw error
        }
    }

    func read() -> MeterReading { analyzer?.read() ?? MeterReading() }

    func stop() {
        if let proc, aggregate != kAudioObjectUnknown {
            if started { _ = AudioDeviceStop(aggregate, proc) }
            _ = AudioDeviceDestroyIOProcID(aggregate, proc)
        }
        started = false
        proc = nil
        if aggregate != kAudioObjectUnknown {
            _ = AudioHardwareDestroyAggregateDevice(aggregate)
            aggregate = kAudioObjectUnknown
        }
        if tap != kAudioObjectUnknown {
            _ = AudioHardwareDestroyProcessTap(tap)
            tap = kAudioObjectUnknown
        }
        analyzer = nil
    }

    deinit { stop() }
}

/// A continuous center-out field evaluated along the same rounded edge contour.
struct AcrossWave {
    let front: Double
    let width: Double
    let opacity: Double

    static func ease(_ value: Double) -> Double {
        let t = min(1, max(0, value))
        return t * t * (3 - 2 * t)
    }

    private func lobe(_ distance: Double) -> Double {
        let u = distance / width
        let x = max(0, 1 - u * u)
        return x * x * x
    }

    func value(at position: Double) -> Double {
        // A single even field, not two animations joined at x = 0.
        // Smooth union prevents doubling as the initial lobes overlap.
        let a = lobe(position - front)
        let b = lobe(position + front)
        return opacity * (a + b - a * b)
    }
}

/// Each real bass transient can drive a side ascent and/or a center-out wave.
struct AscentPulse {
    let birth: Double
    let impact: Double
    var reach: Double { min(1, max(0.2, 0.12 + impact * 0.94)) }
    var duration: Double { 0.36 + reach * 0.50 }
    var acrossTravel: Double { 0.40 + reach * 0.36 }
    var acrossDuration: Double { acrossTravel + 0.29 }
    var lifetime: Double { max(duration, acrossDuration) }

    func acrossWave(now: Double) -> AcrossWave? {
        let elapsed = now - birth
        guard elapsed >= 0, elapsed < acrossDuration else { return nil }
        // Light gathers in the center first. Travel continues into release,
        // easing gently as the leading edge clears the corner.
        let progress = AcrossWave.ease((elapsed - 0.035) / (acrossTravel + 0.075))
        let front = reach * (1 + 0.08 * reach) * progress
        let attack = AcrossWave.ease(elapsed / 0.065)
        let release = AcrossWave.ease((acrossDuration - elapsed) / 0.29)
        let width = 0.065 + (0.04 + 0.05 * reach) * progress
        return AcrossWave(front: front, width: width, opacity: impact * attack * release)
    }

    func value(at position: Double, now: Double) -> Double {
        let elapsed = now - birth
        guard elapsed >= 0, elapsed < duration, position >= 0, position <= reach else { return 0 }
        let phase = min(1, elapsed / (duration * 0.78))
        let front = reach * (1 - pow(1 - phase, 1.7))
        let difference = front - position
        let width = reach * (difference >= 0 ? 0.30 : 0.055)
        let shape = exp(-pow(difference / max(0.008, width), 2))
        let attack = min(1, elapsed / 0.045)
        let release = min(1, (duration - elapsed) / 0.16)
        return shape * impact * attack * release
    }
}

/// Local signal-driven motion, not a genre classifier or an AI service.
enum HarmonicMode: String, CaseIterable, Identifiable, Hashable {
    case ascent = "Ascent"
    case intelligence = "Intelligence"
    var id: Self { self }
}
enum HarmonicProfile: String, CaseIterable, Identifiable, Hashable {
    case subtle = "Subtle"
    case adaptive = "Adaptive"
    case expressive = "Expressive"
    var id: Self { self }
    var gain: Double {
        switch self { case .subtle: return 0.78; case .adaptive: return 1; case .expressive: return 1.18 }
    }
    var brightness: Double {
        switch self { case .subtle: return 0.68; case .adaptive: return 0.86; case .expressive: return 1 }
    }
}

struct IntelligenceTuning: Equatable {
    var profile: HarmonicProfile = .adaptive
    var responsiveness = 0.45
    var sideReach = 0.75
    var diffusion = 0.65

    var normalized: Self {
        func unit(_ value: Double, _ fallback: Double) -> Double {
            value.isFinite ? min(1, max(0, value)) : fallback
        }
        return Self(profile: profile, responsiveness: unit(responsiveness, 0.45),
                    sideReach: unit(sideReach, 0.75), diffusion: unit(diffusion, 0.65))
    }
}

/// Distance is in half-edge lengths: 0 is the center, 1 the center of
/// the corner arc. The same physical-distance coordinate continues up
/// the side, with no new animation or velocity reset at the corner.
struct InertialWave {
    let impact: Double
    var age = 0.0
    var front = 0.0
    var velocity = 0.0
    var impulse: Double
    var width = 0.055
    var opacity = 0.0
    var boost = 0.0
    static let lifetime = 3.0

    init(impact: Double, drive: Double) {
        self.impact = impact
        impulse = drive * 68
    }

    mutating func advance(dt: Double, sustain: Double, cadence: Double, diffusion: Double) {
        age += dt
        // Finite acceleration, then friction. Sustained energy reduces drag;
        // dense beats increase resistance instead of lighting the whole edge.
        let drag = 1.75 + 0.52 * AcrossWave.ease((front - 0.82) / 0.6)
            + 0.68 * cadence - 0.30 * sustain
        let launch = impulse * exp(-age / 0.09)
        velocity = (velocity + (launch + boost) * dt) * exp(-drag * dt)
        boost *= exp(-dt / 0.13)
        front += velocity * dt
        width += dt * (0.055 + 0.17 * diffusion) * exp(-age / 1.1)
        let attack = AcrossWave.ease(age / 0.085)
        let release = exp(-age / (0.40 + 0.53 * impact + 0.12 * sustain))
        // Silk diffusion spreads energy, but does not increase brightness.
        let dilution = sqrt(0.055 / max(0.055, width))
        opacity = impact * attack * release * (0.60 + 0.40 * dilution)
            * AcrossWave.ease((Self.lifetime - age) / 0.38)
    }

    var field: AcrossWave { AcrossWave(front: front, width: width, opacity: opacity) }
}

struct HarmonicIntelligenceMotion {
    private(set) var waves: [InertialWave] = []
    private(set) var sustain = 0.0
    private(set) var cadence = 0.0
    private var timeSinceHit = 10.0

    mutating func advance(dt rawDT: Double, bass: Double, impact: Double?, tuning input: IntelligenceTuning,
                          reduced: Bool) {
        let dt = min(0.20, max(0, rawDT))
        let tuning = input.normalized
        let target = min(1, max(0, bass))
        sustain += (target - sustain) * (1 - exp(-dt / (target > sustain ? 0.22 : 0.28)))
        timeSinceHit += dt
        if let impact {
            let density = 1 - AcrossWave.ease((timeSinceHit - 0.13) / 0.65)
            cadence += (density - cadence) * 0.42
            timeSinceHit = 0
            if !reduced {
                let strength = min(1, max(0, impact * tuning.profile.gain * (0.76 + 0.52 * tuning.responsiveness)))
                if strength > 0 {
                    // A new impulse can lend momentum to a still-nearby
                    // wave. Its position and opacity are never reset.
                    for i in waves.indices where waves[i].front < 0.36 {
                        waves[i].boost += 3.6 * strength * (1 - AcrossWave.ease(waves[i].front / 0.36))
                    }
                    let drive = pow(strength, 1.38) * (1 - 0.16 * cadence)
                    waves.append(InertialWave(impact: strength, drive: drive))
                }
            }
        }
        cadence *= exp(-dt / 1.1)
        if reduced { waves.removeAll(); return }
        // Small substeps keep integration stable across timer jitter.
        let steps = max(1, Int(ceil(dt * 120)))
        for _ in 0..<steps {
            for i in waves.indices {
                waves[i].advance(dt: dt / Double(steps), sustain: sustain, cadence: cadence, diffusion: tuning.diffusion)
            }
        }
        waves.removeAll { $0.age >= InertialWave.lifetime }
    }
}

enum HarmonicSelfTests {
    static func run() -> Bool {
        var failures = 0
        func check(_ condition: @autoclosure () -> Bool, _ message: String) {
            let ok = condition()
            print("\(ok ? "PASS" : "FAIL"): \(message)")
            if !ok { failures += 1 }
        }

        // Isolated analytic tones exercise filter separation, without playing audio.
        func energy(_ frequency: Double) -> BandEnergy {
            var channel = ChannelAnalysis(rate: 48_000)
            var total = BandEnergy()
            for i in 0..<24_000 {
                let result = channel.process(0.2 * sin(2 * .pi * frequency * Double(i) / 48_000))
                if i >= 12_000 {
                    total.bass += result.bass
                    total.mid += result.mid
                    total.treble += result.treble
                }
            }
            return total
        }
        let b = energy(80), m = energy(900), h = energy(6_500)
        check(b.bass > 8 * max(b.mid, b.treble), "80 Hz isolated in bass")
        check(m.mid > 8 * max(m.bass, m.treble), "900 Hz isolated in mids")
        check(h.treble > 8 * max(h.bass, h.mid), "6.5 kHz isolated in treble")
        var meter = BandMeter()
        meter.update(BandEnergy(), duration: 0.05, now: 0)
        check(meter.reading.serial == 0 && meter.reading.bass == 0, "silence emits no pulse")
        meter.update(BandEnergy(bass: 0.20, mid: 0.001, treble: 0.001, rms: 0.20),
                     duration: 0.05, now: 1)
        check(meter.reading.serial == 1 && meter.reading.impact > 0.9, "actual bass onset")
        let serial = meter.reading.serial
        for i in 1...20 {
            meter.update(BandEnergy(bass: 0.20, mid: 0.0, treble: 0.0, rms: 0.20),
                         duration: 0.05, now: 1 + Double(i) * 0.05)
        }
        check(meter.reading.serial == serial, "steady bass does not create artificial beats")
        let quiet = AscentPulse(birth: 0, impact: 0.2), strong = AscentPulse(birth: 0, impact: 1)
        check(quiet.reach < strong.reach && strong.reach == 1, "stronger bass travels farther")
        check(quiet.value(at: 0.9, now: 0.2) == 0, "quiet pulse cannot reach top")
        check(strong.value(at: 0.5, now: 2) == 0, "expired pulse disappears")
        check(strong.value(at: 1, now: strong.duration * 0.80) > 0.5, "strong bass side pulse reaches its far endpoint")
        // Across is a single center-origin field with bounded, smooth edges.
        let seed = strong.acrossWave(now: 0.035)!
        check(seed.front == 0 && seed.value(at: 0) > 0.5 && seed.value(at: 0.1) == 0,
              "across starts as one soft center seed")
        let opening = strong.acrossWave(now: 0.10)!
        let traveling = strong.acrossWave(now: 0.36)!
        check(opening.front < traveling.front && traveling.value(at: traveling.front) > 0.9,
              "center pulse expands continuously")
        check(traveling.value(at: 0) == 0, "travel leaves no persistent center seam")
        let overlap = strong.acrossWave(now: 0.12)!
        check(abs(overlap.value(at: -0.0001) - overlap.value(at: 0.0001)) < 0.000001,
              "center field is continuous across the origin")
        let arrival = strong.acrossWave(now: strong.acrossTravel)!
        check(arrival.value(at: 1) > 0.6 && arrival.value(at: 1.02) > 0.6,
              "strong across pulse reaches and passes the corner midpoint")
        let quietPeak = quiet.acrossWave(now: quiet.acrossTravel)!
        check(quietPeak.value(at: 1) == 0 && quietPeak.front < arrival.front,
              "quiet across pulse remains near the center")
        check(strong.acrossWave(now: 0)!.opacity == 0, "across begins without a flash")
        let tail = strong.acrossWave(now: strong.acrossDuration - 0.001)!
        check(tail.opacity < 0.0001 && strong.acrossWave(now: strong.acrossDuration) == nil,
              "across fades continuously to zero before removal")
        check(strong.lifetime >= strong.acrossDuration && strong.lifetime >= strong.duration,
              "overlapping paths expire only after completing both releases")
        check(meter.reading.adaptiveSerial == 1, "adaptive detector ignores sustained bass")
        var quietMeter = BandMeter()
        quietMeter.update(BandEnergy(bass: 0.001, rms: 0.002), duration: 0.02, now: 1)
        check(quietMeter.reading.serial == 0 && quietMeter.reading.adaptiveSerial == 1,
              "adaptive detector responds to quiet real bass without altering legacy detection")
        let tuning = IntelligenceTuning()
        var softMotion = HarmonicIntelligenceMotion(), strongMotion = HarmonicIntelligenceMotion()
        for i in 0..<120 {
            softMotion.advance(dt: 1.0 / 120, bass: 0, impact: i == 0 ? 0.25 : nil, tuning: tuning, reduced: false)
            strongMotion.advance(dt: 1.0 / 120, bass: 0, impact: i == 0 ? 1 : nil, tuning: tuning, reduced: false)
        }
        check(softMotion.waves[0].front < 1 && strongMotion.waves[0].front > 1.1,
              "inertia carries strong hits around the corner, quiet hits stay across")
        let first = strongMotion.waves[0]
        strongMotion.advance(dt: 1.0 / 120, bass: 0.4, impact: 0.8, tuning: tuning, reduced: false)
        check(strongMotion.waves.count == 2 && strongMotion.waves[0].front >= first.front,
              "new impulse preserves existing motion")
        check(strongMotion.waves[0].width > first.width && strongMotion.waves[0].opacity <= 1,
              "diffusion expands without additive brightness")
        for _ in 0..<480 {
            strongMotion.advance(dt: 1.0 / 120, bass: 0, impact: nil, tuning: tuning, reduced: false)
        }
        check(strongMotion.waves.isEmpty && strongMotion.sustain < 0.001, "silence releases all momentum")
        softMotion.advance(dt: 1.0 / 120, bass: 0.8, impact: 1, tuning: tuning, reduced: true)
        check(softMotion.waves.isEmpty, "reduced motion suppresses traveling waves")
        return failures == 0
    }
}
