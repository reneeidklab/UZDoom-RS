/*
** uzdoom_voip.h
**
** VoIP push-to-talk para partidas multiplayer. Camada C++ sobre uzdoom-rs-voip.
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

namespace UZDoomVoip
{
    // Cria o engine Rust. Chame uma vez na inicialização.
    void Initialize();
    void Shutdown();

    // Posição e direção do ouvinte (jogador local). yaw em radianos, 0 = +X.
    void SetListener(float x, float y, float z, float yawRadians);

    // Chame uma vez por tic. Lê o botão de push-to-talk, captura o microfone
    // apenas enquanto ele estiver pressionado e envia os pacotes gerados.
    void Tick();

    // Pacote de voz recebido da rede para um jogador remoto.
    bool OnRemotePacket(uint8_t speakerId, const uint8_t* data, uint32_t len,
                        float x, float y, float z);
    void RemovePlayer(uint8_t speakerId);

    // Mixagem estéreo (L, R intercalados) para o backend de áudio.
    void MixStereo(int16_t* out, uint32_t sampleCount);

    // Estado atual do botão "voicetalk" (bind: +voicetalk / -voicetalk).
    bool IsPushToTalkDown();

    // Volume individual de um jogador remoto (1.0 = 100%, até 3.0 = 300%).
    void SetSpeakerGain(uint8_t speakerId, float gain);
    float GetSpeakerGain(uint8_t speakerId);
    bool IsSpeakerTalking(uint8_t speakerId);
    float GetSpeakerVoiceLevel(uint8_t speakerId);

    // Verdadeiro enquanto o microfone local está capturando (PTT pressionado).
    bool IsTalking();

    // Verdadeiro quando o jogo foi iniciado com -voiptest: habilita o VoIP no singleplayer
    // (a voz volta para o próprio jogador, sem rede).
    bool IsTestModeEnabled();
}
