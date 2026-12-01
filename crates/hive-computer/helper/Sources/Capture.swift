// What the helper sees. ScreenCaptureKit asks the owner for Screen Recording
// when it is called without the grant, so both doors into it check the
// grant first; `screenshot` and `check` go through the same two functions.

import CoreGraphics
import CryptoKit
import Foundation
import ImageIO
import ScreenCaptureKit

/// What a completion handler on another queue hands back to the main thread.
final class Slot<Value>: @unchecked Sendable {
    private let lock = NSLock()
    private var value: Value?

    func put(_ new: Value) {
        lock.lock()
        value = new
        lock.unlock()
    }

    func take() -> Value? {
        lock.lock()
        defer { lock.unlock() }
        return value
    }
}

struct Shot {
    let jpeg: Data
    let width: Int
    let height: Int
    /// The consented apps that had a window in the picture.
    let apps: [String]

    var sha256: String {
        SHA256.hash(data: jpeg).map { String(format: "%02x", $0) }.joined()
    }
}

enum Capture {
    static let waitSeconds = 8.0
    private static let noGrant = Refusal(.notGrantedScreen, "Hive Computer Use has no Screen Recording permission")

    private static func words(_ error: Error?) -> String {
        guard let error = error as NSError? else { return "no reason given" }
        return "\(displayText(error.domain, limit: 60)) \(error.code)"
    }

    /// The windows, apps and displays macOS lets this helper capture; also
    /// the windows that are not on screen now, so that one which shows the
    /// Hive console is left out even when it comes up a moment later.
    static func content() -> Result<SCShareableContent, Refusal> {
        guard Platform.screenGranted() else { return .failure(noGrant) }
        let slot = Slot<Result<SCShareableContent, Refusal>>()
        SCShareableContent.getExcludingDesktopWindows(true, onScreenWindowsOnly: false) { content, error in
            if let content {
                slot.put(.success(content))
            } else {
                slot.put(.failure(Refusal(.failed, "macOS did not list what is on screen (\(words(error)))")))
            }
        }
        _ = Platform.pump(upTo: waitSeconds) { slot.take() != nil }
        return slot.take() ?? .failure(Refusal(.failed, "macOS did not list what is on screen in \(Int(waitSeconds)) seconds"))
    }

    /// One picture of what `filter` lets through, without the pointer.
    static func image(_ filter: SCContentFilter, width: Int, height: Int) -> Result<CGImage, Refusal> {
        guard Platform.screenGranted() else { return .failure(noGrant) }
        let configuration = SCStreamConfiguration()
        configuration.width = max(1, width)
        configuration.height = max(1, height)
        configuration.showsCursor = false
        configuration.scalesToFit = true
        configuration.capturesAudio = false
        configuration.ignoreShadowsSingleWindow = true
        // The background stays clear here; `flat` puts the picture on black.
        let slot = Slot<Result<CGImage, Refusal>>()
        SCScreenshotManager.captureImage(contentFilter: filter, configuration: configuration) { image, error in
            if let image {
                slot.put(.success(image))
            } else {
                slot.put(.failure(Refusal(.failed, "macOS did not take the picture (\(words(error)))")))
            }
        }
        _ = Platform.pump(upTo: waitSeconds) { slot.take() != nil }
        return slot.take() ?? .failure(Refusal(.failed, "macOS did not take the picture in \(Int(waitSeconds)) seconds"))
    }

    /// The picture at this size, opaque, on black.
    static func flat(_ image: CGImage?, width: Int, height: Int) -> CGImage? {
        guard let space = CGColorSpace(name: CGColorSpace.sRGB),
              let context = CGContext(data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
                                      space: space, bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)
        else { return nil }
        let box = CGRect(x: 0, y: 0, width: width, height: height)
        context.setFillColor(CGColor(gray: 0, alpha: 1))
        context.fill(box)
        if let image {
            context.interpolationQuality = .high
            context.draw(image, in: box)
        }
        return context.makeImage()
    }

