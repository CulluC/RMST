import AppKit
import CoreGraphics
import CRMSTCore
import Foundation

struct RGBAColor: Sendable, Equatable {
    let r: UInt8
    let g: UInt8
    let b: UInt8
    let a: UInt8

    var nsColor: NSColor {
        NSColor(
            srgbRed: CGFloat(r) / 255.0,
            green: CGFloat(g) / 255.0,
            blue: CGFloat(b) / 255.0,
            alpha: CGFloat(a) / 255.0
        )
    }
}

enum ReadReason: UInt32, Sendable {
    case none = 0
    case initial = 1
    case settled = 2
    case unsettledTimeout = 3
    case fullRescan = 4
    case idleScan = 5

    var label: String {
        switch self {
        case .none: return L10n.t("Skip", "跳过")
        case .initial: return L10n.t("Initial", "首次读取")
        case .settled: return L10n.t("Settled", "变化稳定")
        case .unsettledTimeout: return L10n.t("Motion", "动态强制读")
        case .fullRescan: return L10n.t("Rescan", "全区复检")
        case .idleScan: return L10n.t("Idle", "静默巡检")
        }
    }
}

struct FrameStats: Sendable {
    let frameIndex: UInt64
    let width: UInt32
    let height: UInt32
    let meanLuma: UInt8
    let changed: Bool
    let changedPercent: UInt8
    let shouldOcr: Bool
    let watchingBands: Bool
    let reason: ReadReason
}

struct RawOcrLineInput: Sendable {
    let text: String
    let rect: CGRect
    let confidence: Float
}

struct RepairedPlate: @unchecked Sendable {
    let image: CGImage
    let rect: CGRect
}

struct OcrTextBlockModel: Sendable {
    let text: String
    let rect: CGRect
    let lineCount: UInt32
    let glyphHeight: Float
    let confidence: Float
    let bgColor: RGBAColor
    let textColor: RGBAColor
    let repairedPlate: RepairedPlate?
}

struct OcrCommitOutput: Sendable {
    let blocks: [OcrTextBlockModel]
    let textChanged: Bool
}

enum CoreBridge {
    static func version() -> String {
        guard let ptr = rmst_core_version() else {
            return "unknown"
        }
        defer { rmst_string_free(ptr) }
        return String(cString: ptr)
    }

    static func isMangaOcrReady() -> Bool {
        rmst_manga_is_ready()
    }

    static func initializeMangaOcr(dylibPath: String, modelDir: String, threads: Int32 = 4) -> String? {
        return dylibPath.withCString { cDylib in
            modelDir.withCString { cDir in
                guard let errPtr = rmst_manga_init(cDylib, cDir, threads) else {
                    return nil
                }
                defer { rmst_string_free(errPtr) }
                return String(cString: errPtr)
            }
        }
    }

    /// Searches standard bundle and development locations for `libonnxruntime` and `models/manga-vertical`.
    static func locateMangaAssets() -> (dylibPath: String, modelDir: String)? {
        let fm = FileManager.default
        let exeURL = Bundle.main.executableURL ?? URL(fileURLWithPath: CommandLine.arguments[0])
        let bundleContents = exeURL.deletingLastPathComponent().deletingLastPathComponent()
        let repoRootFromApp = bundleContents.deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()

        let dylibCandidates = [
            bundleContents.appendingPathComponent("Frameworks/libonnxruntime.1.19.2.dylib").path,
            repoRootFromApp.appendingPathComponent("runtime/onnxruntime/lib/libonnxruntime.1.19.2.dylib").path,
            "/Users/lucifia/Downloads/RMST/rmst/runtime/onnxruntime/lib/libonnxruntime.1.19.2.dylib",
        ]
        let modelCandidates = [
            bundleContents.appendingPathComponent("Resources/models/manga-vertical").path,
            repoRootFromApp.appendingPathComponent("models/manga-vertical").path,
            FileManager.default.homeDirectoryForCurrentUser
                .appendingPathComponent("Library/Application Support/RMST/models/manga-vertical").path,
            "/Users/lucifia/Downloads/RMST/rmst/models/manga-vertical",
        ]

        guard let dylib = dylibCandidates.first(where: { fm.fileExists(atPath: $0) }),
              let modelDir = modelCandidates.first(where: {
                  fm.fileExists(atPath: URL(fileURLWithPath: $0).appendingPathComponent("detector.onnx").path)
                  && fm.fileExists(atPath: URL(fileURLWithPath: $0).appendingPathComponent("vocab.txt").path)
              }) else {
            return nil
        }
        return (dylib, modelDir)
    }
}

