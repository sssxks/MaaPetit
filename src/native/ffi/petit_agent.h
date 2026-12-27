#pragma once
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* One 1280x576 tightly packed BGRA frame. Returns flags or -1 on error. */
enum petit_coastal_flag {
    PETIT_READY = 1, PETIT_BITE = 2, PETIT_REEL = 4, PETIT_RED = 8, PETIT_LINE_OUT = 64,
    /* A possible wheel obscured by glare. Only pauses an active fight. */
    PETIT_REEL_GLARE = 1024,
    /* Scan only, never combine with READY or a held pointer. */
    PETIT_CATCH_PROMPT = 2048, PETIT_CATCH_STORY = 4096,
    /* Only on a confirmed alternate tool or the rod row of an open menu. */
    PETIT_OTHER_TOOL = 8192, PETIT_ROD_IN_MENU = 16384,
    /* World controls remain visible while the selector is obscured. Wait only. */
    PETIT_COVERED_TOOL = 32768,
    /* Add these flags from the host's model inference before stepping. */
    PETIT_FISH = 16, PETIT_HIT = 32, PETIT_RETICLE = 128,
    /* Optional maapetit_run_aim_v1 hints for an isolated fish only. */
    PETIT_FACING_LEFT = 256, PETIT_FACING_RIGHT = 512
};
/* Packed BGRA crop from the 1280x720 model view. Returns a direction flag
 * or zero if ambiguous. Supply len = width * height * 4 readable bytes. */
uint32_t maapetit_fish_heading_v1(const uint8_t *bgra, uint32_t len,
                                 uint32_t width, uint32_t height);
/* Solid reticle near a fish or occluded target. Supply count pairs of model coordinates. */
int32_t maapetit_coastal_aligned_v1(double rx, double ry, const double *fish, uint32_t count);
/* Solid reticle with count (center x, center y, width, height) tuples. */
int32_t maapetit_coastal_aligned_v2(double rx, double ry, const double *fish, uint32_t count);
int32_t maapetit_coastal_observe_v1(const uint8_t *bgra, uint32_t len);
/* Also reports PETIT_LINE_OUT for patrol recovery. */
int32_t maapetit_coastal_observe_v2(const uint8_t *bgra, uint32_t len);
/* For SCAN requests only. Also reports PETIT_CATCH_PROMPT or PETIT_CATCH_STORY. */
int32_t maapetit_coastal_scan_hud_v1(const uint8_t *bgra, uint32_t len);
/* SCAN (scan=1) or unheld AIM (scan=0), for run_frame_v2 only.
 * A ready SCAN returns only PETIT_READY. Use observe_v2 for fight cues. */
int32_t maapetit_coastal_gear_hud_v1(const uint8_t *bgra, uint32_t len, uint32_t scan);
/* Copy a packed 1280x576 RGBA plane to disjoint BGRA storage. Byte lengths.
 * 0 on success, 1 if Bitmap unpremultiplication is needed, -1 on bad buffers. */
int32_t maapetit_coastal_rgba_v1(const uint8_t *rgba, uint32_t len,
                                  uint8_t *bgra, uint32_t capacity);
/* Non-overlapping BGRA buffers of 1280x576 and 1280x720 pixels, lengths in
 * bytes. Returns 0 on success and -1 for invalid dimensions or null buffers. */
int32_t maapetit_coastal_view_v1(const uint8_t *bgra, uint32_t len,
                                  uint8_t *dst, uint32_t capacity);
/* From the 1280x720 BGRA view to aligned planar RGB floats. Pass (-1,-1)
 * for 3x384x640 fish input or the float center for 3x96x96 reticle input.
 * len counts bytes, capacity counts floats. Returns 0 or -1. */
int32_t maapetit_coastal_input_v1(const uint8_t *bgra, uint32_t len, int32_t cx,
                                 int32_t cy, float *out, uint32_t capacity);
/* Moving search only. Time since the last full scan started and the two
 * latest full detector durations, in ns. Use zero for missing samples.
 * Nonzero permits a reduced-resolution scan. Always confirm at full size. */
int32_t maapetit_coastal_quick_scan_v1(uint64_t age_ns, uint64_t last_full_ns,
                                      uint64_t previous_full_ns);

