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

typedef void (*UzrsJobCallback)(void* user_data);

bool uzrs_jobs_submit(
    const void* handle,
    UzrsJobCallback callback,
    void* user_data
);

void uzrs_jobs_wait_idle(const void* handle);

uint32_t uzrs_jobs_get_worker_count(const void* handle);

void uzrs_engine_destroy(void* handle);

#ifdef __cplusplus
}
#endif