/// Thread-safe Swift wrapper around the Rust `RmstSession` handle.
final class CoreSession: @unchecked Sendable {
    private let lock = NSLock()
    private var raw: OpaquePointer?

    init() {
        self.raw = rmst_session_new()
    }

    deinit {
        lock.withLock {
            if let raw {
                rmst_session_free(raw)
                self.raw = nil
            }
        }
    }

    func reset() {
        lock.withLock {
            if let raw {
                rmst_session_reset(raw)
            }
        }
    }

    func cacheGet(key: String) -> String? {
        lock.withLock {
            guard let raw else { return nil }
            return key.withCString { cKey in
                guard let ptr = rmst_cache_get(raw, cKey) else { return nil }
                defer { rmst_string_free(ptr) }
                return String(cString: ptr)
            }
        }
    }

    func cachePut(key: String, value: String) {
        lock.withLock {
            guard let raw else { return }
            key.withCString { cKey in
                value.withCString { cVal in
                    rmst_cache_put(raw, cKey, cVal)
                }
            }
        }
    }

    func cacheClear() {
        lock.withLock {
            if let raw {
                rmst_cache_clear(raw)
            }
        }
    }

    func ingestBGRA(
        pixels: UnsafeBufferPointer<UInt8>,
        width: UInt32,
        height: UInt32,
        bytesPerRow: UInt32
    ) -> FrameStats {
        lock.withLock {
            guard let raw, let base = pixels.baseAddress else {
                return FrameStats(
                    frameIndex: 0,
                    width: 0,
                    height: 0,
                    meanLuma: 0,
                    changed: false,
                    changedPercent: 0,
                    shouldOcr: false,
                    watchingBands: false,
                    reason: .none
                )
            }
            let stats = rmst_session_ingest_bgra(raw, base, pixels.count, width, height, bytesPerRow)
            return FrameStats(
                frameIndex: stats.frame_index,
                width: stats.width,
                height: stats.height,
                meanLuma: stats.mean_luma,
                changed: stats.changed,
                changedPercent: stats.changed_percent,
                shouldOcr: stats.should_ocr,
                watchingBands: stats.watching_bands,
                reason: ReadReason(rawValue: stats.reason.rawValue) ?? .none
            )
        }
    }

    func commitOcr(
        lines: [RawOcrLineInput],
        frameWidth: UInt32,
        frameHeight: UInt32,
        verticalText: Bool = false,
        enableInpaint: Bool = true
    ) -> OcrCommitOutput {
        lock.withLock {
            guard let raw else {
                return OcrCommitOutput(blocks: [], textChanged: false)
            }

            var cStrings: [UnsafeMutablePointer<CChar>] = []
            cStrings.reserveCapacity(lines.count)
            var ffiLines: [RmstRawOcrLine] = []
            ffiLines.reserveCapacity(lines.count)

            for line in lines {
                guard let dup = strdup(line.text) else { continue }
                cStrings.append(dup)
                ffiLines.append(
                    RmstRawOcrLine(
                        text: UnsafePointer(dup),
                        bounds: RmstRect(
                            x: Float(line.rect.origin.x),
                            y: Float(line.rect.origin.y),
                            width: Float(line.rect.size.width),
                            height: Float(line.rect.size.height)
                        ),
                        confidence: line.confidence
                    )
                )
            }

            defer {
                for ptr in cStrings {
                    free(ptr)
                }
            }

            let committed: RmstOcrCommitResult = ffiLines.withUnsafeBufferPointer { buf in
                rmst_session_commit_ocr(
                    raw,
                    buf.baseAddress,
                    buf.count,
                    frameWidth,
                    frameHeight,
                    verticalText,
                    enableInpaint
                )
            }
            defer { rmst_ocr_result_free(committed) }
            return Self.unpackOcrResult(committed)
        }
    }