/* Available with the infer feature. Load one compiled model and keep the
 * handle exclusive until freed. Use 1..32 threads. Nonzero profile enables
 * cumulative per-node wall times in microseconds. Null indicates load failure. */
typedef struct petit_fish petit_fish;
typedef petit_fish petit_model;
enum petit_model_kind {
    PETIT_MODEL_FISH = 1, PETIT_MODEL_COAST = 2,
    PETIT_MODEL_RETICLE = 3, PETIT_MODEL_TEXT_LINE = 4,
    PETIT_MODEL_COAST_NNAPI = 5, PETIT_MODEL_COAST_NNAPI_FP16 = 6,
    /* Android only. Use fish_detect or model_rgb. Returns null for an
     * unsupported graph or driver. Runtime errors retry on CPU. */
    PETIT_MODEL_FISH_NNAPI = 7
};
petit_model *maapetit_model_new_v1(const uint8_t *model, uint32_t len, uint32_t kind,
                                   uint32_t threads, int32_t profile);
/* Nonzero while the session uses an accelerator. */
int32_t maapetit_model_accelerated_v1(const petit_model *session);
/* The session owns both buffers. Count must match the number of floats.
 * Fill input before run, then consume output before the next session call.
 * A null pointer indicates an error. Never free either tensor pointer. */
float *maapetit_model_input_v1(petit_model *session, uint32_t count);
/* Interleaved RGB bytes. Required for PETIT_MODEL_FISH_NNAPI (640x384),
 * optional for CPU models starting with 1/255 quantization and NHWC
 * conversion. Same borrow rules as model_input. Null if incompatible. */
uint8_t *maapetit_model_rgb_v1(petit_model *session, uint32_t bytes);
const float *maapetit_model_run_v1(petit_model *session, uint32_t count);
uint32_t maapetit_model_profile_v1(const petit_model *session, uint8_t *out, uint32_t capacity);
void maapetit_model_free_v1(petit_model *session);
petit_fish *maapetit_fish_new_v1(const uint8_t *model, uint32_t len, uint32_t threads, int32_t profile);
/* 1280x720 BGRA. Output rows and short buffer behavior match maapetit_fish_boxes_v1. */
int32_t maapetit_fish_detect_v1(petit_fish *fish, const uint8_t *bgra, uint32_t len,
                                float *out, uint32_t capacity);
#ifdef __ANDROID__
/* Two exclusive accelerator sessions on the same 1280x720 BGRA view.
 * Submit the detector first, run segmentation while it is in flight, and
 * return both results synchronously. Provide a 320x192 byte mask. Optional
 * times[5] receives elapsed nanoseconds at detector submission, coast input,
 * coast scores, mask, and detector completion (before CPU decode).
 * Same box contract as fish_detect. -2: use independent calls. -1: error. */
int32_t maapetit_coastal_pair_v1(petit_model *fish, petit_model *coast,
                                 const uint8_t *bgra, uint32_t len, float *out,
                                 uint32_t capacity, uint8_t *mask, uint32_t mask_len,
                                 uint64_t *times);
#endif
/* UTF-8 JSON. Returns required bytes, writes only if the entire result fits. */
uint32_t maapetit_fish_profile_v1(const petit_fish *fish, uint8_t *out, uint32_t capacity);
void maapetit_fish_free_v1(petit_fish *fish);

/* Both templates are 30x36 grayscale. Keep the returned detector exclusive
 * until freed. It copies the weights and reuses its own scratch space. */
typedef struct petit_reticle petit_reticle;
petit_reticle *maapetit_reticle_new_v1(const uint8_t *miss, const uint8_t *hit, uint32_t len);
/* For 1280x720 BGRA, return number of proposals or -1 on error. Each proposal
 * needs four doubles: x, y, score, state (0 unknown, 1 miss, 2 hit, 3 red).
 * If capacity in proposals is too small the output is left untouched. */
int32_t maapetit_reticle_candidates_v1(petit_reticle *detector, const uint8_t *bgra,
                                      uint32_t len, double *out, uint32_t capacity);
