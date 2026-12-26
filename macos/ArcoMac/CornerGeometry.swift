import AppKit

/// Coordinates are in logical macOS points, not backing pixels.
enum DisplayCorner: CaseIterable, Hashable {
    case topLeft, topRight, bottomLeft, bottomRight

    var isTop: Bool { self == .topLeft || self == .topRight }
    var isRight: Bool { self == .topRight || self == .bottomRight }

    func frame(in screen: CGRect, radius requested: CGFloat) -> CGRect {
        let safe = requested.isFinite ? requested : 0
        let radius = max(0, min(safe, screen.width / 2, screen.height / 2))
        let x = isRight ? screen.maxX - radius : screen.minX
        let y = isTop ? screen.maxY - radius : screen.minY
        return CGRect(x: x, y: y, width: radius, height: radius)
    }

    /// The opaque part outside a quarter circle. Local coordinates are flipped
    /// (y increases downward); mirrors avoid having four different curves.
    @MainActor
    func mask(in size: CGSize) -> NSBezierPath {
        let w = size.width, h = size.height
        let k: CGFloat = 0.5522847498307936 // quarter-circle cubic approximation
        func point(_ x: CGFloat, _ y: CGFloat) -> CGPoint {
            CGPoint(x: isRight ? w - x : x, y: isTop ? y : h - y)
        }
        let path = NSBezierPath()
        path.move(to: point(0, 0))
        path.line(to: point(w, 0))
        path.curve(to: point(0, h), controlPoint1: point(w * (1 - k), 0),
                   controlPoint2: point(0, h * (1 - k)))
        path.close()
        return path
    }
}

struct CornerPreferences: Equatable {
    static let maxRadius: Double = 64
    static let defaultBottom: Double = 17
    var enabled = true
    var top: Double = 0
    var bottom: Double = CornerPreferences.defaultBottom
    var externalDisplays = true

    static func normalizedRadius(_ value: Double) -> Double {
        value.isFinite ? min(max(value.rounded(), 0), maxRadius) : 0
    }

    func radius(for corner: DisplayCorner) -> CGFloat {
        CGFloat(Self.normalizedRadius(corner.isTop ? top : bottom))
    }

    init() {}

    init(defaults: UserDefaults) {
        defaults.register(defaults: [
            "roundingEnabled": true, "topRadius": 0.0,
            "bottomRadius": Self.defaultBottom, "externalDisplays": true
        ])
        enabled = defaults.bool(forKey: "roundingEnabled")
        top = Self.normalizedRadius(defaults.double(forKey: "topRadius"))
        bottom = Self.normalizedRadius(defaults.double(forKey: "bottomRadius"))
        externalDisplays = defaults.bool(forKey: "externalDisplays")
    }

    func save(to defaults: UserDefaults) {
        defaults.set(enabled, forKey: "roundingEnabled")
        defaults.set(Self.normalizedRadius(top), forKey: "topRadius")
        defaults.set(Self.normalizedRadius(bottom), forKey: "bottomRadius")
        defaults.set(externalDisplays, forKey: "externalDisplays")
    }
}

@MainActor
enum GeometrySelfTests {
    static func run() -> Bool {
        var failed = 0
        func check(_ condition: @autoclosure () -> Bool, _ name: String) {
            if !condition() {
                failed += 1
                print("FAIL: \(name)")
            } else {
                print("PASS: \(name)")
            }
        }
        let screen = CGRect(x: -1440, y: -100, width: 1440, height: 900)
        check(DisplayCorner.bottomLeft.frame(in: screen, radius: 17) ==
              CGRect(x: -1440, y: -100, width: 17, height: 17), "bottom-left / negative origin")
        check(DisplayCorner.bottomRight.frame(in: screen, radius: 17) ==
              CGRect(x: -17, y: -100, width: 17, height: 17), "bottom-right")
        check(DisplayCorner.topLeft.frame(in: screen, radius: 17) ==
              CGRect(x: -1440, y: 783, width: 17, height: 17), "top-left")
        check(DisplayCorner.topRight.frame(in: screen, radius: 17) ==
              CGRect(x: -17, y: 783, width: 17, height: 17), "top-right")
        check(DisplayCorner.topRight.frame(in: screen, radius: 9999).width == 450, "radius clamps to screen")
        check(DisplayCorner.bottomLeft.frame(in: screen, radius: -10).isEmpty, "negative radius clamps")
        check(DisplayCorner.bottomLeft.frame(in: screen, radius: .nan).isEmpty, "invalid radius clamps")
        let p = CornerPreferences()
        check(p.enabled && p.top == 0 && p.bottom == 17 && p.externalDisplays, "bottom-only defaults")
        check(p.radius(for: .topRight) == 0 && p.radius(for: .bottomRight) == 17, "independent radii")
        check(CornerPreferences.normalizedRadius(100) == 64, "maximum point value")
        check(CornerPreferences.normalizedRadius(.infinity) == 0, "invalid preference")
        check(CornerPreferences.normalizedRadius(17.3) == 17, "whole points")
        let size = CGSize(width: 17, height: 17)
        for corner in DisplayCorner.allCases {
            let path = corner.mask(in: size)
            let outside = CGPoint(x: corner.isRight ? 16.5 : 0.5, y: corner.isTop ? 0.5 : 16.5)
            let inside = CGPoint(x: corner.isRight ? 0.5 : 16.5, y: corner.isTop ? 16.5 : 0.5)
            check(path.contains(outside) && !path.contains(inside), "mask orientation / \(corner)")
        }
        let suite = "com.gleptech.arco.mac.tests.\(UUID().uuidString)"
        if let defaults = UserDefaults(suiteName: suite) {
            defer { defaults.removePersistentDomain(forName: suite) }
            var saved = CornerPreferences()
            saved.enabled = false
            saved.top = 12
            saved.bottom = 24
            saved.externalDisplays = false
            saved.save(to: defaults)
            check(CornerPreferences(defaults: defaults) == saved, "preferences round trip")
        } else {
            check(false, "temporary preference suite")
        }
        print(failed == 0 ? "Arco geometry and preference checks passed." : "\(failed) check(s) failed.")
        return failed == 0
    }
}
