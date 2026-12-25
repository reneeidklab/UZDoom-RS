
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

    void Shutdown()
    {
        if (EngineHandle == nullptr)
            return;

        uzrs_engine_destroy(EngineHandle);
        EngineHandle = nullptr;

        Printf("[UZDoom-RS] Rust Core shutdown!\n");
    }
}