void maapetit_reticle_free_v1(petit_reticle *detector);
void maapetit_rod_button_v1(int32_t point[2]);
/* point is the current physical touch (x,y), updated in place. Fish and ring
 * coordinates are in the 1280x720 view. Returns 1 for a target, 0 if absent,
 * or -1 for an invalid buffer. Supply twice count doubles, up to 5040 fish. */
int32_t maapetit_coastal_drag_v1(int32_t point[2], double rx, double ry,
                                const double *fish, uint32_t count);

/* Detection outputs use the desktop viewport. Fish tensor is [6,5040].
 * Returns required number of six-float rows (x, y, w, h, score, gold).
 * Short buffers are not modified. Negative values indicate errors. */
int32_t maapetit_fish_boxes_v1(const float *input, uint32_t len, float *out, uint32_t capacity);
/* States and labels: 0 unknown/none, 1 miss, 2 hit/solid, 3 red. */
int32_t maapetit_reticle_decide_v1(int32_t state, int32_t label, double confidence);

/* Reader copies UTF-8 assets. Each names row starts with the canonical name,
 * followed by optional tab-separated English aliases. The ARGB band covers
 * rows 44..61 (exclusive) of a 416x90 toast, or 240x90 for legacy recordings.
 * Reset before each sheet, then vote once per
 * readable row using the OCR tensor and source crop width including padding.
 * The result is borrowed UTF-8 (or null) and must be copied before mutation. */
typedef struct petit_catch_reader petit_catch_reader;
petit_catch_reader *maapetit_catch_builtin_v1(const uint8_t *keys, uint32_t keys_len);
petit_catch_reader *maapetit_catch_new_v1(const uint8_t *names, uint32_t names_len,
                                         const uint8_t *keys, uint32_t keys_len);
int32_t maapetit_catch_bounds_v1(const uint32_t *band, uint32_t count, int32_t out[4]);
void maapetit_catch_reset_v1(petit_catch_reader *reader);
int32_t maapetit_catch_vote_v1(petit_catch_reader *reader, const float *scores,
    uint32_t count, uint32_t classes, uint32_t width);
/* infer feature only. Vote directly from an unscaled width by 24 ARGB crop.
 * count is in pixels. Width, return values and lifetime match catch_vote. */
int32_t maapetit_catch_recognize_v1(petit_model *session, petit_catch_reader *reader,
    const uint32_t *argb, uint32_t count, uint32_t width);
const char *maapetit_catch_result_v1(const petit_catch_reader *reader);
/* Three unopposed votes allow the host to stop collecting live frames. */
const char *maapetit_catch_settled_v1(const petit_catch_reader *reader);
void maapetit_catch_free_v1(petit_catch_reader *reader);

/* Coast segmentation uses disjoint buffers and aligned float planes.
 * Input: 1280x720 BGRA bytes to 3x192x320 RGB floats.
 * Mask: 3x192x320 logits (land, sea, pier) to 320x192 opened labels.
 * Lengths count elements of each buffer. Returns 0 or -1 on invalid arguments. */
int32_t maapetit_coast_input_v1(const uint8_t *bgra, uint32_t len,
                                float *out, uint32_t capacity);
int32_t maapetit_coast_mask_v1(const float *logits, uint32_t count,
                               uint8_t *mask, uint32_t capacity);

/* Mask: 320x192 labels, 0 land, 1 sea, 2 pier. Returns 1 for a valid coast,
 * 0 if unavailable or -1 for bad arguments. Output: normal x/y, distance, pier. */
int32_t maapetit_shore_v1(const uint8_t *mask, uint32_t len, float out[4]);
typedef struct petit_patrol petit_patrol;
enum petit_patrol_action {
    PATROL_OBSERVE, PATROL_WALK, PATROL_SHORT_WALK, PATROL_FACE_SEA,
    PATROL_CAST, PATROL_LOST_COAST, PATROL_BLOCKED, PATROL_NOT_READY
};
petit_patrol *maapetit_patrol_new_v1(void);
/* Optional coast[4] and normalized fish[2]. Output: direction or yaw in degrees.
 * Use one exclusive owner and free the handle once after the final step. */
