/*
** uzdoom_voip.cpp
**
** VoIP push-to-talk para partidas multiplayer.
**
**---------------------------------------------------------------------------
**
** Copyright 2025-2026 UZDoom Maintainers and Contributors
**
** SPDX-License-Identifier: GPL-3.0-or-later
**
**---------------------------------------------------------------------------
*/

#include "uzdoom_voip.h"
#include "uzdoom_voip_core.h"

#include <algorithm>
#include <cstring>

#include "c_buttons.h"
#include "c_console.h"
#include "c_cvars.h"
#include "d_net.h"
#include "i_sound.h"

// Ponte de captura definida em common/audio/sound/oalsound.cpp.
// Não incluímos headers do OpenAL aqui: o build usa DYN_OPENAL.
void* UZDoomVoipCaptureOpen(const char* deviceName, uint32_t sampleRate, uint32_t bufferSamples);
void UZDoomVoipCaptureStart(void* device);
void UZDoomVoipCaptureStop(void* device);
void UZDoomVoipCaptureClose(void* device);
uint32_t UZDoomVoipCaptureAvailable(void* device);
void UZDoomVoipCaptureRead(void* device, int16_t* out, uint32_t count);

// Opções do jogador (salvas em config).
CVAR(Bool,  voip_enabled,    true,   CVAR_ARCHIVE)
CVAR(String, voip_device,    "Default", CVAR_ARCHIVE)  // microfone ("Default" = padrão do sistema)
CVAR(Float, voip_range,      1200.f, CVAR_ARCHIVE)  // distância de silêncio (unidades do mapa)
CVAR(Float, voip_fullvolume, 200.f,  CVAR_ARCHIVE)  // até esta distância, volume máximo
CVAR(Float, voip_volume,     1.0f,   CVAR_ARCHIVE)  // ganho final da voz

namespace UZDoomVoip
{
    namespace
    {
        // 8 kHz mono, quadros de 20 ms: formato típico de voz e leve na rede.
        constexpr uint32_t kSampleRate   = 8000;
        constexpr uint32_t kFrameSamples = 160;

        // Buffer de saída: 2 quadros estéreo de 20 ms (40 ms no total).
        constexpr int kStreamBufferBytes = static_cast<int>(kFrameSamples * 2 * 2 * sizeof(int16_t));

        void*        g_engine  = nullptr;
        void*        g_capture = nullptr;   // dispositivo de captura (opaco)
        SoundStream* g_stream  = nullptr;   // stream de saída da voz (dono: este módulo)
        bool         g_streamAttempted = false;
        uint8_t      g_packet[UZRS_VOIP_MAX_PACKET_SIZE];
        int16_t      g_samples[UZRS_VOIP_MAX_FRAME_SAMPLES];

        void OpenCapture()
        {
            if (g_capture)
                return;

            // Buffer interno do dispositivo: 8 quadros.
            const char* name = (strcmp(*voip_device, "Default") == 0) ? nullptr : *voip_device;
            g_capture = UZDoomVoipCaptureOpen(name, kSampleRate, kFrameSamples * 8);

            // Microfone salvo indisponível (ex.: desconectado): usa o padrão e avisa.
            if (!g_capture && name)
            {
                Printf("[VoIP] Microfone '%s' indisponível. Usando o padrão.\n", name);
                g_capture = UZDoomVoipCaptureOpen(nullptr, kSampleRate, kFrameSamples * 8);
            }

            if (!g_capture)
            {
                Printf("[VoIP] Nenhum microfone disponível.\n");
                return;
            }

            UZDoomVoipCaptureStart(g_capture);
        }

        void CloseCapture()
        {
            if (!g_capture)
                return;

            UZDoomVoipCaptureStop(g_capture);
            UZDoomVoipCaptureClose(g_capture);
            g_capture = nullptr;
        }

        // Callback do stream: o backend de áudio pede o próximo bloco estéreo.
        // Preenche com a voz mixada (ou silêncio, se não houver vozes).
        bool VoiceStreamCallback(SoundStream* /*stream*/, void* buff, int len, void* /*userdata*/)
        {
            if (!buff || len <= 0)
                return false;

            MixStereo(static_cast<int16_t*>(buff), static_cast<uint32_t>(len) / sizeof(int16_t));
            return true;
        }

