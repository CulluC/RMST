import AppKit
import CoreGraphics
import CoreMedia
import CoreVideo
import Foundation
@preconcurrency import ScreenCaptureKit

enum CaptureError: LocalizedError, Equatable {
    case permissionDenied
    case displayNotFound(CGDirectDisplayID)
    case noFrameYet

    var errorDescription: String? {
        switch self {
        case .permissionDenied:
            return L10n.errPermissionDenied
        case .displayNotFound(let id):
            return L10n.errDisplayNotFound(id)
        case .noFrameYet:
            return L10n.errNoFrameYet
        }
    }
}

struct OcrPassSnapshot: Sendable {
    let blocks: [OcrTextBlockModel]
    let frameSize: CGSize
    let ocrPassCount: UInt64
    let elapsedMs: Int
    let textChanged: Bool
    let triggerReason: ReadReason
}

/// Structurally isolated ScreenCaptureKit capture backend + non-blocking OCR pump.
/// Excludes RMST's entire process from capture so recognition never feeds on its own overlays.
final class ScreenCaptureBackend: @unchecked Sendable {
    private let sampleQueue = DispatchQueue(label: "com.rmst.capture.samples", qos: .userInitiated)
    private let ocrQueue = DispatchQueue(label: "com.rmst.ocr.worker", qos: .userInitiated)
    private let stateLock = NSLock()
    private let coreSession: CoreSession

    private var stream: SCStream?
    private var outputHandler: StreamOutputHandler?
    private var paused: Bool = false
    private var latestImage: CGImage?
    private var isolationActive: Bool = false
    private var ocrInFlight: Bool = false
    private var ocrPassCount: UInt64 = 0
    private var sessionGeneration: UInt64 = 0
    private var sourceLanguage: SourceLanguage = .auto
    private var orientation: TextOrientation = .horizontal
    private var enableInpaint: Bool = true

    var onFrameStats: (@Sendable (FrameStats, Bool) -> Void)?
    var onOcrResult: (@Sendable (OcrPassSnapshot) -> Void)?
    var onError: (@Sendable (String) -> Void)?

    init(coreSession: CoreSession) {
        self.coreSession = coreSession
    }

    func updateOcrConfig(
        sourceLanguage: SourceLanguage,
        orientation: TextOrientation,
        enableInpaint: Bool
    ) {
        let (image, gen): (CGImage?, UInt64) = stateLock.withLock {
            self.sourceLanguage = sourceLanguage
            self.orientation = orientation
            self.enableInpaint = enableInpaint
            return (self.latestImage, self.sessionGeneration)
        }

        // Immediately re-run OCR on the latest captured frame so switching orientation/language
        // gives instant visual feedback without waiting for screen motion.
        if let cgImage = image {
            let canRun: Bool = stateLock.withLock {
                if ocrInFlight { return false }
                ocrInFlight = true
                return true
            }
            if canRun {
                let frameW = UInt32(cgImage.width)
                let frameH = UInt32(cgImage.height)
                ocrQueue.async { [weak self] in
                    self?.runOcrPass(
                        cgImage: cgImage,
                        frameWidth: frameW,
                        frameHeight: frameH,
                        reason: .initial,
                        expectedGeneration: gen,
                        forceTextChanged: true
                    )
                }
            }
        }
    }

    func setPaused(_ isPaused: Bool) {
        stateLock.withLock {
            paused = isPaused
        }
    }

    func isPaused() -> Bool {
        stateLock.withLock { paused }
    }

