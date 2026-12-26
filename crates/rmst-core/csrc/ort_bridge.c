#include "onnxruntime_c_api.h"

#ifdef _WIN32
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#else
#include <dlfcn.h>
#endif
#include <math.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef const OrtApiBase *(ORT_API_CALL *OrtGetApiBaseFn)(void);

typedef struct OrtMangaDetection {
    int64_t label;
    float score;
    float x0;
    float y0;
    float x1;
    float y1;
} OrtMangaDetection;

typedef struct OrtMangaEngine {
#ifdef _WIN32
    HMODULE dylib;
#else
    void *dylib;
#endif
    const OrtApi *api;
    OrtEnv *env;
    OrtMemoryInfo *cpu_mem;
    OrtSession *detector;
    OrtSession *encoder;
    OrtSession *decoder_cross;
    OrtSession *decoder_step;
} OrtMangaEngine;

static void write_err(char *buf, size_t cap, const char *msg) {
    if (!buf || cap == 0) return;
    snprintf(buf, cap, "%s", msg ? msg : "unknown error");
}

static bool check_status(const OrtApi *api, OrtStatus *status, char *err, size_t cap) {
    if (!status) return true;
    const char *msg = api->GetErrorMessage(status);
    write_err(err, cap, msg);
    api->ReleaseStatus(status);
    return false;
}

static float fp16_to_f32(uint16_t h) {
    uint32_t sign = ((uint32_t)(h & 0x8000u)) << 16;
    uint32_t exp = (h >> 10) & 0x1Fu;
    uint32_t mant = h & 0x03FFu;
    uint32_t bits;
    if (exp == 0) {
        if (mant == 0) {
            bits = sign;
        } else {
            exp = 127 - 14;
            while ((mant & 0x0400u) == 0) {
                mant <<= 1;
                exp--;
            }
            mant &= 0x03FFu;
            bits = sign | (exp << 23) | (mant << 13);
        }
    } else if (exp == 31) {
        bits = sign | 0x7F800000u | (mant << 13);
    } else {
        bits = sign | ((exp + (127 - 15)) << 23) | (mant << 13);
    }
    float out;
    memcpy(&out, &bits, sizeof(out));
    return out;
}

static OrtSession *open_session(
    const OrtApi *api,
    OrtEnv *env,
    const char *model_dir,
    const char *filename,
    int threads,
    char *err,
    size_t cap
) {
    char path[2048];
    snprintf(path, sizeof(path), "%s/%s", model_dir, filename);

    OrtSessionOptions *opts = NULL;
    if (!check_status(api, api->CreateSessionOptions(&opts), err, cap)) return NULL;

    OrtStatus *st = api->SetIntraOpNumThreads(opts, threads);
    if (!check_status(api, st, err, cap)) {
        api->ReleaseSessionOptions(opts);
        return NULL;
    }
    st = api->SetInterOpNumThreads(opts, 1);
    if (!check_status(api, st, err, cap)) {
        api->ReleaseSessionOptions(opts);
        return NULL;
    }
    st = api->SetSessionGraphOptimizationLevel(opts, ORT_ENABLE_ALL);
    if (!check_status(api, st, err, cap)) {
        api->ReleaseSessionOptions(opts);
        return NULL;
    }

    OrtSession *session = NULL;
#ifdef _WIN32
    wchar_t wpath[2048];
    int wn = MultiByteToWideChar(CP_UTF8, 0, path, -1, wpath, (int)(sizeof(wpath) / sizeof(wpath[0])));
    if (wn <= 0) {
        api->ReleaseSessionOptions(opts);
        write_err(err, cap, "UTF-8 to UTF-16 model path conversion failed");
        return NULL;
    }
    st = api->CreateSession(env, wpath, opts, &session);
#else
    st = api->CreateSession(env, path, opts, &session);
#endif
    api->ReleaseSessionOptions(opts);
    if (!check_status(api, st, err, cap)) {
        return NULL;
    }
    return session;
}

