import CryptoKit
import Foundation

struct TranslatedTextBlock: Sendable {
    let original: OcrTextBlockModel
    let translatedText: String
    let untranslated: Bool
}

struct TranslationBatchResult: Sendable {
    let blocks: [TranslatedTextBlock]
    let engineLabel: String
    let fallbackUsed: Bool
    let fromCacheCount: Int
    let elapsedMs: Int
    let errorMessage: String?
}

enum TranslatorError: LocalizedError {
    case invalidEndpoint(String)
    case httpStatus(Int, String)
    case malformedResponse(String)

    var errorDescription: String? {
        switch self {
        case .invalidEndpoint(let url): return L10n.errInvalidEndpoint(url)
        case .httpStatus(let code, let detail): return "HTTP \(code): \(detail)"
        case .malformedResponse(let msg): return L10n.errMalformedResponse(msg)
        }
    }
}

/// Multi-engine batch translator backed by `rmst-core`'s bounded session cache.
/// Supports Microsoft (free batch), Google Web (free batch), and OpenAI-compatible APIs,
/// with automatic retry & free-engine fallback (Microsoft <-> Google).
final class TranslatorService: @unchecked Sendable {
    private let session: URLSession
    private let coreSession: CoreSession

    init(coreSession: CoreSession) {
        self.coreSession = coreSession
        let config = URLSessionConfiguration.default
        config.timeoutIntervalForRequest = 10
        config.timeoutIntervalForResource = 15
        config.httpAdditionalHeaders = [
            "User-Agent": "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
        ]
        self.session = URLSession(configuration: config)
    }

    func clearCache() {
        coreSession.cacheClear()
    }

    func translate(
        blocks: [OcrTextBlockModel],
        settings: TranslationSettings
    ) async -> TranslationBatchResult {
        let start = CFAbsoluteTimeGetCurrent()
        if blocks.isEmpty {
            return TranslationBatchResult(
                blocks: [],
                engineLabel: settings.provider.shortName,
                fallbackUsed: false,
                fromCacheCount: 0,
                elapsedMs: 0,
                errorMessage: nil
            )
        }

        let cachePrefix = cacheNamespace(settings)
        var resolved = [String?](repeating: nil, count: blocks.count)
        var missingIndices: [Int] = []
        var cacheHits = 0

        for (i, block) in blocks.enumerated() {
            let trimmed = block.text.trimmingCharacters(in: .whitespacesAndNewlines)
            if trimmed.isEmpty || isPureNumericOrSymbol(trimmed) {
                resolved[i] = trimmed
                continue
            }
            let key = "\(cachePrefix)|\(trimmed)"
            if let cached = coreSession.cacheGet(key: key) {
                resolved[i] = cached
                cacheHits += 1
            } else {
                missingIndices.append(i)
            }
        }

        if missingIndices.isEmpty {
            let output = blocks.enumerated().map { idx, block in
                TranslatedTextBlock(original: block, translatedText: resolved[idx] ?? block.text, untranslated: false)
            }
            let elapsed = Int(((CFAbsoluteTimeGetCurrent() - start) * 1000.0).rounded())
            return TranslationBatchResult(
                blocks: output,
                engineLabel: "\(settings.provider.shortName)·\(L10n.labelCache)",
                fallbackUsed: false,
                fromCacheCount: cacheHits,
                elapsedMs: elapsed,
                errorMessage: nil
            )
        }

        let textsToTranslate = missingIndices.map { blocks[$0].text }
        var engineLabel = settings.provider.shortName
        var fallbackUsed = false
        var errorMessage: String?

        do {
            let (translations, usedName, usedFallback) = try await dispatchWithFallback(
                texts: textsToTranslate,
                settings: settings
            )
            engineLabel = usedName
            fallbackUsed = usedFallback

            for (offset, blockIdx) in missingIndices.enumerated() {
                if offset < translations.count {
                    let translated = translations[offset].trimmingCharacters(in: .whitespacesAndNewlines)
                    if !translated.isEmpty {
                        resolved[blockIdx] = translated
                        let key = "\(cachePrefix)|\(blocks[blockIdx].text.trimmingCharacters(in: .whitespacesAndNewlines))"
                        coreSession.cachePut(key: key, value: translated)
                    }
                }
            }
        } catch {
            errorMessage = error.localizedDescription
        }

        let output = blocks.enumerated().map { idx, block -> TranslatedTextBlock in
            if let text = resolved[idx] {
                return TranslatedTextBlock(original: block, translatedText: text, untranslated: false)
            }
            return TranslatedTextBlock(original: block, translatedText: block.text, untranslated: true)
        }

        let elapsed = Int(((CFAbsoluteTimeGetCurrent() - start) * 1000.0).rounded())
        return TranslationBatchResult(
            blocks: output,
            engineLabel: engineLabel,
            fallbackUsed: fallbackUsed,
            fromCacheCount: cacheHits,
            elapsedMs: elapsed,
            errorMessage: errorMessage
        )
    }