    func start(region: SelectedRegion, excludedWindowNumbers: [Int]) async throws {
        await stop()

        let shareable: SCShareableContent
        do {
            shareable = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
        } catch {
            // Querying SCShareableContent is the authoritative ScreenCaptureKit permission check.
            // Request access so macOS registers RMST in System Settings if not yet listed.
            _ = CGRequestScreenCaptureAccess()
            throw CaptureError.permissionDenied
        }
        guard let display = shareable.displays.first(where: { $0.displayID == region.displayID })
                ?? shareable.displays.first else {
            throw CaptureError.displayNotFound(region.displayID)
        }

        let myPID = ProcessInfo.processInfo.processIdentifier
        let filter: SCContentFilter
        if let selfApp = shareable.applications.first(where: { $0.processID == myPID }) {
            filter = SCContentFilter(display: display, excludingApplications: [selfApp], exceptingWindows: [])
        } else {
            let excludedSet = Set(excludedWindowNumbers.map { CGWindowID($0) })
            let excludedWindows = shareable.windows.filter { excludedSet.contains($0.windowID) }
            filter = SCContentFilter(display: display, excludingWindows: excludedWindows)
        }

        let config = SCStreamConfiguration()
        config.pixelFormat = kCVPixelFormatType_32BGRA
        config.sourceRect = region.sourceRect
        config.width = region.pixelWidth
        config.height = region.pixelHeight
        config.minimumFrameInterval = CMTime(value: 150, timescale: 1000)
        config.queueDepth = 3
        config.showsCursor = false

        let handler = StreamOutputHandler(
            onSample: { [weak self] sampleBuffer in
                self?.handleSampleBuffer(sampleBuffer)
            },
            onStreamError: { [weak self] error in
                self?.onError?(error.localizedDescription)
            }
        )

        let stream = SCStream(filter: filter, configuration: config, delegate: handler)
        try stream.addStreamOutput(handler, type: .screen, sampleHandlerQueue: sampleQueue)

        coreSession.reset()
        stateLock.withLock {
            self.stream = stream
            self.outputHandler = handler
            self.paused = false
            self.latestImage = nil
            self.isolationActive = true
            self.ocrInFlight = false
            self.ocrPassCount = 0
            self.sessionGeneration &+= 1
        }

        try await stream.startCapture()
    }

    func stop() async {
        let activeStream = stateLock.withLock { () -> SCStream? in
            let current = stream
            stream = nil
            outputHandler = nil
            isolationActive = false
            ocrInFlight = false
            sessionGeneration &+= 1
            return current
        }

        if let activeStream {
            try? await activeStream.stopCapture()
        }
    }

    func saveLatestSnapshot(to url: URL) throws {
        let image = stateLock.withLock { latestImage }
        guard let image else {
            throw CaptureError.noFrameYet
        }
        let rep = NSBitmapImageRep(cgImage: image)
        guard let pngData = rep.representation(using: .png, properties: [:]) else {
            throw CaptureError.noFrameYet
        }
        try pngData.write(to: url, options: .atomic)
    }

    private func handleSampleBuffer(_ sampleBuffer: CMSampleBuffer) {
        let (isCurrentlyPaused, isolated, generation) = stateLock.withLock {
            (paused, isolationActive, sessionGeneration)
        }
        if isCurrentlyPaused {
            return
        }

        guard let attachments = CMSampleBufferGetSampleAttachmentsArray(sampleBuffer, createIfNecessary: false) as? [[SCStreamFrameInfo: Any]],
              let statusRaw = attachments.first?[.status] as? Int,
              let status = SCFrameStatus(rawValue: statusRaw),
              status == .complete else {
            return
        }

        guard let pixelBuffer = CMSampleBufferGetImageBuffer(sampleBuffer) else {
            return
        }

        CVPixelBufferLockBaseAddress(pixelBuffer, .readOnly)
        defer { CVPixelBufferUnlockBaseAddress(pixelBuffer, .readOnly) }

        guard let baseAddress = CVPixelBufferGetBaseAddress(pixelBuffer) else {
            return
        }

        let width = CVPixelBufferGetWidth(pixelBuffer)
        let height = CVPixelBufferGetHeight(pixelBuffer)
        let bytesPerRow = CVPixelBufferGetBytesPerRow(pixelBuffer)
        let byteCount = bytesPerRow * height

        let bufferPointer = UnsafeBufferPointer(
            start: baseAddress.assumingMemoryBound(to: UInt8.self),
            count: byteCount
        )

        let stats = coreSession.ingestBGRA(
            pixels: bufferPointer,
            width: UInt32(width),
            height: UInt32(height),
            bytesPerRow: UInt32(bytesPerRow)
        )

        // Create CGImage only when we need a snapshot or an OCR pass.
        var snapshotForOcr: CGImage?
        let shouldStartOcr: Bool = {
            guard stats.shouldOcr else { return false }
            return stateLock.withLock {
                if ocrInFlight { return false }
                ocrInFlight = true
                return true
            }
        }()

        if shouldStartOcr || stats.changed || stats.frameIndex == 1 {
            if let cgImage = makeCGImage(from: baseAddress, width: width, height: height, bytesPerRow: bytesPerRow) {
                stateLock.withLock {
                    latestImage = cgImage
                }
                if shouldStartOcr {
                    snapshotForOcr = cgImage
                }
            } else if shouldStartOcr {
                stateLock.withLock { ocrInFlight = false }
            }
        }

        onFrameStats?(stats, isolated)

        if let cgImage = snapshotForOcr {
            let reason = stats.reason
            let frameW = UInt32(width)
            let frameH = UInt32(height)
            ocrQueue.async { [weak self] in
                self?.runOcrPass(
                    cgImage: cgImage,
                    frameWidth: frameW,
                    frameHeight: frameH,
                    reason: reason,
                    expectedGeneration: generation
                )
            }
        }
    }

