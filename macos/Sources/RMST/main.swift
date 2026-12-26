import AppKit
import Foundation

if let idx = CommandLine.arguments.firstIndex(of: "--manga-ocr-image"), idx + 1 < CommandLine.arguments.count {
    let path = CommandLine.arguments[idx + 1]
    guard let assets = CoreBridge.locateMangaAssets() else {
        fputs("Manga ONNX assets not found.\n", stderr)
        exit(1)
    }
    let t0 = CFAbsoluteTimeGetCurrent()
    let threads = Int32(max(2, min(8, ProcessInfo.processInfo.activeProcessorCount / 2)))
    if let err = CoreBridge.initializeMangaOcr(dylibPath: assets.dylibPath, modelDir: assets.modelDir, threads: threads) {
        fputs("Failed to initialize manga OCR: \(err)\n", stderr)
        exit(1)
    }
    let loadMs = Int(((CFAbsoluteTimeGetCurrent() - t0) * 1000).rounded())
    print("Manga ONNX loaded in \(loadMs)ms (threads=\(threads))")

    guard let nsImage = NSImage(contentsOfFile: path),
          let cgImage = nsImage.cgImage(forProposedRect: nil, context: nil, hints: nil) else {
        fputs("Failed to load image: \(path)\n", stderr)
        exit(1)
    }
    let w = cgImage.width
    let h = cgImage.height
    var bgra = [UInt8](repeating: 0, count: w * h * 4)
    let colorSpace = CGColorSpaceCreateDeviceRGB()
    let bitmapInfo = CGBitmapInfo.byteOrder32Little.union(CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedFirst.rawValue))
    let drew: Bool = bgra.withUnsafeMutableBytes { rawBuf in
        guard let ctx = CGContext(
            data: rawBuf.baseAddress, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4,
            space: colorSpace, bitmapInfo: bitmapInfo.rawValue
        ) else {
            return false
        }
        ctx.draw(cgImage, in: CGRect(x: 0, y: 0, width: w, height: h))
        return true
    }
    guard drew else {
        fputs("Failed to draw image\n", stderr)
        exit(1)
    }

    let session = CoreSession()
    bgra.withUnsafeBufferPointer { buf in
        _ = session.ingestBGRA(pixels: buf, width: UInt32(w), height: UInt32(h), bytesPerRow: UInt32(w * 4))
    }
    let t1 = CFAbsoluteTimeGetCurrent()
    let out = session.recognizeManga(enableInpaint: true)
    let runMs = Int(((CFAbsoluteTimeGetCurrent() - t1) * 1000).rounded())
    print("Image \(w)x\(h) -> \(out.blocks.count) blocks in \(runMs)ms:")
    for (i, b) in out.blocks.enumerated() {
        let r = b.rect
        print(String(format: "  [%d] (%.0f,%.0f %.0fx%.0f) conf=%.2f plate=%@ | %@",
                     i, r.minX, r.minY, r.width, r.height, b.confidence,
                     b.repairedPlate != nil ? "yes" : "no", b.text))
    }
    exit(0)
}

if let idx = CommandLine.arguments.firstIndex(of: "--ocr-image"), idx + 1 < CommandLine.arguments.count {
    let path = CommandLine.arguments[idx + 1]
    guard let nsImage = NSImage(contentsOfFile: path),
          let cgImage = nsImage.cgImage(forProposedRect: nil, context: nil, hints: nil) else {
        fputs("Failed to load image: \(path)\n", stderr)
        exit(1)
    }
    let vertical = CommandLine.arguments.contains("--vertical")
    let sourceLang: SourceLanguage = {
        if let lIdx = CommandLine.arguments.firstIndex(of: "--lang"), lIdx + 1 < CommandLine.arguments.count {
            return SourceLanguage(rawValue: CommandLine.arguments[lIdx + 1]) ?? .auto
        }
        return .auto
    }()
    let rawLines = VisionOcrEngine.recognize(
        cgImage: cgImage,
        sourceLanguage: sourceLang,
        orientation: vertical ? .vertical : .horizontal
    )
    print("Image: \(cgImage.width)x\(cgImage.height), lang=\(sourceLang.rawValue), vertical=\(vertical), raw lines: \(rawLines.count)")
    for (i, line) in rawLines.enumerated() {
        let r = line.rect
        print(String(format: "  raw[%d] y=%.1f..%.1f (h=%.1f) x=%.1f..%.1f (w=%.1f) conf=%.2f | %@",
                     i, r.minY, r.maxY, r.height, r.minX, r.maxX, r.width, line.confidence, line.text))
    }
    let session = CoreSession()
    // Feed BGRA pixels into session first so colors & bands run identically to live mode.
    let w = cgImage.width
    let h = cgImage.height
    var bgra = [UInt8](repeating: 0, count: w * h * 4)
    let colorSpace = CGColorSpaceCreateDeviceRGB()
    let bitmapInfo = CGBitmapInfo.byteOrder32Little.union(CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedFirst.rawValue))
    if let ctx = CGContext(
        data: &bgra,
        width: w,
        height: h,
        bitsPerComponent: 8,
        bytesPerRow: w * 4,
        space: colorSpace,
        bitmapInfo: bitmapInfo.rawValue
    ) {
        ctx.draw(cgImage, in: CGRect(x: 0, y: 0, width: w, height: h))
        bgra.withUnsafeBufferPointer { buf in
            _ = session.ingestBGRA(pixels: buf, width: UInt32(w), height: UInt32(h), bytesPerRow: UInt32(w * 4))
        }
    }
    let committed = session.commitOcr(lines: rawLines, frameWidth: UInt32(w), frameHeight: UInt32(h), verticalText: vertical)
    print("Grouped blocks: \(committed.blocks.count)")
    for (i, block) in committed.blocks.enumerated() {
        let r = block.rect
        print(String(format: "  block[%d] lines=%d y=%.1f..%.1f x=%.1f..%.1f | %@",
                     i, block.lineCount, r.minY, r.maxY, r.minX, r.maxX, block.text))
    }
    exit(0)
}

@MainActor
func runApp() {
    let app = NSApplication.shared
    let delegate = AppDelegate()
    app.delegate = delegate
    app.run()
}

runApp()
