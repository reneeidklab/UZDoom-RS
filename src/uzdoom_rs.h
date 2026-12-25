#pragma once
#include <cstdint>

namespace UZDoomRS
{
    void Initialize();
    void Tick();
    void Shutdown();

    uint64_t GetTickCount();
}