int32_t maapetit_patrol_step_v1(petit_patrol *p, int32_t ready, const float *coast,
                                const float *fish, int32_t stalled, float out[2]);
void maapetit_patrol_free_v1(petit_patrol *p);

/* Complete coastal run. One exclusive owner. Times use monotonic milliseconds.
 * patrol=0 runs one cast, patrol=1 runs the bounded near-shore task.
 * Request a sensor, supply the corresponding observation once, execute the
 * returned command, then request again. Stop on any negative return code. */
typedef struct petit_run petit_run;
enum petit_sensor { RUN_SCAN, RUN_AIM, RUN_BITE, RUN_REEL, RUN_EVIDENCE, RUN_DONE };
enum petit_input {
    INPUT_DELAY, INPUT_SWIPE, INPUT_AIM, INPUT_ADJUST, INPUT_RELEASE,
    INPUT_HOLD, INPUT_REST, INPUT_STOP, INPUT_MOVE, INPUT_PAN
};
petit_run *maapetit_run_new_v1(int32_t patrol, uint64_t now);
/* Defaults then maxima, each in order: casts, seconds, equipped-food taps. */
int32_t maapetit_patrol_limits_v1(uint32_t out[6]);
/* Patrol only. casts 1..12, seconds 1..720. Zero selects the respective
 * default (3, 180). Invalid limits return -1 from validate (0 on success)
 * or NULL from new. Use maapetit_run_free_v1 for either constructor. */
int32_t maapetit_run_validate_patrol_v1(uint32_t casts, uint32_t seconds);
petit_run *maapetit_run_patrol_v1(uint64_t now, uint32_t casts, uint32_t seconds);
/* v2 opts into at most 0..8 equipped-food taps. v1 never consumes food. */
int32_t maapetit_run_validate_patrol_v2(uint32_t casts, uint32_t seconds, uint32_t meals);
/* v3 adds INPUT_MOVE: [code, 0, x, y, end_x, end_y, lease_ms, tracking].
 * With tracking=1 use a full-resolution detector on the next scan.
 * INPUT_PAN: [code, 0, stick_x, stick_y, camera_x, camera_y, lease_ms, 0].
 * Keep the stick down between MOVE and PAN. Lift the camera on the first
 * MOVE after a PAN. Release both on other commands and cancel on expiry. */
petit_run *maapetit_run_patrol_v3(uint64_t now, uint32_t casts, uint32_t seconds, uint32_t meals);
/* One direction until interrupted or unable to proceed. Uses equipped food automatically. */
petit_run *maapetit_run_island_v1(void);
/* Same route for a measurement window. Requires positive seconds. */
petit_run *maapetit_run_timed_island_v1(uint64_t now, uint32_t seconds);
/* Navigation only. Requires an explicit 1..720 second duration. Uses
 * continuous joystick input like patrol_v3, never casts or eats. */
petit_run *maapetit_run_survey_v1(uint64_t now, uint32_t seconds);
petit_run *maapetit_run_patrol_v2(uint64_t now, uint32_t casts, uint32_t seconds, uint32_t meals);
int32_t maapetit_run_request_v1(const petit_run *run);
/* out[8] = input, settle_ms, from_x, from_y, to_x, to_y, duration_ms, hold_ms.
 * SCAN requires packed 1280x576 BGRA, 320x192 labels and up to 4096 (x,y)
 * center pairs in 1280x720. If READY is clear and held=0, all three
 * buffers may be NULL with zero lengths. Other frame requests use only
 * the HUD flags.
 * All buffers must be disjoint and remain valid until the call returns. */
int32_t maapetit_run_frame_v1(petit_run *run, uint64_t now, uint32_t flags,
    uint32_t held, uint64_t since_input_ms, const uint8_t *pixels, uint32_t bytes,
    const uint8_t *mask, uint32_t len, const float *centers, uint32_t count, int32_t out[8]);
enum petit_frame_action {
    PETIT_ACTION_NONE, PETIT_EAT, PETIT_RETRACT, PETIT_OPEN_TOOLS, PETIT_SELECT_ROD,
    PETIT_CONFIRM_CATCH, PETIT_LOOK_DOWN
};
/* Same input contract as v1, with gear HUD cues enabled. out[0..7] as in v1,
 * out[8] is petit_frame_action, out[9] signals a lost shadow during approach. */
