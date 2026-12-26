use crate::i18n;
use crate::settings::{OpenAiConfig, TargetLanguage, TranslationProviderKind, TranslationSettings};
use rmst_core::session::Session;
use rmst_core::types::OcrTextBlock;
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone)]
pub struct TranslatedTextBlock {
    pub original: OcrTextBlock,
    pub translated_text: String,
    pub untranslated: bool,
}

#[derive(Debug, Clone)]
pub struct TranslationBatchResult {
    pub blocks: Vec<TranslatedTextBlock>,
    pub engine_label: String,
    pub elapsed_ms: u64,
    pub error_message: Option<String>,
}

pub struct TranslatorService {
    core_session: Arc<Mutex<Session>>,
}

impl TranslatorService {
    pub fn new(core_session: Arc<Mutex<Session>>) -> Self {
        Self { core_session }
    }

    pub fn translate_blocks(
        &self,
        blocks: &[OcrTextBlock],
        settings: &TranslationSettings,
    ) -> TranslationBatchResult {
        let start = Instant::now();
        if blocks.is_empty() {
            return TranslationBatchResult {
                blocks: Vec::new(),
                engine_label: settings.provider.short_name().to_string(),
                elapsed_ms: 0,
                error_message: None,
            };
        }

        let ns = cache_namespace(settings);
        let mut resolved: Vec<Option<String>> = vec![None; blocks.len()];
        let mut misses: Vec<(usize, String, String)> = Vec::new();

        {
            let guard = self.core_session.lock().unwrap();
            for (idx, block) in blocks.iter().enumerate() {
                let text = block.text.trim();
                if text.is_empty() || is_pure_numeric_or_symbol(text) {
                    resolved[idx] = Some(block.text.clone());
                    continue;
                }
                let key = format!("{ns}|{text}");
                if let Some(hit) = guard.cache_get(&key) {
                    resolved[idx] = Some(hit.to_string());
                } else {
                    misses.push((idx, text.to_string(), key));
                }
            }
        }

        if misses.is_empty() {
            let output = blocks
                .iter()
                .enumerate()
                .map(|(i, b)| TranslatedTextBlock {
                    original: b.clone(),
                    translated_text: resolved[i].clone().unwrap_or_else(|| b.text.clone()),
                    untranslated: false,
                })
                .collect();
            return TranslationBatchResult {
                blocks: output,
                engine_label: format!("{}({})", settings.provider.short_name(), i18n::label_cache()),
                elapsed_ms: start.elapsed().as_millis() as u64,
                error_message: None,
            };
        }

        let texts: Vec<String> = misses.iter().map(|(_, t, _)| t.clone()).collect();
        let mut engine_label = settings.provider.short_name().to_string();
        let mut error_message = None;

        match dispatch_with_fallback(&texts, settings) {
            Ok((answers, eng, _fb)) => {
                engine_label = eng;
                let mut guard = self.core_session.lock().unwrap();
                for ((idx, _, key), ans) in misses.into_iter().zip(answers.into_iter()) {
                    let clean = ans.trim().to_string();
                    let final_text = if clean.is_empty() {
                        blocks[idx].text.clone()
                    } else {
                        clean
                    };
                    guard.cache_put(key, final_text.clone());
                    resolved[idx] = Some(final_text);
                }
            }
            Err(err) => {
                error_message = Some(err);
            }
        }

        let output = blocks
            .iter()
            .enumerate()
            .map(|(idx, block)| match &resolved[idx] {
                Some(text) => TranslatedTextBlock {
                    original: block.clone(),
                    translated_text: text.clone(),
                    untranslated: false,
                },
                None => TranslatedTextBlock {
                    original: block.clone(),
                    translated_text: block.text.clone(),
                    untranslated: true,
                },
            })
            .collect();

        TranslationBatchResult {
            blocks: output,
            engine_label,
            elapsed_ms: start.elapsed().as_millis() as u64,
            error_message,
        }
    }

    pub fn test_connection(settings: &TranslationSettings) -> Result<(String, u64, String), String> {
        let start = Instant::now();
        let sample = vec!["Hello, real-time screen translation!".to_string()];
        let (answers, engine, _) = dispatch_with_fallback(&sample, settings)?;
        let elapsed = start.elapsed().as_millis() as u64;
        let text = answers.into_iter().next().unwrap_or_default();
        Ok((engine, elapsed, text))
    }
}