void ort_manga_engine_close(OrtMangaEngine *eng) {
    if (!eng) return;
    const OrtApi *api = eng->api;
    if (api) {
        if (eng->detector) api->ReleaseSession(eng->detector);
        if (eng->encoder) api->ReleaseSession(eng->encoder);
        if (eng->decoder_cross) api->ReleaseSession(eng->decoder_cross);
        if (eng->decoder_step) api->ReleaseSession(eng->decoder_step);
        if (eng->cpu_mem) api->ReleaseMemoryInfo(eng->cpu_mem);
        if (eng->env) api->ReleaseEnv(eng->env);
    }
    if (eng->dylib) {
#ifdef _WIN32
        FreeLibrary(eng->dylib);
#else
        dlclose(eng->dylib);
#endif
    }
    free(eng);
}

OrtMangaEngine *ort_manga_engine_open(
    const char *dylib_path,
    const char *model_dir,
    int threads,
    char *err,
    size_t err_cap
) {
    if (!dylib_path || !model_dir) {
        write_err(err, err_cap, "null dylib_path or model_dir");
        return NULL;
    }

#ifdef _WIN32
    wchar_t wdylib[2048];
    if (MultiByteToWideChar(CP_UTF8, 0, dylib_path, -1, wdylib, (int)(sizeof(wdylib) / sizeof(wdylib[0]))) <= 0) {
        write_err(err, err_cap, "invalid UTF-8 onnxruntime.dll path");
        return NULL;
    }
    HMODULE handle = LoadLibraryW(wdylib);
    if (!handle) {
        snprintf(err, err_cap, "LoadLibraryW failed (err=%lu)", (unsigned long)GetLastError());
        return NULL;
    }
    OrtGetApiBaseFn get_base = (OrtGetApiBaseFn)GetProcAddress(handle, "OrtGetApiBase");
    if (!get_base) {
        write_err(err, err_cap, "OrtGetApiBase symbol not found");
        FreeLibrary(handle);
        return NULL;
    }
#else
    void *handle = dlopen(dylib_path, RTLD_LAZY | RTLD_LOCAL);
    if (!handle) {
        write_err(err, err_cap, dlerror());
        return NULL;
    }

    OrtGetApiBaseFn get_base = (OrtGetApiBaseFn)dlsym(handle, "OrtGetApiBase");
    if (!get_base) {
        write_err(err, err_cap, "OrtGetApiBase symbol not found");
        dlclose(handle);
        return NULL;
    }
#endif

    const OrtApiBase *base = get_base();
    const OrtApi *api = base ? base->GetApi(ORT_API_VERSION) : NULL;
    if (!api) {
        write_err(err, err_cap, "ONNX Runtime API version mismatch");
#ifdef _WIN32
        FreeLibrary(handle);
#else
        dlclose(handle);
#endif
        return NULL;
    }

    OrtMangaEngine *eng = (OrtMangaEngine *)calloc(1, sizeof(OrtMangaEngine));
    if (!eng) {
#ifdef _WIN32
        FreeLibrary(handle);
#else
        dlclose(handle);
#endif
        write_err(err, err_cap, "out of memory");
        return NULL;
    }
    eng->dylib = handle;
    eng->api = api;

    if (!check_status(api, api->CreateEnv(ORT_LOGGING_LEVEL_ERROR, "rmst-manga", &eng->env), err, err_cap)) {
        ort_manga_engine_close(eng);
        return NULL;
    }

    if (!check_status(api, api->CreateCpuMemoryInfo(OrtArenaAllocator, OrtMemTypeDefault, &eng->cpu_mem), err, err_cap)) {
        ort_manga_engine_close(eng);
        return NULL;
    }

    int effective_threads = threads > 0 ? threads : 4;
    eng->detector = open_session(api, eng->env, model_dir, "detector.onnx", effective_threads, err, err_cap);
    if (!eng->detector) { ort_manga_engine_close(eng); return NULL; }

    eng->encoder = open_session(api, eng->env, model_dir, "ocr-encoder.fp16.onnx", effective_threads, err, err_cap);
    if (!eng->encoder) { ort_manga_engine_close(eng); return NULL; }

    eng->decoder_cross = open_session(api, eng->env, model_dir, "ocr-decoder-cross.fp16.onnx", effective_threads, err, err_cap);
    if (!eng->decoder_cross) { ort_manga_engine_close(eng); return NULL; }

    eng->decoder_step = open_session(api, eng->env, model_dir, "ocr-decoder-step.fp16.onnx", effective_threads, err, err_cap);
    if (!eng->decoder_step) { ort_manga_engine_close(eng); return NULL; }

    return eng;
}