int32_t maapetit_run_frame_v2(petit_run *run, uint64_t now, uint32_t flags,
    uint32_t held, uint64_t since_input_ms, const uint8_t *pixels, uint32_t bytes,
    const uint8_t *mask, uint32_t len, const float *centers, uint32_t count, int32_t out[10]);
/* Optional BITE diagnostics. Returns the same HUD flags as coastal_observe_v2.
 * elapsed_ms runs from release completion to frame delivery. first_dip_ms is
 * -1 without a stable float, 0 while watching, positive on confirmed motion.
 * Supply non-overlapping BGRA and output buffers. */
int32_t maapetit_run_bite_hud_v1(petit_run *run, const uint8_t *bgra, uint32_t len,
    uint64_t elapsed_ms, int32_t *first_dip_ms);
/* Same HUD flags, input and timing as v1. sample = [first_dip_ms, score,
 * left, top, size, hook_pixels, background_pixels] in source coordinates.
 * Partial matches require the line-out HUD and 700 ms since release.
 * Zero means no candidate.
 * Only the HUD flags drive input. */
int32_t maapetit_run_bite_hud_v2(petit_run *run, const uint8_t *bgra, uint32_t len,
    uint64_t elapsed_ms, int32_t sample[7]);
/* Append a shadow probe number to the v2 sample. 0 means skip. 1 begins
 * a fresh sequence, including after a gap in the line HUD. At most six
 * probes per cast. This suggestion cannot change the returned HUD flags. */
int32_t maapetit_run_bite_hud_v3(petit_run *run, const uint8_t *bgra, uint32_t len,
    uint64_t elapsed_ms, int32_t sample[8]);
/* Search center in 1280x576 source pixels, available after release.
 * Returns 1 for a tracked cast, 0 without an anchor, -1 for invalid arguments. */
int32_t maapetit_run_bobber_anchor_v1(const petit_run *run, uint32_t anchor[2]);
/* Stable bobber before the first dip, in the same 1280x720 space as AIM.
 * Returns 1 for a confirmed center, 0 when unknown, -1 for invalid arguments. */
int32_t maapetit_run_bobber_rest_v1(const petit_run *run, double center[2]);
/* Live AIM while the rod is held. Supply count pairs of model coordinates.
 * age_ms is time from frame delivery. Omit the direction flags unless a
 * single fish is visible. The eight output integers use the frame layout. */
int32_t maapetit_run_aim_v1(petit_run *run, uint64_t now, uint64_t since_input_ms,
    uint64_t age_ms, uint32_t flags, double rx, double ry, const double *centers,
    uint32_t count, int32_t out[8]);
/* EVIDENCE: confirmed UTF-8 name up to 256 bytes or zero bytes if unconfirmed. */
int32_t maapetit_run_landed_v1(petit_run *run, uint64_t now, const uint8_t *name,
    uint32_t len, int32_t out[8]);
/* Stop without discarding confirmed catches. Host must cancel any active input. */
void maapetit_run_interrupt_v1(petit_run *run);
/* DONE: byte count of UTF-8 JSON without NUL (reason, attempts, bites, catches, meal_requests). */
int32_t maapetit_run_result_v1(const petit_run *run, uint8_t *out, uint32_t capacity);
/* Enable search counters and snapshot completed scan intervals as UTF-8 JSON. */
int32_t maapetit_run_search_profile_v1(petit_run *run, uint8_t *out, uint32_t capacity);
/* Opt-in, local only. At most 12 pairs per reason per session. First call
   enables capture. Subsequent calls consume one pair or return 0 if none.
   Reasons: 1 lost mid-approach, 2 shallows, 3 distant, 4 low. Out contains
   x0,y0,x1,y1,elapsed_ms then two 112x80 ARGB crops, capacity in words. */
int32_t maapetit_run_search_sample_v1(petit_run *run, uint32_t *out, uint32_t capacity);
void maapetit_run_free_v1(petit_run *run);

