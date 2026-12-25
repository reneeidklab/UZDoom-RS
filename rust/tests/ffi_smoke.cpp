
#include <cstdint>
#include <iostream>
#include <atomic>
#include <cassert>

#include "../include/uzdoom_rs_core.h"

static void IncrementCounter(void *data)
{
	auto *counter = static_cast<std::atomic<uint32_t> *>(data);

	counter->fetch_add(1, std::memory_order_relaxed);
}

int main()
{
    UzrsEngineConfig config{};
    config.tick_rate = 35;

    void* engine = uzrs_engine_create(&config);

    if (engine == nullptr)
    {
        std::cerr << "[UZDoom-RS] Failed to create engine.\n";
        return 1;
    }

    std::cout << "[UZDoom-RS] Engine initialized.\n";
    std::cout << "[UZDoom-RS] Tick rate: "
              << uzrs_engine_get_tick_rate(engine)
              << "\n";

    std::atomic<uint32_t> counter = 0;

    for (int i = 0; i < 1000; ++i)
    {
        bool submitted = uzrs_jobs_submit(
            engine,
            IncrementCounter,
            &counter
        );

        assert(submitted);
    }

    uzrs_jobs_wait_idle(engine);

    assert(counter.load(std::memory_order_relaxed) == 1000);

    std::printf(
        "[UZDoom-RS] Jobs completed: %u\n",
        counter.load()
    );

    std::printf(
        "[UZDoom-RS] Worker threads: %u\n",
        uzrs_jobs_get_worker_count(engine)
    );

    for (int i = 0; i < 100; ++i)
    {
        if (!uzrs_engine_tick(engine))
        {
            std::cerr << "[UZDoom-RS] Tick failed.\n";
            uzrs_engine_destroy(engine);
            return 2;
        }
    }

    const uint64_t ticks =
        uzrs_engine_get_tick_count(engine);

    std::cout << "[UZDoom-RS] Total ticks: "
              << ticks << "\n";

    uzrs_engine_destroy(engine);

    std::cout << "[UZDoom-RS] Engine shutdown.\n";

    return ticks == 100 ? 0 : 3;
}