fn dispatch_with_fallback(
    texts: &[String],
    settings: &TranslationSettings,
) -> Result<(Vec<String>, String, bool), String> {
    match settings.provider {
        TranslationProviderKind::OpenAi => {
            let answers = translate_openai(texts, settings.target_language, &settings.open_ai)?;
            Ok((answers, format!("OpenAI({})", settings.open_ai.model), false))
        }
        TranslationProviderKind::Microsoft => {
            match translate_microsoft(texts, settings.target_language) {
                Ok(ans) => Ok((ans, "Microsoft".to_string(), false)),
                Err(_) => {
                    if let Ok(retry) = translate_microsoft(texts, settings.target_language) {
                        return Ok((retry, "Microsoft".to_string(), false));
                    }
                    let backup = translate_google_web(texts, settings.target_language)?;
                    Ok((backup, format!("⚡Google({})", i18n::label_backup()), true))
                }
            }
        }
        TranslationProviderKind::Google => {
            match translate_google_web(texts, settings.target_language) {
                Ok(ans) => Ok((ans, "Google".to_string(), false)),
                Err(_) => {
                    if let Ok(retry) = translate_google_web(texts, settings.target_language) {
                        return Ok((retry, "Google".to_string(), false));
                    }
                    let backup = translate_microsoft(texts, settings.target_language)?;
                    Ok((backup, format!("⚡Microsoft({})", i18n::label_backup()), true))
                }
            }
        }
    }
}

// MARK: - Microsoft Translate (Free Batch API with X-MT-Signature)

const MICROSOFT_PRIVATE_KEY: [u8; 64] = [
    0xa2, 0x29, 0x3a, 0x3d, 0xd0, 0xdd, 0x32, 0x73, 0x97, 0x7a, 0x64, 0xdb, 0xc2, 0xf3, 0x27, 0xf5,
    0xd7, 0xbf, 0x87, 0xd9, 0x45, 0x9d, 0xf0, 0x5a, 0x09, 0x66, 0xc6, 0x30, 0xc6, 0x6a, 0xaa, 0x84,
    0x9a, 0x41, 0xaa, 0x94, 0x3a, 0xa8, 0xd5, 0x1a, 0x6e, 0x4d, 0xaa, 0xc9, 0xa3, 0x70, 0x12, 0x35,
    0xc7, 0xeb, 0x12, 0xf6, 0xe8, 0x23, 0x07, 0x9e, 0x47, 0x10, 0x95, 0x91, 0x88, 0x55, 0xd8, 0x17,
];

fn translate_microsoft(texts: &[String], target: TargetLanguage) -> Result<Vec<String>, String> {
    let chunks = chunk_texts(texts, 20, 950);
    let mut out = Vec::with_capacity(texts.len());
    for chunk in chunks {
        out.extend(send_microsoft_chunk(&chunk, target)?);
    }
    Ok(out)
}

fn send_microsoft_chunk(texts: &[String], target: TargetLanguage) -> Result<Vec<String>, String> {
    let host_and_path = format!(
        "api.cognitive.microsofttranslator.com/translate?api-version=3.0&to={}",
        target.microsoft_code()
    );
    let url = format!("https://{host_and_path}");
    let body_items: Vec<Value> = texts.iter().map(|t| json!({ "Text": t })).collect();
    let body = serde_json::to_vec(&body_items).map_err(|e| e.to_string())?;
    let sig = sign_microsoft_url(&host_and_path);

    let resp = http_post(
        &url,
        &[
            ("Content-Type", "application/json; charset=utf-8"),
            ("X-MT-Signature", &sig),
        ],
        &body,
    )?;

    let parsed: Value = serde_json::from_slice(&resp).map_err(|e| e.to_string())?;
    let arr = parsed
        .as_array()
        .ok_or_else(|| "Microsoft response is not an array".to_string())?;
    if arr.len() != texts.len() {
        return Err("Microsoft response item count mismatch".to_string());
    }
    let mut results = Vec::with_capacity(arr.len());
    for item in arr {
        let text = item
            .get("translations")
            .and_then(|v| v.as_array())
            .and_then(|a| a.first())
            .and_then(|o| o.get("text"))
            .and_then(|s| s.as_str())
            .ok_or_else(|| "Microsoft response missing translations[0].text".to_string())?;
        results.push(text.to_string());
    }
    Ok(results)
}