    func recognizeManga(enableInpaint: Bool = true) -> OcrCommitOutput {
        lock.withLock {
            guard let raw else {
                return OcrCommitOutput(blocks: [], textChanged: false)
            }
            let committed = rmst_session_recognize_manga(raw, enableInpaint)
            defer { rmst_ocr_result_free(committed) }
            return Self.unpackOcrResult(committed)
        }
    }

    private static func unpackOcrResult(_ committed: RmstOcrCommitResult) -> OcrCommitOutput {
        var blocks: [OcrTextBlockModel] = []
        if let base = committed.blocks, committed.block_count > 0 {
            blocks.reserveCapacity(committed.block_count)
            for i in 0..<committed.block_count {
                let b = base[i]
                let text = b.text.map { String(cString: $0) } ?? ""
                var plate: RepairedPlate?
                if let rgbaPtr = b.patch_rgba,
                   b.patch_rgba_len > 0,
                   b.patch_width > 0,
                   b.patch_height > 0,
                   let cgImg = Self.makeCGImageFromRGBA(
                       ptr: rgbaPtr,
                       length: b.patch_rgba_len,
                       width: Int(b.patch_width),
                       height: Int(b.patch_height)
                   ) {
                    plate = RepairedPlate(
                        image: cgImg,
                        rect: CGRect(
                            x: CGFloat(b.patch_bounds.x),
                            y: CGFloat(b.patch_bounds.y),
                            width: CGFloat(b.patch_bounds.width),
                            height: CGFloat(b.patch_bounds.height)
                        )
                    )
                }
                blocks.append(
                    OcrTextBlockModel(
                        text: text,
                        rect: CGRect(
                            x: CGFloat(b.bounds.x),
                            y: CGFloat(b.bounds.y),
                            width: CGFloat(b.bounds.width),
                            height: CGFloat(b.bounds.height)
                        ),
                        lineCount: b.line_count,
                        glyphHeight: b.glyph_height,
                        confidence: b.confidence,
                        bgColor: RGBAColor(r: b.bg_color.r, g: b.bg_color.g, b: b.bg_color.b, a: b.bg_color.a),
                        textColor: RGBAColor(r: b.text_color.r, g: b.text_color.g, b: b.text_color.b, a: b.text_color.a),
                        repairedPlate: plate
                    )
                )
            }
        }
        return OcrCommitOutput(blocks: blocks, textChanged: committed.text_changed)
    }

    private static func makeCGImageFromRGBA(
        ptr: UnsafePointer<UInt8>,
        length: Int,
        width: Int,
        height: Int
    ) -> CGImage? {
        let data = Data(bytes: ptr, count: length)
        guard let provider = CGDataProvider(data: data as CFData) else { return nil }
        let colorSpace = CGColorSpaceCreateDeviceRGB()
        let bitmapInfo = CGBitmapInfo.byteOrder32Big.union(
            CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue)
        )
        return CGImage(
            width: width,
            height: height,
            bitsPerComponent: 8,
            bitsPerPixel: 32,
            bytesPerRow: width * 4,
            space: colorSpace,
            bitmapInfo: bitmapInfo,
            provider: provider,
            decode: nil,
            shouldInterpolate: true,
            intent: .defaultIntent
        )
    }
}
