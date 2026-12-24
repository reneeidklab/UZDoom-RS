
#include <cstdint>
#include <iostream>

#include "../include/uzdoom_rs_core.h"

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
