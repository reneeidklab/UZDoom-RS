#pragma once
#include <cstdint>
using UzrsJobCallback = void (*)(void*);

enum class UZRSJobPriority : uint32_t
{
    High = 0,
    Normal = 1,
    Low = 2
};

namespace UZDoomRS
{
    void Initialize();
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
}