fn sign_microsoft_url(url_no_scheme: &str) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let nanos = now.as_nanos();
    let guid = format!("{:032x}", nanos.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407));
    let date = format_http_date_gmt(now.as_secs());
    let escaped = rfc3986_encode(url_no_scheme);
    let message = format!("MSTranslatorAndroidApp{escaped}{date}{guid}").to_lowercase();
    let mac = hmac_sha256(&MICROSOFT_PRIVATE_KEY, message.as_bytes());
    let sig = base64_encode(&mac);
    format!("MSTranslatorAndroidApp::{sig}::{date}::{guid}")
}

// MARK: - Google Web Translator (translate_a/t)

fn translate_google_web(texts: &[String], target: TargetLanguage) -> Result<Vec<String>, String> {
    let chunks = chunk_texts(texts, 40, 4500);
    let mut out = Vec::with_capacity(texts.len());
    for chunk in chunks {
        out.extend(send_google_chunk(&chunk, target)?);
    }
    Ok(out)
}

fn send_google_chunk(texts: &[String], target: TargetLanguage) -> Result<Vec<String>, String> {
    let url = format!(
        "https://translate.googleapis.com/translate_a/t?client=gtx&sl=auto&tl={}&format=text",
        target.google_code()
    );
    let form_body: String = texts
        .iter()
        .map(|t| format!("q={}", form_url_encode(t)))
        .collect::<Vec<_>>()
        .join("&");

    let resp = http_post(
        &url,
        &[("Content-Type", "application/x-www-form-urlencoded; charset=utf-8")],
        form_body.as_bytes(),
    )?;

    let parsed: Value = serde_json::from_slice(&resp).map_err(|e| e.to_string())?;
    let arr = parsed
        .as_array()
        .ok_or_else(|| "Google response is not an array".to_string())?;
    if arr.len() != texts.len() {
        return Err("Google response item count mismatch".to_string());
    }
    let mut results = Vec::with_capacity(arr.len());
    for item in arr {
        if let Some(s) = item.as_str() {
            results.push(s.to_string());
        } else if let Some(s) = item.as_array().and_then(|a| a.first()).and_then(|v| v.as_str()) {
            results.push(s.to_string());
        } else {
            return Err("Google response element format error".to_string());
        }
    }
    Ok(results)
}

// MARK: - OpenAI Compatible Translator

fn translate_openai(
    texts: &[String],
    target: TargetLanguage,
    config: &OpenAiConfig,
) -> Result<Vec<String>, String> {
    let trimmed = config.base_url.trim().trim_end_matches('/');
    let endpoint = if trimmed.ends_with("/chat/completions") {
        trimmed.to_string()
    } else {
        format!("{trimmed}/chat/completions")
    };

    let user_content = if texts.len() == 1 {
        format!(
            "Translate the following text into {}. Output ONLY the translation:\n\n{}",
            target.display_name(),
            texts[0]
        )
    } else {
        let numbered: String = texts
            .iter()
            .enumerate()
            .map(|(i, s)| format!("[{}] {}", i + 1, s))
            .collect::<Vec<_>>()
            .join("\n");
        format!(
            "Translate each numbered item below into {}.\nKeep the exact same numbering format [1], [2], ... with one translated item per line, and output NOTHING else:\n\n{}",
            target.display_name(),
            numbered
        )
    };

    let sys_prompt = if config.system_prompt.trim().is_empty() {
        OpenAiConfig::DEFAULT_PROMPT
    } else {
        config.system_prompt.as_str()
    };

    let payload = json!({
        "model": config.model,
        "temperature": 0.1,
        "messages": [
            { "role": "system", "content": sys_prompt },
            { "role": "user", "content": user_content }
        ]
    });
    let body = serde_json::to_vec(&payload).map_err(|e| e.to_string())?;

    let mut headers: Vec<(&str, String)> = vec![
        ("Content-Type", "application/json; charset=utf-8".to_string()),
    ];
    let key = config.api_key.trim();
    if !key.is_empty() {
        headers.push(("Authorization", format!("Bearer {key}")));
    }
    let header_refs: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (*k, v.as_str())).collect();

    let resp = http_post(&endpoint, &header_refs, &body)?;
    let root: Value = serde_json::from_slice(&resp).map_err(|e| e.to_string())?;
    let content = root
        .get("choices")
        .and_then(|c| c.as_array())
        .and_then(|a| a.first())
        .and_then(|c| c.get("message"))
        .and_then(|m| m.get("content"))
        .and_then(|s| s.as_str())
        .ok_or_else(|| "OpenAI response missing choices[0].message.content".to_string())?;

    let cleaned = strip_think_tags(content).trim().to_string();
    if texts.len() == 1 {
        Ok(vec![cleaned])
    } else {
        Ok(parse_numbered_output(&cleaned, texts))
    }
}

