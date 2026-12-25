#pragma once

#include <cstdint>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct UzrsTickStatistics
{
    uint64_t last_ns;
    uint64_t average_ns;
    uint64_t min_ns;
    uint64_t max_ns;
    uint64_t samples;
} UzrsTickStatistics;

void uzrs_engine_begin_tick(const void* handle);
void uzrs_engine_end_tick(const void* handle);

bool uzrs_engine_get_tick_statistics(
    const void* handle,
    UzrsTickStatistics* output
);

void* uzrs_job_group_create();

void uzrs_job_group_destroy(void* group);

void uzrs_job_group_wait(const void* group);

uint64_t uzrs_job_group_get_pending(const void* group);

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

bool uzrs_jobs_submit_with_priority(
    const void* handle,
    uint32_t priority,
    UzrsJobCallback callback,
    void* user_data
);

void uzrs_jobs_wait_idle(const void* handle);

uint32_t uzrs_jobs_get_worker_count(const void* handle);

void uzrs_engine_destroy(void* handle);

bool uzrs_jobs_submit_to_group(
    const void* handle,
    const void* group,
    uint32_t priority,
    UzrsJobCallback callback,
    void* user_data
);

// Job Dependencies

void* uzrs_jobs_submit_with_handle(
    const void* handle,
    uint32_t priority,
    UzrsJobCallback callback,
    void* user_data
);

void* uzrs_jobs_submit_after(
    const void* handle,
    const void* dependency,
    uint32_t priority,
    UzrsJobCallback callback,
    void* user_data
);

void* uzrs_jobs_submit_after_all(
    const void* handle,
    const void* const* dependencies,
    uint32_t dependency_count,
    uint32_t priority,
    UzrsJobCallback callback,
    void* user_data
);

bool uzrs_job_handle_is_completed(const void* job);

void uzrs_job_handle_wait(const void* job);

void uzrs_job_handle_destroy(void* job);

#ifdef __cplusplus
}
#endif