        // Cria o stream de saída uma única vez, quando o renderer de áudio existir.
        void EnsureOutputStream()
        {
            if (g_stream || g_streamAttempted)
                return;

            g_streamAttempted = true;

            if (!GSnd || GSnd->IsNull())
                return;

            g_stream = GSnd->CreateStream(VoiceStreamCallback, kStreamBufferBytes,
                SampleType_Int16, ChannelConfig_Stereo, static_cast<int>(kSampleRate), nullptr);

            if (!g_stream)
            {
                Printf("[VoIP] Não foi possível criar o stream de saída da voz.\n");
                return;
            }

            g_stream->Play(false, 1.0f);
        }

        // Transporte: entrega o pacote ao laço de rede (NCMD_VOICE em d_net.cpp).
        void SendVoicePacket(const uint8_t* data, uint32_t len)
        {
            Net_SendVoice(data, len);
        }

        void SendPending()
        {
            uint32_t len = 0;
            while ((len = uzrs_voip_pop_packet(g_engine, g_packet, sizeof(g_packet))) > 0)
            {
                SendVoicePacket(g_packet, len);
            }
        }
    }

    void Initialize()
    {
        if (g_engine)
            return;

        UzrsVoipConfig config = {};
        config.sample_rate = kSampleRate;
        config.frame_samples = kFrameSamples;
        config.full_volume_distance = static_cast<float>(voip_fullvolume);
        config.max_distance = static_cast<float>(voip_range);

        g_engine = uzrs_voip_create(&config);

        if (!g_engine)
            Printf("[VoIP] Configuração inválida (voip_range deve ser maior que voip_fullvolume).\n");
    }

    // Ordem importa: o stream precisa ser apagado enquanto o renderer ainda existe.
    // Pode ser chamado mais de uma vez (I_CloseSound pode repetir).
    void Shutdown()
    {
        if (g_stream)
        {
            g_stream->Stop();
            delete g_stream;
            g_stream = nullptr;
        }

        CloseCapture();

        if (g_engine)
        {
            uzrs_voip_destroy(g_engine);
            g_engine = nullptr;
        }
    }

    void SetListener(float x, float y, float z, float yawRadians)
    {
        if (!g_engine)
            return;

        uzrs_voip_set_listener(g_engine, x, y, z, yawRadians);
    }

    void TickImpl();

    // Inicialização preguiçosa: cria o engine Rust uma única vez.
    void Tick()
    {
        static bool initAttempted = false;
        if (!g_engine && !initAttempted)
        {
            initAttempted = true;
            Initialize();
        }

        TickImpl();
    }

    void TickImpl()
    {
        if (!g_engine)
            return;

        EnsureOutputStream();

        const bool talking = voip_enabled && IsPushToTalkDown();

        if (!talking)
        {
            // Solta o microfone ao soltar a tecla.
            CloseCapture();
            return;
        }

        OpenCapture();
        if (!g_capture)
            return;

        uint32_t available = UZDoomVoipCaptureAvailable(g_capture);
        while (available >= kFrameSamples)
        {
            UZDoomVoipCaptureRead(g_capture, g_samples, kFrameSamples);
            uzrs_voip_submit_capture(g_engine, g_samples, kFrameSamples);
            available -= kFrameSamples;
        }

        SendPending();
    }

    bool OnRemotePacket(uint8_t speakerId, const uint8_t* data, uint32_t len,
                        float x, float y, float z)
    {
        if (!g_engine || !data || len == 0)
            return false;

        return uzrs_voip_receive(g_engine, speakerId, data, len, x, y, z);
    }

    void RemovePlayer(uint8_t speakerId)
    {
        if (g_engine)
            uzrs_voip_remove_speaker(g_engine, speakerId);
    }

    void MixStereo(int16_t* out, uint32_t sampleCount)
    {
        if (!out)
            return;

        if (!g_engine)
        {
            std::memset(out, 0, sampleCount * sizeof(int16_t));
            return;
        }

        uzrs_voip_mix_stereo(g_engine, out, sampleCount);

        const float volume = static_cast<float>(voip_volume);
        if (volume == 1.0f)
            return;

        for (uint32_t i = 0; i < sampleCount; ++i)
        {
            const float scaled = out[i] * volume;
            out[i] = static_cast<int16_t>(std::clamp(scaled, -32768.0f, 32767.0f));
        }
    }

    bool IsPushToTalkDown()
    {
        // "voicetalk" está registrado em DoomButtons (d_main.cpp).
        const FButtonStatus* button = buttonMap.FindButton("voicetalk", -1);
        return button != nullptr && button->bDown;
    }
}