    private func dispatchWithFallback(
        texts: [String],
        settings: TranslationSettings
    ) async throws -> (answers: [String], engineName: String, fallbackUsed: Bool) {
        switch settings.provider {
        case .openAi:
            // User-configured OpenAI does not silently fall back to public free engines.
            let answers = try await translateOpenAI(texts: texts, target: settings.targetLanguage, config: settings.openAi)
            return (answers, "OpenAI(\(settings.openAi.model))", false)

        case .microsoft:
            do {
                let answers = try await translateMicrosoft(texts: texts, target: settings.targetLanguage)
                return (answers, "Microsoft", false)
            } catch {
                // Retry primary once before switching voice.
                if let retry = try? await translateMicrosoft(texts: texts, target: settings.targetLanguage) {
                    return (retry, "Microsoft", false)
                }
                let backup = try await translateGoogleWeb(texts: texts, target: settings.targetLanguage)
                return (backup, "⚡Google(\(L10n.labelBackup))", true)
            }

        case .google:
            do {
                let answers = try await translateGoogleWeb(texts: texts, target: settings.targetLanguage)
                return (answers, "Google", false)
            } catch {
                if let retry = try? await translateGoogleWeb(texts: texts, target: settings.targetLanguage) {
                    return (retry, "Google", false)
                }
                let backup = try await translateMicrosoft(texts: texts, target: settings.targetLanguage)
                return (backup, "⚡Microsoft(\(L10n.labelBackup))", true)
            }
        }
    }

    // MARK: - Microsoft Translator (Free Batch API with X-MT-Signature)

    private static let microsoftPrivateKey: [UInt8] = [
        0xa2, 0x29, 0x3a, 0x3d, 0xd0, 0xdd, 0x32, 0x73, 0x97, 0x7a, 0x64, 0xdb, 0xc2, 0xf3, 0x27, 0xf5,
        0xd7, 0xbf, 0x87, 0xd9, 0x45, 0x9d, 0xf0, 0x5a, 0x09, 0x66, 0xc6, 0x30, 0xc6, 0x6a, 0xaa, 0x84,
        0x9a, 0x41, 0xaa, 0x94, 0x3a, 0xa8, 0xd5, 0x1a, 0x6e, 0x4d, 0xaa, 0xc9, 0xa3, 0x70, 0x12, 0x35,
        0xc7, 0xeb, 0x12, 0xf6, 0xe8, 0x23, 0x07, 0x9e, 0x47, 0x10, 0x95, 0x91, 0x88, 0x55, 0xd8, 0x17,
    ]

    private func translateMicrosoft(texts: [String], target: TargetLanguage) async throws -> [String] {
        // Respect Microsoft's 1,000-char / 25-item per-request ceiling by chunking cleanly.
        let chunks = chunkTexts(texts, maxItems: 20, maxChars: 950)
        var allAnswers: [String] = []
        allAnswers.reserveCapacity(texts.count)

        for chunk in chunks {
            let partial = try await sendMicrosoftChunk(chunk, target: target)
            allAnswers.append(contentsOf: partial)
        }
        return allAnswers
    }

    private func sendMicrosoftChunk(_ texts: [String], target: TargetLanguage) async throws -> [String] {
        let hostAndPath = "api.cognitive.microsofttranslator.com/translate?api-version=3.0&to=\(target.microsoftCode)"
        guard let url = URL(string: "https://\(hostAndPath)") else {
            throw TranslatorError.invalidEndpoint(hostAndPath)
        }

        let bodyObjects = texts.map { ["Text": $0] }
        let bodyData = try JSONSerialization.data(withJSONObject: bodyObjects)

        var req = URLRequest(url: url)
        req.httpMethod = "POST"
        req.httpBody = bodyData
        req.setValue("application/json; charset=utf-8", forHTTPHeaderField: "Content-Type")
        req.setValue(signMicrosoftURL(hostAndPath), forHTTPHeaderField: "X-MT-Signature")

        let (data, response) = try await session.data(for: req)
        try ensureHTTP200(response, data: data)

        guard let array = try JSONSerialization.jsonObject(with: data) as? [[String: Any]],
              array.count == texts.count else {
            throw TranslatorError.malformedResponse("Microsoft 返回条数不匹配")
        }

        return try array.map { item in
            guard let translations = item["translations"] as? [[String: Any]],
                  let first = translations.first,
                  let text = first["text"] as? String else {
                throw TranslatorError.malformedResponse("Microsoft 缺少 translations 字段")
            }
            return text
        }
    }

