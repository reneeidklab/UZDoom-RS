
#include "uzdoom_rs.h"
#include "uzdoom_rs_core.h"

#include "c_console.h"

namespace UZDoomRS
{
    static void* EngineHandle = nullptr;

    void Initialize()
    {
        if (EngineHandle != nullptr)
            return;

        UzrsEngineConfig config = {};
        config.tick_rate = 35;

        EngineHandle = uzrs_engine_create(&config);

        if (EngineHandle == nullptr)
        {
            Printf("[UZDoom-RS] Failed to initialize Rust Core!\n");
            return;
        }

        Printf("[UZDoom-RS] Rust Core initialized!\n");
        Printf("[UZDoom-RS] Tick rate: %u\n",
            uzrs_engine_get_tick_rate(EngineHandle));
    }

    void Tick()
    {
        if (EngineHandle == nullptr)
            return;

        uzrs_engine_tick(EngineHandle);

        if (uzrs_engine_get_tick_count(EngineHandle) % 350 == 0)
        {
            Printf("[UZDoom-RS] 350 ticks processed!\n");
        }
    }

    void Shutdown()
    {
        if (EngineHandle == nullptr)
            return;

        uzrs_engine_destroy(EngineHandle);
        EngineHandle = nullptr;

        Printf("[UZDoom-RS] Rust Core shutdown!\n");
    }

    uint64_t GetTickCount()
    {
        if (EngineHandle == nullptr)
            return 0;

        return uzrs_engine_get_tick_count(EngineHandle);
    }

    bool SubmitJob(UzrsJobCallback callback, void* userData)
    {
        if (EngineHandle == nullptr)
            return false;

        return uzrs_jobs_submit(
            EngineHandle,
            callback,
            userData
        );
    }

    bool SubmitJobWithPriority(
        UzrsJobCallback callback,
        void* userData,
        UZRSJobPriority priority)
    {
        if (EngineHandle == nullptr)
            return false;

        return uzrs_jobs_submit_with_priority(
            EngineHandle,
            static_cast<uint32_t>(priority),
            callback,
            userData
        );
    }

    void WaitForJobs()
    {
        if (EngineHandle == nullptr)
            return;

        uzrs_jobs_wait_idle(EngineHandle);
    }

    uint32_t GetWorkerCount()
    {
        if (EngineHandle == nullptr)
            return 0;

        return uzrs_jobs_get_worker_count(EngineHandle);
    }
}
