#pragma once

#include <cstdint>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct UzrsEngineConfig {
    uint32_t tick_rate;
} UzrsEngineConfig;

void* uzrs_engine_create(
    const UzrsEngineConfig* config
);

bool uzrs_engine_tick(void* handle);

uint64_t uzrs_engine_get_tick_count(
    const void* handle
);

uint32_t uzrs_engine_get_tick_rate(
    const void* handle
);

void uzrs_engine_destroy(void* handle);

#ifdef __cplusplus
}
#endif