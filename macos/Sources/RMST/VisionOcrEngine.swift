import CoreGraphics
import Foundation
import Vision

/// macOS native local OCR provider backed by Apple Vision (Revision 3 for vertical CJK support).
/// Returns raw line bounding boxes in top-left physical pixels so Rust `rmst-core` owns
/// all geometric grouping (horizontal & vertical RTL), text-band tracking, and similarity deduplication.
enum VisionOcrEngine {
    static func recognize(
        cgImage: CGImage,
        sourceLanguage: SourceLanguage = .auto,
        orientation: TextOrientation = .horizontal
    ) -> [RawOcrLineInput] {
        let request = VNRecognizeTextRequest()
        request.revision = VNRecognizeTextRequestRevision3
        request.recognitionLevel = .accurate
        request.usesLanguageCorrection = true
        request.minimumTextHeight = 0.012

        if let locked = sourceLanguage.visionLanguages {
            request.recognitionLanguages = locked
            request.automaticallyDetectsLanguage = false
        } else if orientation.isVertical {
            // Vertical manga/books are overwhelmingly Japanese or Traditional Chinese;
            // prioritizing ja-JP prevents vertical Japanese kanji from being misclassified as horizontal zh-Hans.
            request.automaticallyDetectsLanguage = false
            request.recognitionLanguages = ["ja-JP", "zh-Hant", "zh-Hans"]
        } else {
            request.automaticallyDetectsLanguage = true
            request.recognitionLanguages = ["en-US", "zh-Hans", "zh-Hant", "ja-JP", "ko-KR"]
        }

        let handler = VNImageRequestHandler(cgImage: cgImage, options: [:])
        do {
            try handler.perform([request])
        } catch {
            return []
        }

        guard let observations = request.results else { return [] }
        let imgW = Float(cgImage.width)
        let imgH = Float(cgImage.height)

        var lines: [RawOcrLineInput] = []
        lines.reserveCapacity(observations.count)

        for obs in observations {
            guard let top = obs.topCandidates(1).first else { continue }
            let trimmed = top.string.trimmingCharacters(in: .whitespacesAndNewlines)
            if trimmed.isEmpty { continue }

            // Vision boundingBox is normalized [0, 1] with origin at bottom-left.
            // Convert to top-left physical pixel coordinates expected by `rmst-core`.
            let bb = obs.boundingBox
            let x = Float(bb.origin.x) * imgW
            let y = Float(1.0 - bb.origin.y - bb.size.height) * imgH
            let w = Float(bb.size.width) * imgW
            let h = Float(bb.size.height) * imgH

            lines.append(
                RawOcrLineInput(
                    text: trimmed,
                    rect: CGRect(x: CGFloat(x), y: CGFloat(y), width: CGFloat(w), height: CGFloat(h)),
                    confidence: top.confidence
                )
            )
        }

        return lines
    }
}
