/*
** uzdoom_p2p.h
**
** Netmode 2 ("Rust P2P"), ativado por -hostrust. Camada C++ sobre uzdoom-rs-p2p.
**
**---------------------------------------------------------------------------
**
** Copyright 2025-2026 UZDoom Maintainers and Contributors
**
** SPDX-License-Identifier: GPL-3.0-or-later
**
**---------------------------------------------------------------------------
*/

#pragma once

#include <cstdint>

namespace UZDoomP2P
{
    // Abre o socket UDP do transporte Rust na porta indicada (0 = automática).
    // Retorna false se o socket não puder ser aberto.
    bool Initialize(uint16_t port);
    void Shutdown();
    bool IsActive();
    bool IsConnected();
    void SetDataHandler(void (*handler)(const uint8_t* data, uint32_t length));

    // Inicia a conexão com "ip:porta" (IPv4), por exemplo o IP do Radmin VPN.
    bool Connect(const char* address);

    // Lê pacotes e processa eventos. Chame uma vez por tic.
    void Tick();

    // Envia um payload confirmável (até 1200 bytes).
    bool Send(const uint8_t* data, uint32_t length);

    // Estado do transporte: UZRS_P2P_STATE_* (ver uzdoom_p2p_core.h), ou -1 se inativo.
    int32_t State();

    bool GetStats(float& rttMs, float& jitterMs);
}