    private func signMicrosoftURL(_ urlNoScheme: String) -> String {
        let guid = UUID().uuidString.replacingOccurrences(of: "-", with: "").lowercased()
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.timeZone = TimeZone(secondsFromGMT: 0)
        formatter.dateFormat = "EEE, dd MMM yyyy HH:mm:ss'GMT'"
        let date = formatter.string(from: Date())

        let escaped = Self.rfc3986Encode(urlNoScheme)
        let message = "MSTranslatorAndroidApp\(escaped)\(date)\(guid)".lowercased()
        let key = SymmetricKey(data: Data(Self.microsoftPrivateKey))
        let mac = HMAC<SHA256>.authenticationCode(for: Data(message.utf8), using: key)
        let sig = Data(mac).base64EncodedString()
        return "MSTranslatorAndroidApp::\(sig)::\(date)::\(guid)"
    }

    // MARK: - Google Web Translator (Free Batch Endpoint translate_a/t)

    private func translateGoogleWeb(texts: [String], target: TargetLanguage) async throws -> [String] {
        let chunks = chunkTexts(texts, maxItems: 40, maxChars: 4500)
        var allAnswers: [String] = []
        allAnswers.reserveCapacity(texts.count)

        for chunk in chunks {
            let partial = try await sendGoogleChunk(chunk, target: target)
            allAnswers.append(contentsOf: partial)
        }
        return allAnswers
    }

    private func sendGoogleChunk(_ texts: [String], target: TargetLanguage) async throws -> [String] {
        let urlStr = "https://translate.googleapis.com/translate_a/t?client=gtx&sl=auto&tl=\(target.googleCode)&format=text"
        guard let url = URL(string: urlStr) else {
            throw TranslatorError.invalidEndpoint(urlStr)
        }

        let formBody = texts
            .map { "q=\(Self.formURLEncode($0))" }
            .joined(separator: "&")

        var req = URLRequest(url: url)
        req.httpMethod = "POST"
        req.httpBody = Data(formBody.utf8)
        req.setValue("application/x-www-form-urlencoded; charset=utf-8", forHTTPHeaderField: "Content-Type")

        let (data, response) = try await session.data(for: req)
        try ensureHTTP200(response, data: data)

        guard let json = try JSONSerialization.jsonObject(with: data) as? [Any],
              json.count == texts.count else {
            throw TranslatorError.malformedResponse("Google 返回条数不匹配")
        }

        return try json.map { item in
            if let pair = item as? [Any], let first = pair.first as? String {
                return first
            }
            if let str = item as? String {
                return str
            }
            throw TranslatorError.malformedResponse("Google 元素格式异常")
        }
    }

    // MARK: - OpenAI Compatible Translator

    private func translateOpenAI(
        texts: [String],
        target: TargetLanguage,
        config: OpenAIConfig
    ) async throws -> [String] {
        let trimmedBase = config.baseURL.trimmingCharacters(in: .whitespacesAndNewlines)
            .trimmingCharacters(in: CharacterSet(charactersIn: "/"))
        let endpointStr = trimmedBase.hasSuffix("/chat/completions")
            ? trimmedBase
            : "\(trimmedBase)/chat/completions"

        guard let url = URL(string: endpointStr) else {
            throw TranslatorError.invalidEndpoint(endpointStr)
        }

        let userContent: String
        if texts.count == 1 {
            userContent = "Translate the following text into \(target.displayName). Output ONLY the translation:\n\n\(texts[0])"
        } else {
            let numbered = texts.enumerated().map { "[\($0.offset + 1)] \($0.element)" }.joined(separator: "\n")
            userContent = """
            Translate each numbered item below into \(target.displayName).
            Keep the exact same numbering format [1], [2], ... with one translated item per line, and output NOTHING else:

            \(numbered)
            """
        }

        let payload: [String: Any] = [
            "model": config.model,
            "temperature": 0.1,
            "messages": [
                ["role": "system", "content": config.systemPrompt.isEmpty ? OpenAIConfig.defaultPrompt : config.systemPrompt],
                ["role": "user", "content": userContent],
            ],
        ]

        var req = URLRequest(url: url)
        req.httpMethod = "POST"
        req.httpBody = try JSONSerialization.data(withJSONObject: payload)
        req.setValue("application/json; charset=utf-8", forHTTPHeaderField: "Content-Type")
        let key = config.apiKey.trimmingCharacters(in: .whitespacesAndNewlines)
        if !key.isEmpty {
            req.setValue("Bearer \(key)", forHTTPHeaderField: "Authorization")
        }

        let (data, response) = try await session.data(for: req)
        try ensureHTTP200(response, data: data)

        guard let root = try JSONSerialization.jsonObject(with: data) as? [String: Any],
              let choices = root["choices"] as? [[String: Any]],
              let message = choices.first?["message"] as? [String: Any],
              let content = message["content"] as? String else {
            throw TranslatorError.malformedResponse("OpenAI 响应缺少 choices[0].message.content")
        }

        let cleaned = stripThinkTags(content).trimmingCharacters(in: .whitespacesAndNewlines)
        if texts.count == 1 {
            return [cleaned]
        }
        return parseNumberedOutput(cleaned, expectedCount: texts.count, fallbackOriginals: texts)
    }

