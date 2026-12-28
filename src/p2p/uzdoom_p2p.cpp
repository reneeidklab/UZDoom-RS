/*
** uzdoom_p2p.cpp
**
** Netmode 2 ("Rust P2P"). Camada C++ sobre o transporte uzdoom-rs-p2p.
**
**---------------------------------------------------------------------------
**
** Copyright 2025-2026 UZDoom Maintainers and Contributors
**
** SPDX-License-Identifier: GPL-3.0-or-later
**
**---------------------------------------------------------------------------
*/

#include "p2p/uzdoom_p2p.h"
#include "uzdoom_p2p_core.h"

#include "printf.h"

namespace UZDoomP2P
{
namespace
{
    // Maior payload aceito pelo transporte (MAX_PAYLOAD em uzdoom-rs-p2p).
    constexpr uint32_t MaxPayload = 1200u;

    void* g_handle = nullptr;
    void (*g_dataHandler)(const uint8_t*, uint32_t) = nullptr;
}

bool Initialize(uint16_t port)
{
    if (g_handle != nullptr)
        return true;

    g_handle = uzrs_p2p_create(port);
    if (g_handle == nullptr)
    {
        Printf("Rust P2P: could not open UDP socket on port %u.\n", static_cast<unsigned>(port));
        return false;
    }

    // Reconexão automática: após um timeout, volta a tentar o último par.
    uzrs_p2p_set_auto_reconnect(g_handle, true);
    Printf("Rust P2P: UDP socket listening on port %u.\n", static_cast<unsigned>(port));
    return true;
}

void Shutdown()
{
    if (g_handle != nullptr)
    {
        uzrs_p2p_destroy(g_handle);
        g_handle = nullptr;
    }
    g_dataHandler = nullptr;
}

bool IsActive()
{
    return g_handle != nullptr;
}

bool IsConnected()
{
    return State() == UZRS_P2P_STATE_CONNECTED;
}

void SetDataHandler(void (*handler)(const uint8_t*, uint32_t))
{
    g_dataHandler = handler;
}

bool Connect(const char* address)
{
    if (g_handle == nullptr || address == nullptr)
        return false;

    const bool ok = uzrs_p2p_connect(g_handle, address);
    Printf("Rust P2P: connecting to %s%s\n", address, ok ? "" : " (invalid address or unresolved host)");
    return ok;
}

void Tick()
{
    if (g_handle == nullptr)
        return;

    uzrs_p2p_poll(g_handle);

    uint8_t buffer[MaxPayload];
    uint32_t kind = 0u;
    for (;;)
    {
        const int32_t length = uzrs_p2p_next_event(g_handle, &kind, buffer, MaxPayload);
        if (length == -1)
            break;

        if (length == -2)
        {
            // Não deve acontecer: o buffer cobre o payload máximo. Descarta o evento.
            Printf("Rust P2P: event exceeds receive buffer; dropping it.\n");
            break;
        }

        switch (kind)
        {
        case UZRS_P2P_EVENT_CONNECTED:
            Printf("Rust P2P: peer connected.\n");
            break;
        case UZRS_P2P_EVENT_DISCONNECTED:
            Printf("Rust P2P: peer disconnected.\n");
            break;
        case UZRS_P2P_EVENT_DATA:
            if (g_dataHandler != nullptr && length > 0)
                g_dataHandler(buffer, static_cast<uint32_t>(length));
            break;
        default:
            break;
        }
    }
}

bool Send(const uint8_t* data, uint32_t length)
{
    if (g_handle == nullptr)
        return false;
    return uzrs_p2p_send(g_handle, data, length);
}

int32_t State()
{
    if (g_handle == nullptr)
        return -1;
    return uzrs_p2p_state(g_handle);
}

bool GetStats(float& rttMs, float& jitterMs)
{
    if (g_handle == nullptr)
        return false;
    return uzrs_p2p_stats(g_handle, &rttMs, &jitterMs);
}

}