// MARK: - Native Windows WinHTTP Transport (Automatic System Proxy & TLS)

#[cfg(windows)]
fn http_post(url: &str, headers: &[(&str, &str)], body: &[u8]) -> Result<Vec<u8>, String> {
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Networking::WinHttp::*;

    let parsed = parse_url(url)?;
    let user_agent = HSTRING::from("RMST/0.1 (Windows)");
    let host_w = HSTRING::from(&parsed.host);
    let path_w = HSTRING::from(&parsed.path_and_query);
    let verb_w = HSTRING::from("POST");

    unsafe {
        let h_session = WinHttpOpen(
            PCWSTR(user_agent.as_ptr()),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if h_session.is_null() {
            return Err(format!("WinHttpOpen failed ({})", windows::Win32::Foundation::GetLastError().0));
        }

        let _ = WinHttpSetTimeouts(h_session, 8_000, 8_000, 15_000, 20_000);

        let h_connect = WinHttpConnect(h_session, PCWSTR(host_w.as_ptr()), parsed.port, 0);
        if h_connect.is_null() {
            let err = windows::Win32::Foundation::GetLastError().0;
            let _ = WinHttpCloseHandle(h_session);
            return Err(format!("WinHttpConnect failed ({err})"));
        }

        let flags = if parsed.is_https {
            WINHTTP_FLAG_SECURE
        } else {
            WINHTTP_OPEN_REQUEST_FLAGS(0)
        };
        let h_request = WinHttpOpenRequest(
            h_connect,
            PCWSTR(verb_w.as_ptr()),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            flags,
        );
        if h_request.is_null() {
            let err = windows::Win32::Foundation::GetLastError().0;
            let _ = WinHttpCloseHandle(h_connect);
            let _ = WinHttpCloseHandle(h_session);
            return Err(format!("WinHttpOpenRequest failed ({err})"));
        }

        let mut header_block = String::new();
        for (k, v) in headers {
            header_block.push_str(k);
            header_block.push_str(": ");
            header_block.push_str(v);
            header_block.push_str("\r\n");
        }
        let header_w = HSTRING::from(&header_block);
        let header_slice = header_w.as_wide();

        let send_res = WinHttpSendRequest(
            h_request,
            Some(header_slice),
            Some(body.as_ptr() as *const core::ffi::c_void),
            body.len() as u32,
            body.len() as u32,
            0,
        );
        if let Err(e) = send_res {
            let _ = WinHttpCloseHandle(h_request);
            let _ = WinHttpCloseHandle(h_connect);
            let _ = WinHttpCloseHandle(h_session);
            return Err(format!("Connection failed: {}", e.message()));
        }

        if let Err(e) = WinHttpReceiveResponse(h_request, std::ptr::null_mut()) {
            let _ = WinHttpCloseHandle(h_request);
            let _ = WinHttpCloseHandle(h_connect);
            let _ = WinHttpCloseHandle(h_session);
            return Err(format!("No response: {}", e.message()));
        }

        let mut status_code: u32 = 0;
        let mut status_size = std::mem::size_of::<u32>() as u32;
        let _ = WinHttpQueryHeaders(
            h_request,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(&mut status_code as *mut u32 as *mut core::ffi::c_void),
            &mut status_size,
            std::ptr::null_mut(),
        );

        let mut resp_bytes = Vec::new();
        loop {
            let mut avail: u32 = 0;
            if WinHttpQueryDataAvailable(h_request, &mut avail).is_err() || avail == 0 {
                break;
            }
            let mut buf = vec![0u8; avail as usize];
            let mut read: u32 = 0;
            if WinHttpReadData(
                h_request,
                buf.as_mut_ptr() as *mut core::ffi::c_void,
                avail,
                &mut read,
            )
            .is_err()
                || read == 0
            {
                break;
            }
            resp_bytes.extend_from_slice(&buf[..read as usize]);
        }

        let _ = WinHttpCloseHandle(h_request);
        let _ = WinHttpCloseHandle(h_connect);
        let _ = WinHttpCloseHandle(h_session);

        if !(200..300).contains(&status_code) {
            let preview = String::from_utf8_lossy(&resp_bytes[..resp_bytes.len().min(160)]);
            return Err(format!("HTTP {status_code}: {preview}"));
        }

        Ok(resp_bytes)
    }
}

#[cfg(not(windows))]
fn http_post(_url: &str, _headers: &[(&str, &str)], _body: &[u8]) -> Result<Vec<u8>, String> {
    Err("WinHTTP is only available on Windows".to_string())
}

struct ParsedUrl {
    is_https: bool,
    host: String,
    port: u16,
    path_and_query: String,
}

fn parse_url(url: &str) -> Result<ParsedUrl, String> {
    let (is_https, rest) = if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("http://") {
        (false, r)
    } else {
        return Err(format!("Invalid URL scheme: {url}"));
    };
    let (authority, path_and_query) = match rest.find('/') {
        Some(idx) => (&rest[..idx], rest[idx..].to_string()),
        None => (rest, "/".to_string()),
    };
    if authority.is_empty() {
        return Err(format!("Missing host in URL: {url}"));
    }
    let default_port = if is_https { 443 } else { 80 };
    let (host, port) = if let Some(colon) = authority.rfind(':') {
        if let Ok(p) = authority[colon + 1..].parse::<u16>() {
            (authority[..colon].to_string(), p)
        } else {
            (authority.to_string(), default_port)
        }
    } else {
        (authority.to_string(), default_port)
    };
    Ok(ParsedUrl {
        is_https,
        host,
        port,
        path_and_query,
    })
}

// MARK: - Helpers & Pure-Rust Crypto (SHA-256 / HMAC-SHA256 / Base64)

fn cache_namespace(settings: &TranslationSettings) -> String {
    match settings.provider {
        TranslationProviderKind::OpenAi => format!(
            "openai|{}|{}",
            settings.open_ai.model,
            settings.target_language.raw_code()
        ),
        _ => format!(
            "{}|{}",
            settings.provider.raw_code(),
            settings.target_language.raw_code()
        ),
    }
}

fn chunk_texts(texts: &[String], max_items: usize, max_chars: usize) -> Vec<Vec<String>> {
    let mut chunks = Vec::new();
    let mut cur = Vec::new();
    let mut chars = 0usize;
    for t in texts {
        if !cur.is_empty() && (cur.len() >= max_items || chars + t.len() > max_chars) {
            chunks.push(std::mem::take(&mut cur));
            chars = 0;
        }
        chars += t.len();
        cur.push(t.clone());
    }
    if !cur.is_empty() {
        chunks.push(cur);
    }
    chunks
}

fn is_pure_numeric_or_symbol(s: &str) -> bool {
    !s.chars().any(|c| c.is_alphabetic())
}

fn strip_think_tags(s: &str) -> String {
    if let (Some(a), Some(b)) = (s.find("<think>"), s.find("</think>")) {
        if b > a {
            let mut out = String::with_capacity(s.len());
            out.push_str(&s[..a]);
            out.push_str(&s[b + "</think>".len()..]);
            return out;
        }
    }
    s.to_string()
}

fn parse_numbered_output(content: &str, originals: &[String]) -> Vec<String> {
    let mut result: Vec<Option<String>> = vec![None; originals.len()];
    let mut cur_idx: Option<usize> = None;
    for raw in content.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix('[') {
            if let Some(close) = rest.find(']') {
                if let Ok(num) = rest[..close].parse::<usize>() {
                    if num >= 1 && num <= originals.len() {
                        let idx = num - 1;
                        result[idx] = Some(rest[close + 1..].trim().to_string());
                        cur_idx = Some(idx);
                        continue;
                    }
                }
            }
        }
        if let Some(idx) = cur_idx {
            let entry = result[idx].get_or_insert_with(String::new);
            if !entry.is_empty() {
                entry.push(' ');
            }
            entry.push_str(line);
        }
    }
    originals
        .iter()
        .enumerate()
        .map(|(i, orig)| match &result[i] {
            Some(s) if !s.is_empty() => s.clone(),
            _ => orig.clone(),
        })
        .collect()
}

