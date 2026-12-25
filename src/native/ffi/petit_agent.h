#pragma once
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* UTF-8 JSON, without a trailing NUL. Caller owns both buffers.
 * Returns required bytes, or zero for a transport failure.
 * If capacity is insufficient, retry with the returned size.
 * A null output and zero capacity can be used to query the size. */
uint32_t maapetit_flower_plan_v1(const uint8_t *input, uint32_t len,
                                uint8_t *output, uint32_t capacity);

uint32_t maapetit_flower_step_v1(const uint8_t *input, uint32_t len,
                                uint8_t *output, uint32_t capacity);

#ifdef __cplusplus
}
#endif