/* One cast per handle. Use a single owner, monotonic milliseconds and held=0/1.
 * Step returns an action or -1. On any terminal action (>=6) or error release
 * the active touch. Free the handle once, after its last use. */
typedef struct petit_cast petit_cast;
enum petit_cast_action {
    PETIT_AIM, PETIT_ADJUST, PETIT_RELEASE, PETIT_WAIT, PETIT_HOLD, PETIT_REST,
    PETIT_NOT_READY, PETIT_NO_FISH, PETIT_NO_BITE, PETIT_NO_REEL,
    PETIT_FINISHED, PETIT_TIMEOUT, PETIT_CANCELLED
};
petit_cast *maapetit_cast_new_v1(void);
int32_t maapetit_cast_step_v1(petit_cast *cast, uint64_t now_ms, uint32_t flags,
                              uint32_t held, uint64_t since_input_ms);
void maapetit_cast_free_v1(petit_cast *cast);

/* UTF-8 JSON, without a trailing NUL. Caller owns both buffers.
 * Returns required bytes, or zero for a transport failure.
 * If capacity is insufficient, retry with the returned size.
 * A null output and zero capacity can be used to query the size. */
uint32_t maapetit_flower_plan_v1(const uint8_t *input, uint32_t len,
                                uint8_t *output, uint32_t capacity);

uint32_t maapetit_flower_step_v1(const uint8_t *input, uint32_t len,
                                uint8_t *output, uint32_t capacity);

uint32_t maapetit_flower_touch_v1(const uint8_t *input, uint32_t len,
                                uint8_t *output, uint32_t capacity);

uint32_t maapetit_flower_stock_v1(const uint8_t *input, uint32_t len,
                                uint8_t *output, uint32_t capacity);

/* Coordinates and pitch are in the supplied frame's pixels. The host owns the
 * immutable pixels and supplies the row stride in bytes, including any padding. */
enum PetitPixelFormat { PETIT_BGR = 0, PETIT_RGBA = 1, PETIT_BGRA = 2 };
typedef struct {
    const uint8_t *data;
    uint32_t len, width, height, stride, format;
} PetitImage;
enum PetitPreviewFlags {
    PETIT_BLOCKED = 1, PETIT_SHADED = 2, PETIT_METER = 4,
    PETIT_NAME = 8, PETIT_NEAR_HEADER = 16
};
typedef struct {
    int32_t x, y, grid_x, grid_y;
    double pitch_x, pitch_y;
    uint32_t flags;
} PetitFlowerProbe;
typedef struct { int32_t x, y; } PetitPoint;

/* 1 = detected, 0 = no evidence, -1 = invalid buffer or arguments.
 * Only a successful preview writes the output point. */
int32_t maapetit_flower_preview_v1(const PetitImage *frame, const PetitFlowerProbe *probe,
                                  PetitPoint *out);
int32_t maapetit_flower_changed_v1(const PetitImage *before, const PetitImage *after,
                                  int32_t x, int32_t y);

/* Raw C-order 32×32×3 BGR icons (skip the .npy header), bud then bloom.
 * Digits are samples × 12 × 8 bytes, with one uint8_t label per sample. */
typedef struct {
    const uint8_t *icons, *digits, *labels;
    uint32_t icons_len, samples;
} PetitFlowerAtlas;
typedef struct { int32_t icon; uint32_t count; } PetitFlowerStack;

/* Pass count normalized 80×80 cards and count writable stacks.
 * Returns 0 on success, -1 on invalid arguments without writing output.
 * An unknown icon is -1. An unreadable quantity is 0. */
int32_t maapetit_flower_read_v1(const PetitFlowerAtlas *atlas, const PetitImage *cards,
                               uint32_t count, PetitFlowerStack *out);

/* Scan a 1280×720 inventory frame. sx, sy are the horizontal and vertical
 * card scales relative to 16:9. Returns stack count or -1 on error.
 * If capacity is insufficient, nothing is written. */
int32_t maapetit_flower_scan_v1(const PetitFlowerAtlas *atlas, const PetitImage *frame,
                               double sx, double sy, PetitFlowerStack *out, uint32_t capacity);

#ifdef __cplusplus
}
#endif