int32_t ort_manga_detect(
    OrtMangaEngine *eng,
    const float *images_nchw,
    int64_t orig_w,
    int64_t orig_h,
    OrtMangaDetection *out_boxes,
    size_t max_boxes,
    char *err,
    size_t err_cap
) {
    if (!eng || !images_nchw || !out_boxes) {
        write_err(err, err_cap, "invalid arguments to ort_manga_detect");
        return -1;
    }
    const OrtApi *api = eng->api;

    int64_t img_shape[4] = {1, 3, 640, 640};
    int64_t sz_shape[2] = {1, 2};
    int64_t sz_data[2] = {orig_w, orig_h};

    OrtValue *img_val = NULL;
    OrtValue *sz_val = NULL;
    if (!check_status(api, api->CreateTensorWithDataAsOrtValue(
            eng->cpu_mem, (void *)images_nchw, 3 * 640 * 640 * sizeof(float),
            img_shape, 4, ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT, &img_val), err, err_cap)) {
        return -1;
    }
    if (!check_status(api, api->CreateTensorWithDataAsOrtValue(
            eng->cpu_mem, sz_data, 2 * sizeof(int64_t),
            sz_shape, 2, ONNX_TENSOR_ELEMENT_DATA_TYPE_INT64, &sz_val), err, err_cap)) {
        api->ReleaseValue(img_val);
        return -1;
    }

    const char *in_names[2] = {"images", "orig_target_sizes"};
    const OrtValue *in_vals[2] = {img_val, sz_val};
    const char *out_names[3] = {"labels", "boxes", "scores"};
    OrtValue *out_vals[3] = {NULL, NULL, NULL};

    bool ok = check_status(api, api->Run(
        eng->detector, NULL, in_names, in_vals, 2, out_names, 3, out_vals), err, err_cap);
    api->ReleaseValue(img_val);
    api->ReleaseValue(sz_val);
    if (!ok) return -1;

    OrtTensorTypeAndShapeInfo *score_info = NULL;
    OrtTensorTypeAndShapeInfo *box_info = NULL;
    if (!check_status(api, api->GetTensorTypeAndShape(out_vals[2], &score_info), err, err_cap)) {
        for (int i = 0; i < 3; i++) api->ReleaseValue(out_vals[i]);
        return -1;
    }
    api->GetTensorTypeAndShape(out_vals[1], &box_info);
    size_t num_scores = 0;
    ONNXTensorElementDataType score_dtype = ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT;
    ONNXTensorElementDataType box_dtype = ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT;
    api->GetTensorShapeElementCount(score_info, &num_scores);
    api->GetTensorElementType(score_info, &score_dtype);
    api->GetTensorElementType(box_info, &box_dtype);
    api->ReleaseTensorTypeAndShapeInfo(score_info);
    api->ReleaseTensorTypeAndShapeInfo(box_info);

    int64_t *labels = NULL;
    void *boxes_raw = NULL;
    void *scores_raw = NULL;
    api->GetTensorMutableData(out_vals[0], (void **)&labels);
    api->GetTensorMutableData(out_vals[1], &boxes_raw);
    api->GetTensorMutableData(out_vals[2], &scores_raw);

    size_t count = num_scores < max_boxes ? num_scores : max_boxes;
    for (size_t i = 0; i < count; i++) {
        out_boxes[i].label = labels[i];
        out_boxes[i].score = (score_dtype == ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT16)
            ? fp16_to_f32(((const uint16_t *)scores_raw)[i])
            : ((const float *)scores_raw)[i];
        if (box_dtype == ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT16) {
            const uint16_t *b16 = (const uint16_t *)boxes_raw;
            out_boxes[i].x0 = fp16_to_f32(b16[i * 4 + 0]);
            out_boxes[i].y0 = fp16_to_f32(b16[i * 4 + 1]);
            out_boxes[i].x1 = fp16_to_f32(b16[i * 4 + 2]);
            out_boxes[i].y1 = fp16_to_f32(b16[i * 4 + 3]);
        } else {
            const float *b32 = (const float *)boxes_raw;
            out_boxes[i].x0 = b32[i * 4 + 0];
            out_boxes[i].y0 = b32[i * 4 + 1];
            out_boxes[i].x1 = b32[i * 4 + 2];
            out_boxes[i].y1 = b32[i * 4 + 3];
        }
    }

    for (int i = 0; i < 3; i++) api->ReleaseValue(out_vals[i]);
    return (int32_t)count;
}

