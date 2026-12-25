#pragma once
#include <cstdint>
using UzrsJobCallback = void (*)(void*);

namespace UZDoomRS
{
    void Initialize();
    void Tick();
    void Shutdown();

    uint64_t GetTickCount();

    bool SubmitJob(UzrsJobCallback callback, void* userData);
    void WaitForJobs();
    uint32_t GetWorkerCount();
}