#pragma once
#include <cstdint>
#include "uzdoom_rs_core.h"
using UzrsJobCallback = void (*)(void*);

enum class UZRSJobPriority : uint32_t
{
    High = 0,
    Normal = 1,
    Low = 2
};

void uzrs_engine_begin_tick(const void* handle);
void uzrs_engine_end_tick(const void* handle);

bool uzrs_engine_get_tick_statistics(
    const void* handle,
    UzrsTickStatistics* output
);

namespace UZDoomRS
{
    void Initialize();
    void BeginTick();
    void EndTick();
    void Tick();
    void Shutdown();

    uint64_t GetTickCount();

    bool SubmitJob(UzrsJobCallback callback, void* userData);
    bool SubmitJobWithPriority(
        UzrsJobCallback callback,
        void* userData,
        UZRSJobPriority priority
    );
    void WaitForJobs();
    uint32_t GetWorkerCount();

    bool GetTickStatistics(UzrsTickStatistics& statistics);
}