static bool ends_in_loop(const int64_t *tokens, int count) {
    const int max_unit = 10;
    const int loop_tokens = 30;
    for (int unit = 1; unit <= max_unit; unit++) {
        int copies = (loop_tokens + unit - 1) / unit;
        if (copies < 3) copies = 3;
        int span = unit * copies;
        if (span > count) continue;
        bool loop = true;
        for (int k = count - span; k < count - unit; k++) {
            if (tokens[k] != tokens[k + unit]) {
                loop = false;
                break;
            }
        }
        if (loop) return true;
    }
    return false;
}

int32_t ort_manga_recognize_batch(
    OrtMangaEngine *eng,
    int32_t batch_n,
    const float *patches,
    const float *patch_mask,
    const float *pos_weights,
    const float *memory_mask,
    int32_t max_tokens,
    int64_t *out_tokens,      /* [batch_n * max_tokens] */
    int32_t *out_token_lens,  /* [batch_n] */
    float *out_confidences,   /* [batch_n] */
    char *err,
    size_t err_cap
) {
    if (!eng || batch_n <= 0 || batch_n > 8 || max_tokens <= 0) {
        write_err(err, err_cap, "invalid batch parameters");
        return -1;
    }

    const OrtApi *api = eng->api;
    const int64_t n = (int64_t)batch_n;
    const int64_t cells = 196;
    const int64_t patch_len = 768;

    int64_t p_shape[3] = {n, cells, patch_len};
    int64_t pm_shape[2] = {n, cells};
    int64_t pw_shape[3] = {n, cells, cells};
    int64_t mm_shape[2] = {n, cells + 1};

    OrtValue *p_val = NULL, *pm_val = NULL, *pw_val = NULL, *mm_val = NULL;
    if (!check_status(api, api->CreateTensorWithDataAsOrtValue(
            eng->cpu_mem, (void *)patches, (size_t)(n * cells * patch_len) * sizeof(float),
            p_shape, 3, ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT, &p_val), err, err_cap)) return -1;
    if (!check_status(api, api->CreateTensorWithDataAsOrtValue(
            eng->cpu_mem, (void *)patch_mask, (size_t)(n * cells) * sizeof(float),
            pm_shape, 2, ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT, &pm_val), err, err_cap)) {
        api->ReleaseValue(p_val);
        return -1;
    }
    if (!check_status(api, api->CreateTensorWithDataAsOrtValue(
            eng->cpu_mem, (void *)pos_weights, (size_t)(n * cells * cells) * sizeof(float),
            pw_shape, 3, ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT, &pw_val), err, err_cap)) {
        api->ReleaseValue(p_val); api->ReleaseValue(pm_val);
        return -1;
    }
    if (!check_status(api, api->CreateTensorWithDataAsOrtValue(
            eng->cpu_mem, (void *)memory_mask, (size_t)(n * (cells + 1)) * sizeof(float),
            mm_shape, 2, ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT, &mm_val), err, err_cap)) {
        api->ReleaseValue(p_val); api->ReleaseValue(pm_val); api->ReleaseValue(pw_val);
        return -1;
    }

    /* 1. Run Encoder */
    const char *enc_in_names[3] = {"patches", "patch_mask", "position_weights"};
    const OrtValue *enc_in_vals[3] = {p_val, pm_val, pw_val};
    OrtAllocator *allocator = NULL;
    api->GetAllocatorWithDefaultOptions(&allocator);
    char *enc_out_name = NULL;
    if (!check_status(api, api->SessionGetOutputName(eng->encoder, 0, allocator, &enc_out_name), err, err_cap)) {
        api->ReleaseValue(p_val); api->ReleaseValue(pm_val); api->ReleaseValue(pw_val); api->ReleaseValue(mm_val);
        return -1;
    }
    const char *enc_out_names[1] = {enc_out_name};
    OrtValue *enc_out_vals[1] = {NULL};

    bool ok = check_status(api, api->Run(
        eng->encoder, NULL, enc_in_names, enc_in_vals, 3, enc_out_names, 1, enc_out_vals), err, err_cap);
    allocator->Free(allocator, enc_out_name);
    api->ReleaseValue(p_val);
    api->ReleaseValue(pm_val);
    api->ReleaseValue(pw_val);
    if (!ok) {
        api->ReleaseValue(mm_val);
        return -1;
    }

    /* 2. Run Decoder Cross */
    const char *cross_in_names[1] = {"encoder_hidden_states"};
    const OrtValue *cross_in_vals[1] = {enc_out_vals[0]};
    const char *cross_out_names[2] = {"cross_k", "cross_v"};
    OrtValue *cross_out_vals[2] = {NULL, NULL};
    ok = check_status(api, api->Run(
        eng->decoder_cross, NULL, cross_in_names, cross_in_vals, 1, cross_out_names, 2, cross_out_vals), err, err_cap);
    api->ReleaseValue(enc_out_vals[0]);
    if (!ok) {
        api->ReleaseValue(mm_val);
        return -1;
    }

    /* Inspect cross_k shape & dtype to create matching empty past_k / past_v tensors */
    OrtTensorTypeAndShapeInfo *ck_info = NULL;
    api->GetTensorTypeAndShape(cross_out_vals[0], &ck_info);
    int64_t ck_dims[5] = {0, 0, 0, 0, 0};
    api->GetDimensions(ck_info, ck_dims, 5);
    ONNXTensorElementDataType cache_dtype = ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT;
    api->GetTensorElementType(ck_info, &cache_dtype);
    api->ReleaseTensorTypeAndShapeInfo(ck_info);

    int64_t empty_shape[5] = {ck_dims[0], n, ck_dims[2], 0, ck_dims[4]};
    float dummy_zero = 0.0f;
    OrtValue *past_k = NULL;
    OrtValue *past_v = NULL;
    ok = check_status(api, api->CreateTensorWithDataAsOrtValue(
            eng->cpu_mem, &dummy_zero, 0, empty_shape, 5, cache_dtype, &past_k), err, err_cap)
      && check_status(api, api->CreateTensorWithDataAsOrtValue(
            eng->cpu_mem, &dummy_zero, 0, empty_shape, 5, cache_dtype, &past_v), err, err_cap);
    if (!ok) {
        if (past_k) api->ReleaseValue(past_k);
        if (past_v) api->ReleaseValue(past_v);
        api->ReleaseValue(cross_out_vals[0]);
        api->ReleaseValue(cross_out_vals[1]);
        api->ReleaseValue(mm_val);
        return -1;
    }

    /* 3. Greedy KV-Cache Decoder Loop */
    int64_t ids[8];
    int64_t positions[8];
    bool done[8];
    double cert_sum[8];
    for (int i = 0; i < batch_n; i++) {
        ids[i] = 2; /* StartToken = 2 */
        done[i] = false;
        out_token_lens[i] = 0;
        cert_sum[i] = 0.0;
    }

    int64_t id_shape[2] = {n, 1};
    const char *step_in_names[7] = {
        "input_ids", "position_ids", "past_k", "past_v", "cross_k", "cross_v", "memory_mask"
    };
    const char *step_out_names[3] = {"logits", "present_k", "present_v"};

    int32_t ret = 0;
    for (int step = 0; step < max_tokens; step++) {
        for (int i = 0; i < batch_n; i++) positions[i] = (int64_t)step;

        OrtValue *id_val = NULL;
        OrtValue *pos_val = NULL;
        if (!check_status(api, api->CreateTensorWithDataAsOrtValue(
                eng->cpu_mem, ids, (size_t)n * sizeof(int64_t), id_shape, 2,
                ONNX_TENSOR_ELEMENT_DATA_TYPE_INT64, &id_val), err, err_cap) ||
            !check_status(api, api->CreateTensorWithDataAsOrtValue(
                eng->cpu_mem, positions, (size_t)n * sizeof(int64_t), id_shape, 2,
                ONNX_TENSOR_ELEMENT_DATA_TYPE_INT64, &pos_val), err, err_cap)) {
            if (id_val) api->ReleaseValue(id_val);
            if (pos_val) api->ReleaseValue(pos_val);
            ret = -1;
            break;
        }

        const OrtValue *step_in_vals[7] = {
            id_val, pos_val, past_k, past_v, cross_out_vals[0], cross_out_vals[1], mm_val
        };
        OrtValue *step_out_vals[3] = {NULL, NULL, NULL};

        bool step_ok = check_status(api, api->Run(
            eng->decoder_step, NULL, step_in_names, step_in_vals, 7, step_out_names, 3, step_out_vals), err, err_cap);
        api->ReleaseValue(id_val);
        api->ReleaseValue(pos_val);
        if (!step_ok) {
            ret = -1;
            break;
        }

        /* Swap KV cache */
        api->ReleaseValue(past_k);
        api->ReleaseValue(past_v);
        past_k = step_out_vals[1];
        past_v = step_out_vals[2];

        /* Argmax + softmax confidence over logits */
        OrtTensorTypeAndShapeInfo *logit_info = NULL;
        api->GetTensorTypeAndShape(step_out_vals[0], &logit_info);
        size_t total_logits = 0;
        api->GetTensorShapeElementCount(logit_info, &total_logits);
        ONNXTensorElementDataType logit_dtype = ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT;
        api->GetTensorElementType(logit_info, &logit_dtype);
        api->ReleaseTensorTypeAndShapeInfo(logit_info);

        size_t vocab_size = total_logits / (size_t)n;
        void *logit_raw = NULL;
        api->GetTensorMutableData(step_out_vals[0], &logit_raw);

        bool all_done = true;
        for (int i = 0; i < batch_n; i++) {
            int64_t best = 0;
            if (!done[i]) {
                float top = -1e30f;
                if (logit_dtype == ONNX_TENSOR_ELEMENT_DATA_TYPE_FLOAT16) {
                    const uint16_t *row16 = ((const uint16_t *)logit_raw) + (size_t)i * vocab_size;
                    for (size_t v = 0; v < vocab_size; v++) {
                        float val = fp16_to_f32(row16[v]);
                        if (val > top) { top = val; best = (int64_t)v; }
                    }
                    double sum_exp = 0.0;
                    for (size_t v = 0; v < vocab_size; v++) {
                        sum_exp += exp((double)(fp16_to_f32(row16[v]) - top));
                    }
                    cert_sum[i] += 1.0 / sum_exp;
                } else {
                    const float *row32 = ((const float *)logit_raw) + (size_t)i * vocab_size;
                    for (size_t v = 0; v < vocab_size; v++) {
                        if (row32[v] > top) { top = row32[v]; best = (int64_t)v; }
                    }
                    double sum_exp = 0.0;
                    for (size_t v = 0; v < vocab_size; v++) {
                        sum_exp += exp((double)(row32[v] - top));
                    }
                    cert_sum[i] += 1.0 / sum_exp;
                }

                if (best == 3) { /* EndToken = 3 */
                    done[i] = true;
                } else {
                    int32_t len = out_token_lens[i];
                    out_tokens[(size_t)i * (size_t)max_tokens + (size_t)len] = best;
                    out_token_lens[i] = len + 1;
                    if (ends_in_loop(&out_tokens[(size_t)i * (size_t)max_tokens], len + 1)) {
                        done[i] = true;
                    }
                }
            }
            ids[i] = done[i] ? 0 : best;
            all_done = all_done && done[i];
        }

        api->ReleaseValue(step_out_vals[0]);
        if (all_done) break;
    }

    for (int i = 0; i < batch_n; i++) {
        int denom = out_token_lens[i] + (done[i] ? 1 : 0);
        out_confidences[i] = denom > 0 ? (float)(cert_sum[i] / (double)denom) : 0.0f;
    }

    api->ReleaseValue(past_k);
    api->ReleaseValue(past_v);
    api->ReleaseValue(cross_out_vals[0]);
    api->ReleaseValue(cross_out_vals[1]);
    api->ReleaseValue(mm_val);
    return ret;
}