    // MARK: - Helpers

    private func ensureHTTP200(_ response: URLResponse, data: Data) throws {
        guard let http = response as? HTTPURLResponse else {
            throw TranslatorError.malformedResponse("非 HTTP 响应")
        }
        guard (200..<300).contains(http.statusCode) else {
            let preview = String(data: data.prefix(160), encoding: .utf8) ?? ""
            throw TranslatorError.httpStatus(http.statusCode, preview)
        }
    }

    private func cacheNamespace(_ settings: TranslationSettings) -> String {
        switch settings.provider {
        case .openAi:
            return "openai|\(settings.openAi.model)|\(settings.targetLanguage.rawValue)"
        case .microsoft, .google:
            return "\(settings.provider.rawValue)|\(settings.targetLanguage.rawValue)"
        }
    }

    private func chunkTexts(_ texts: [String], maxItems: Int, maxChars: Int) -> [[String]] {
        var chunks: [[String]] = []
        var current: [String] = []
        var charCount = 0

        for text in texts {
            if !current.isEmpty && (current.count >= maxItems || charCount + text.count > maxChars) {
                chunks.append(current)
                current = []
                charCount = 0
            }
            current.append(text)
            charCount += text.count
        }
        if !current.isEmpty {
            chunks.append(current)
        }
        return chunks
    }

    private func isPureNumericOrSymbol(_ text: String) -> Bool {
        text.unicodeScalars.allSatisfy { !CharacterSet.letters.contains($0) }
    }

    private func stripThinkTags(_ text: String) -> String {
        guard let start = text.range(of: "<think>"), let end = text.range(of: "</think>") else {
            return text
        }
        var copy = text
        copy.removeSubrange(start.lowerBound..<end.upperBound)
        return copy
    }

    private func parseNumberedOutput(_ content: String, expectedCount: Int, fallbackOriginals: [String]) -> [String] {
        var result = [String?](repeating: nil, count: expectedCount)
        let lines = content.components(separatedBy: .newlines)
        var currentIndex: Int?

        for rawLine in lines {
            let line = rawLine.trimmingCharacters(in: .whitespaces)
            if line.isEmpty { continue }

            if line.hasPrefix("["),
               let close = line.firstIndex(of: "]"),
               let num = Int(line[line.index(after: line.startIndex)..<close]),
               num >= 1, num <= expectedCount {
                let idx = num - 1
                let rest = line[line.index(after: close)...].trimmingCharacters(in: .whitespaces)
                result[idx] = rest
                currentIndex = idx
            } else if let idx = currentIndex {
                result[idx] = (result[idx] ?? "") + " " + line
            }
        }

        return (0..<expectedCount).map { i in
            if let val = result[i], !val.isEmpty {
                return val
            }
            return fallbackOriginals[i]
        }
    }

    private static func rfc3986Encode(_ string: String) -> String {
        var allowed = CharacterSet.alphanumerics
        allowed.insert(charactersIn: "-_.~")
        return string.addingPercentEncoding(withAllowedCharacters: allowed) ?? string
    }

    private static func formURLEncode(_ string: String) -> String {
        var allowed = CharacterSet.alphanumerics
        allowed.insert(charactersIn: "-_.~")
        return (string.addingPercentEncoding(withAllowedCharacters: allowed) ?? string)
            .replacingOccurrences(of: "%20", with: "+")
    }
}