    private func runOcrPass(
        cgImage: CGImage,
        frameWidth: UInt32,
        frameHeight: UInt32,
        reason: ReadReason,
        expectedGeneration: UInt64,
        forceTextChanged: Bool = false
    ) {
        let (srcLang, ori, inpaintOn) = stateLock.withLock { (sourceLanguage, orientation, enableInpaint) }
        let start = CFAbsoluteTimeGetCurrent()

        let committed: OcrCommitOutput
        if ori.isVertical && ensureMangaOcrLoaded() {
            // Vertical manga mode: run offline RT-DETR detector + manga-ocr CPT-flex in Rust.
            committed = coreSession.recognizeManga(enableInpaint: inpaintOn)
        } else {
            let rawLines = VisionOcrEngine.recognize(
                cgImage: cgImage,
                sourceLanguage: srcLang,
                orientation: ori
            )
            committed = coreSession.commitOcr(
                lines: rawLines,
                frameWidth: frameWidth,
                frameHeight: frameHeight,
                verticalText: ori.isVertical,
                enableInpaint: inpaintOn
            )
        }
        let elapsedMs = Int(((CFAbsoluteTimeGetCurrent() - start) * 1000.0).rounded())

        let passIndex: UInt64? = stateLock.withLock {
            ocrInFlight = false
            guard sessionGeneration == expectedGeneration else { return nil }
            ocrPassCount += 1
            return ocrPassCount
        }

        guard let passIndex else { return }
        let snapshot = OcrPassSnapshot(
            blocks: committed.blocks,
            frameSize: CGSize(width: CGFloat(frameWidth), height: CGFloat(frameHeight)),
            ocrPassCount: passIndex,
            elapsedMs: elapsedMs,
            textChanged: forceTextChanged || committed.textChanged,
            triggerReason: reason
        )
        onOcrResult?(snapshot)
    }

    private func ensureMangaOcrLoaded() -> Bool {
        if CoreBridge.isMangaOcrReady() {
            return true
        }
        guard let assets = CoreBridge.locateMangaAssets() else {
            return false
        }
        let threads = Int32(max(2, min(8, ProcessInfo.processInfo.activeProcessorCount / 2)))
        if let err = CoreBridge.initializeMangaOcr(
            dylibPath: assets.dylibPath,
            modelDir: assets.modelDir,
            threads: threads
        ) {
            onError?(L10n.mangaLoadFailed(err))
            return false
        }
        return true
    }

    private func makeCGImage(
        from baseAddress: UnsafeMutableRawPointer,
        width: Int,
        height: Int,
        bytesPerRow: Int
    ) -> CGImage? {
        let data = Data(bytes: baseAddress, count: bytesPerRow * height)
        guard let provider = CGDataProvider(data: data as CFData) else { return nil }
        let colorSpace = CGColorSpaceCreateDeviceRGB()
        let bitmapInfo = CGBitmapInfo.byteOrder32Little.union(CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedFirst.rawValue))
        return CGImage(
            width: width,
            height: height,
            bitsPerComponent: 8,
            bitsPerPixel: 32,
            bytesPerRow: bytesPerRow,
            space: colorSpace,
            bitmapInfo: bitmapInfo,
            provider: provider,
            decode: nil,
            shouldInterpolate: false,
            intent: .defaultIntent
        )
    }
}

private final class StreamOutputHandler: NSObject, SCStreamOutput, SCStreamDelegate, @unchecked Sendable {
    private let onSample: @Sendable (CMSampleBuffer) -> Void
    private let onStreamError: @Sendable (Error) -> Void

    init(
        onSample: @escaping @Sendable (CMSampleBuffer) -> Void,
        onStreamError: @escaping @Sendable (Error) -> Void
    ) {
        self.onSample = onSample
        self.onStreamError = onStreamError
    }

    func stream(_ stream: SCStream, didOutputSampleBuffer sampleBuffer: CMSampleBuffer, of type: SCStreamOutputType) {
        guard type == .screen else { return }
        onSample(sampleBuffer)
    }

    func stream(_ stream: SCStream, didStopWithError error: Error) {
        onStreamError(error)
    }
}
