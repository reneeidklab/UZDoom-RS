
#include "uzdoom_rs.h"
#include "uzdoom_rs_core.h"
#include "c_dispatch.h"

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

    void UZDoomRS::BeginTick()
    {
        if (EngineHandle == nullptr)
            return;

        uzrs_engine_begin_tick(EngineHandle);
    }

    void UZDoomRS::EndTick()
    {
        if (EngineHandle == nullptr)
            return;

        uzrs_engine_end_tick(EngineHandle);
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

    bool GetTickStatistics(UzrsTickStatistics& statistics)
    {
        if (EngineHandle == nullptr)
            return false;

        return uzrs_engine_get_tick_statistics(
            EngineHandle,
            &statistics
        );
    }
}

CCMD(rs_profiler)
{
    UzrsTickStatistics stats = {};

    if (!UZDoomRS::GetTickStatistics(stats))
    {
        Printf("[UZDoom-RS] Profiler unavailable!\n");
        return;
    }

    if (stats.samples == 0)
    {
        Printf("[UZDoom-RS] Waiting for profiler samples...\n");
        return;
    }

    constexpr double NS_TO_MS = 1.0 / 1000000.0;

    Printf("\n");
    Printf("====== UZDoom-RS Profiler ======\n");
    Printf("Total Ticks: %llu\n",
        static_cast<unsigned long long>(UZDoomRS::GetTickCount()));

    Printf("Last Tick:   %.3f ms\n",
        stats.last_ns * NS_TO_MS);

    Printf("Average:     %.3f ms\n",
        stats.average_ns * NS_TO_MS);

    Printf("Minimum:     %.3f ms\n",
        stats.min_ns * NS_TO_MS);

    Printf("Maximum:     %.3f ms\n",
        stats.max_ns * NS_TO_MS);

    Printf("Samples:     %llu\n",
        static_cast<unsigned long long>(stats.samples));

    Printf("===============================\n");
}
