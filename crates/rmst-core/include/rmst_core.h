#ifndef RMST_CORE_H
#define RMST_CORE_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct RmstSession RmstSession;

typedef struct RmstColor {
    uint8_t r;
    uint8_t g;
    uint8_t b;
    uint8_t a;
} RmstColor;

typedef struct RmstRect {
    float x;
    float y;
    float width;
    float height;
} RmstRect;

typedef enum RmstReadReason {
    RMST_READ_NONE = 0,
    RMST_READ_INITIAL = 1,
    RMST_READ_SETTLED = 2,
    RMST_READ_UNSETTLED_TIMEOUT = 3,
    RMST_READ_FULL_RESCAN = 4,
    RMST_READ_IDLE_SCAN = 5,
} RmstReadReason;

typedef struct RmstFrameStats {
    uint64_t frame_index;
    uint32_t width;
    uint32_t height;
    uint8_t mean_luma;
    bool changed;
    uint8_t changed_percent;
    bool should_ocr;
    bool watching_bands;
    RmstReadReason reason;
} RmstFrameStats;

typedef struct RmstRawOcrLine {
    const char *text;
    RmstRect bounds;
    float confidence;
} RmstRawOcrLine;

typedef struct RmstTextBlock {
    char *text;
    RmstRect bounds;
    uint32_t line_count;
    float glyph_height;
    float confidence;
    RmstColor bg_color;
    RmstColor text_color;
    uint8_t *patch_rgba;
    size_t patch_rgba_len;
    uint32_t patch_width;
    uint32_t patch_height;
    RmstRect patch_bounds;
} RmstTextBlock;

typedef struct RmstOcrCommitResult {
    RmstTextBlock *blocks;
    size_t block_count;
    bool text_changed;
} RmstOcrCommitResult;

/// Returns a newly allocated UTF-8 string describing the RMST Rust core version and target arch.
/// Must be freed with `rmst_string_free`.
char *rmst_core_version(void);

/// Frees a UTF-8 string allocated by `rmst-core`.
void rmst_string_free(char *ptr);

/// Creates a new realtime translation core session.
RmstSession *rmst_session_new(void);

/// Destroys a session created by `rmst_session_new`. Safe to pass NULL.
void rmst_session_free(RmstSession *session);

/// Resets session frame counters, watched text bands, and text history.
void rmst_session_reset(RmstSession *session);

/// Looks up a cached translation by key. Returns NULL on miss. Non-NULL must be freed with `rmst_string_free`.
char *rmst_cache_get(const RmstSession *session, const char *key);

/// Stores a translation entry in the bounded session cache.
void rmst_cache_put(RmstSession *session, const char *key, const char *value);

/// Clears all entries from the session translation cache.
void rmst_cache_clear(RmstSession *session);

/// Submits a raw BGRA8888 frame for zero-copy brightness grid fingerprinting and state-machine gating.
RmstFrameStats rmst_session_ingest_bgra(
    RmstSession *session,
    const uint8_t *pixels,
    size_t byte_len,
    uint32_t width,
    uint32_t height,
    uint32_t bytes_per_row
);

/// Submits raw OCR lines detected on the current frame.
/// Rust groups them into blocks, samples background/text colors, updates watched bands, and checks similarity.
/// The returned `RmstOcrCommitResult` must be freed with `rmst_ocr_result_free`.
RmstOcrCommitResult rmst_session_commit_ocr(
    RmstSession *session,
    const RmstRawOcrLine *lines,
    size_t line_count,
    uint32_t frame_width,
    uint32_t frame_height,
    bool vertical_text,
    bool enable_inpaint
);

/// Initializes the offline ONNX manga vertical OCR engine (RT-DETR + manga-ocr CPT-flex).
/// Returns NULL on success, or an error string (must be freed with `rmst_string_free`) on failure.
char *rmst_manga_init(const char *dylib_path, const char *model_dir, int32_t threads);

/// Returns true if the manga ONNX engine has been initialized and is ready to run.
bool rmst_manga_is_ready(void);

/// Runs offline ONNX manga vertical detection + recognition directly on the latest ingested frame.
/// The returned `RmstOcrCommitResult` must be freed with `rmst_ocr_result_free`.
RmstOcrCommitResult rmst_session_recognize_manga(
    RmstSession *session,
    bool enable_inpaint
);

/// Frees memory owned by an `RmstOcrCommitResult`.
void rmst_ocr_result_free(RmstOcrCommitResult result);

#ifdef __cplusplus
}
#endif

#endif /* RMST_CORE_H */