fn rfc3986_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn form_url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else if b == b' ' {
            out.push('+');
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn format_http_date_gmt(unix_secs: u64) -> String {
    // Civil date from Unix timestamp (Howard Hinnant's algorithm)
    let days = (unix_secs / 86_400) as i64;
    let rem = unix_secs % 86_400;
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let sec = rem % 60;

    let dow = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][(days.rem_euclid(7)) as usize];
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    if m <= 2 {
        y += 1;
    }
    let mon = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ][(m - 1) as usize];
    format!("{dow}, {d:02} {mon} {y:04} {hour:02}:{min:02}:{sec:02}GMT")
}

fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
        0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];
    let bit_len = (data.len() as u64) * 8;
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([chunk[4 * i], chunk[4 * i + 1], chunk[4 * i + 2], chunk[4 * i + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut digest = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        digest[4 * i..4 * i + 4].copy_from_slice(&word.to_be_bytes());
    }
    digest
}

fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut k_pad = [0u8; 64];
    if key.len() > 64 {
        let hashed = sha256(key);
        k_pad[..32].copy_from_slice(&hashed);
    } else {
        k_pad[..key.len()].copy_from_slice(key);
    }
    let mut i_key = [0u8; 64];
    let mut o_key = [0u8; 64];
    for i in 0..64 {
        i_key[i] = k_pad[i] ^ 0x36;
        o_key[i] = k_pad[i] ^ 0x5c;
    }
    let mut inner = Vec::with_capacity(64 + msg.len());
    inner.extend_from_slice(&i_key);
    inner.extend_from_slice(msg);
    let inner_hash = sha256(&inner);

    let mut outer = Vec::with_capacity(64 + 32);
    outer.extend_from_slice(&o_key);
    outer.extend_from_slice(&inner_hash);
    sha256(&outer)
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((bytes.len() + 2) / 3 * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[((triple >> 6) & 0x3F) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(triple & 0x3F) as usize] as char } else { '=' });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_and_hmac_match_rfc_vectors() {
        let digest = sha256(b"abc");
        let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            hex,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );

        let mac = hmac_sha256(b"key", b"The quick brown fox jumps over the lazy dog");
        let mac_hex: String = mac.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            mac_hex,
            "f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8"
        );
        assert_eq!(base64_encode(b"RMST"), "Uk1TVA==");
    }

    #[test]
    fn http_date_url_and_openai_parsers_work() {
        assert_eq!(format_http_date_gmt(0), "Thu, 01 Jan 1970 00:00:00GMT");
        assert_eq!(format_http_date_gmt(1_700_000_000), "Tue, 14 Nov 2023 22:13:20GMT");

        let p = parse_url("http://127.0.0.1:11434/v1/chat/completions").unwrap();
        assert!(!p.is_https);
        assert_eq!(p.host, "127.0.0.1");
        assert_eq!(p.port, 11434);
        assert_eq!(p.path_and_query, "/v1/chat/completions");

        assert_eq!(strip_think_tags("<think>reasoning</think>你好").trim(), "你好");
        let parsed = parse_numbered_output(
            "[1] 你好\n[2] 世界",
            &["Hello".into(), "World".into()],
        );
        assert_eq!(parsed, vec!["你好", "世界"]);
    }
}