    /// The picture's pixels in sRGB, to look at one of them.
    static func bitmap(_ image: CGImage) -> Bitmap? {
        let width = image.width
        let height = image.height
        guard width > 0, height > 0, width <= 8192, height <= 8192,
              let space = CGColorSpace(name: CGColorSpace.sRGB),
              let context = CGContext(data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
                                      space: space, bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)
        else { return nil }
        context.setFillColor(CGColor(gray: 0, alpha: 1))
        context.fill(CGRect(x: 0, y: 0, width: width, height: height))
        context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
        guard let data = context.data else { return nil }
        let count = context.bytesPerRow * height
        let bytes = [UInt8](UnsafeBufferPointer(start: data.assumingMemoryBound(to: UInt8.self), count: count))
        return Bitmap(width: width, height: height, bytesPerRow: context.bytesPerRow, bytes: bytes)
    }

    static func jpeg(_ image: CGImage, quality: Double) -> Data? {
        let data = NSMutableData()
        guard let destination = CGImageDestinationCreateWithData(data, "public.jpeg" as CFString, 1, nil) else { return nil }
        CGImageDestinationAddImage(destination, image, [kCGImageDestinationLossyCompressionQuality: quality] as CFDictionary)
        guard CGImageDestinationFinalize(destination) else { return nil }
        return data as Data
    }

    /// The main display with the windows of the consented apps and nothing
    /// else: no other app, no desktop, no menu bar, no pointer, and no
    /// window that shows the Hive console.
    static func screenshot(consent: Consent, maxSide: Int?, display: (bounds: CGRect, info: DisplayInfo)) -> Result<Shot, Refusal> {
        let content: SCShareableContent
        switch self.content() {
        case .success(let listed): content = listed
        case .failure(let refusal): return .failure(refusal)
        }
        guard let main = content.displays.first(where: { $0.displayID == CGMainDisplayID() }) else {
            return .failure(Refusal(.failed, "the main display is not among what macOS lists"))
        }
        func allowed(_ id: String) -> Bool { consent.covers(id) && neverAllowed(id) == nil }
        let apps = content.applications.filter { allowed($0.bundleIdentifier) }
        let theirs = content.windows.filter { window in
            guard let owner = window.owningApplication else { return false }
            return allowed(owner.bundleIdentifier)
        }
        let console = theirs.filter { consoleLike($0.title ?? "") }
        let shown = theirs.filter { window in
            window.isOnScreen && !consoleLike(window.title ?? "") && window.frame.width >= 1
                && window.frame.height >= 1 && window.frame.intersects(display.bounds)
        }

        let size = targetSize(pixelWidth: Int((display.bounds.width * display.info.scale).rounded()),
                              pixelHeight: Int((display.bounds.height * display.info.scale).rounded()), maxSide: maxSide)
        var picture: CGImage?
        if !apps.isEmpty {
            let filter = SCContentFilter(display: main, including: apps, exceptingWindows: console)
            switch image(filter, width: size.width, height: size.height) {
            case .success(let taken): picture = taken
            case .failure(let refusal): return .failure(refusal)
            }
        }
        // A window that was not left out and shows the console by now (a tab
        // was switched while the picture was taken): the picture is dropped.
        let excepted = Set(console.map(\.windowID))
        let late = Platform.windows().contains { window in
            allowed(window.bundleID) && consoleLike(window.title) && !excepted.contains(window.id)
        }
        if late {
            return .failure(Refusal(.console, "a window began to show the Hive console while the picture was taken"))
        }
        // With no consented app running nothing is asked of ScreenCaptureKit:
        // the picture is blank.
        let fitted = fitJPEG(width: size.width, height: size.height, limit: maxJPEGBytes) { width, height, quality in
            flat(picture, width: width, height: height).flatMap { jpeg($0, quality: quality) }
        }
        guard let fitted else {
            return .failure(Refusal(.failed, "the picture could not be made to fit \(maxJPEGBytes) bytes"))
        }
        let ids = consent.apps.filter { id in
            shown.contains { $0.owningApplication?.bundleIdentifier.lowercased() == id.lowercased() }
        }
        return .success(Shot(jpeg: fitted.data, width: fitted.width, height: fitted.height, apps: ids))
    }
}
