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
#include <cmath>
#include <cstring>

#include "c_buttons.h"
#include "c_console.h"
#include "c_cvars.h"
#include "d_net.h"
#include "playsim/d_player.h"
#include "i_sound.h"
#include "vm.h"
#include "m_argv.h"

// Flag de linha de comando -voiptest (definida em d_main.cpp).
EXTERN_FARG(voiptest);

// Funções nativas chamadas pelo ZScript (classe UZVoip, ver zscript/ui/statusbar/voip.zs).
static int UZVoipIsTalking()
{
    return UZDoomVoip::IsTalking() ? 1 : 0;
}

static int UZVoipGetGain(int player)
{
    return player >= 0 && player < MAXPLAYERS
        ? static_cast<int>(UZDoomVoip::GetSpeakerGain(static_cast<uint8_t>(player)) * 100.0f + 0.5f) : 100;
}

static double UZVoipGetPlayerVolume(int player)
{
    return player >= 0 && player < MAXPLAYERS ? UZDoomVoip::GetSpeakerVoiceLevel(static_cast<uint8_t>(player)) : 0.0;
}

static int UZVoipGetPlayerKeyHeld(int player)
{
    return player >= 0 && player < MAXPLAYERS && UZDoomVoip::IsSpeakerTalking(static_cast<uint8_t>(player));
}

EXTERN_CVAR(Float, voip_range)

// Actor::CanMonsterHearVoip(player, threshold): o monstro "ouve" o jogador se ele estiver
// falando, com volume acima do limiar e dentro do alcance de voz (voip_range).
static bool UZVoipCanMonsterHear(AActor* self, int player, double threshold)
{
    if (!self || player < 0 || player >= MAXPLAYERS)
        return false;

    AActor* speaker = players[player].mo;
    if (!speaker)
        return false;

    const double dx = self->Pos().X - speaker->Pos().X;
    const double dy = self->Pos().Y - speaker->Pos().Y;
    if (std::sqrt(dx * dx + dy * dy) > static_cast<double>(voip_range))
        return false;

    const uint8_t id = static_cast<uint8_t>(player);
    return UZDoomVoip::IsSpeakerTalking(id) && UZDoomVoip::GetSpeakerVoiceLevel(id) >= threshold;
}

static void UZVoipSetGain(int player, int percent)
{
    if (player >= 0 && player < MAXPLAYERS)
        UZDoomVoip::SetSpeakerGain(static_cast<uint8_t>(player), percent / 100.0f);
}

DEFINE_ACTION_FUNCTION_NATIVE(_StatusBarCore, VoipIsTalking, UZVoipIsTalking)
{
    PARAM_PROLOGUE;
    ACTION_RETURN_BOOL(UZVoipIsTalking());
}

DEFINE_ACTION_FUNCTION_NATIVE(_Voip, GetPlayerVoipVolume, UZVoipGetPlayerVolume)
{
    PARAM_PROLOGUE;
    PARAM_INT(player);
    ACTION_RETURN_FLOAT(UZVoipGetPlayerVolume(player));
}

DEFINE_ACTION_FUNCTION_NATIVE(_Voip, GetPlayerVoipKeyHeld, UZVoipGetPlayerKeyHeld)
{
    PARAM_PROLOGUE;
    PARAM_INT(player);
    ACTION_RETURN_BOOL(UZVoipGetPlayerKeyHeld(player));
}

DEFINE_ACTION_FUNCTION(AActor, CanMonsterHearVoip)
{
    PARAM_SELF_PROLOGUE(AActor);
    PARAM_INT(player);
    PARAM_FLOAT(threshold);
    ACTION_RETURN_BOOL(UZVoipCanMonsterHear(self, player, threshold));
}

DEFINE_ACTION_FUNCTION_NATIVE(_StatusBarCore, VoipGetGain, UZVoipGetGain)
{
    PARAM_PROLOGUE;
    PARAM_INT(player);
    ACTION_RETURN_INT(UZVoipGetGain(player));
}

DEFINE_ACTION_FUNCTION_NATIVE(_StatusBarCore, VoipSetGain, UZVoipSetGain)
{
    PARAM_PROLOGUE;
    PARAM_INT(player);
    PARAM_INT(percent);
    UZVoipSetGain(player, percent);
    return 0;
}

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
CVAR(Float, voip_vol_1,  1.0f, CVAR_ARCHIVE)
CVAR(Float, voip_vol_2,  1.0f, CVAR_ARCHIVE)
CVAR(Float, voip_vol_3,  1.0f, CVAR_ARCHIVE)
CVAR(Float, voip_vol_4,  1.0f, CVAR_ARCHIVE)
CVAR(Float, voip_vol_5,  1.0f, CVAR_ARCHIVE)
CVAR(Float, voip_vol_6,  1.0f, CVAR_ARCHIVE)
CVAR(Float, voip_vol_7,  1.0f, CVAR_ARCHIVE)
CVAR(Float, voip_vol_8,  1.0f, CVAR_ARCHIVE)
CVAR(Float, voip_vol_9,  1.0f, CVAR_ARCHIVE)
CVAR(Float, voip_vol_10, 1.0f, CVAR_ARCHIVE)
CVAR(Float, voip_vol_11, 1.0f, CVAR_ARCHIVE)
CVAR(Float, voip_vol_12, 1.0f, CVAR_ARCHIVE)
CVAR(Float, voip_vol_13, 1.0f, CVAR_ARCHIVE)
CVAR(Float, voip_vol_14, 1.0f, CVAR_ARCHIVE)
CVAR(Float, voip_vol_15, 1.0f, CVAR_ARCHIVE)
CVAR(Float, voip_vol_16, 1.0f, CVAR_ARCHIVE)
CVAR(Float, voip_vol_17, 1.0f, CVAR_ARCHIVE)
CVAR(Float, voip_vol_18, 1.0f, CVAR_ARCHIVE)
CVAR(Float, voip_vol_19, 1.0f, CVAR_ARCHIVE)
CVAR(Float, voip_vol_20, 1.0f, CVAR_ARCHIVE)
CVAR(Float, voip_vol_21, 1.0f, CVAR_ARCHIVE)
CVAR(Float, voip_vol_22, 1.0f, CVAR_ARCHIVE)
CVAR(Float, voip_vol_23, 1.0f, CVAR_ARCHIVE)
CVAR(Float, voip_vol_24, 1.0f, CVAR_ARCHIVE)
CVAR(Float, voip_vol_25, 1.0f, CVAR_ARCHIVE)
CVAR(Float, voip_vol_26, 1.0f, CVAR_ARCHIVE)
CVAR(Float, voip_vol_27, 1.0f, CVAR_ARCHIVE)
CVAR(Float, voip_vol_28, 1.0f, CVAR_ARCHIVE)
CVAR(Float, voip_vol_29, 1.0f, CVAR_ARCHIVE)
CVAR(Float, voip_vol_30, 1.0f, CVAR_ARCHIVE)
CVAR(Float, voip_vol_31, 1.0f, CVAR_ARCHIVE)
CVAR(Float, voip_vol_32, 1.0f, CVAR_ARCHIVE)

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
        bool         g_engineInitAttempted = false;
        uint8_t      g_packet[UZRS_VOIP_MAX_PACKET_SIZE];
        int16_t      g_samples[UZRS_VOIP_MAX_FRAME_SAMPLES];

        float g_listener[3] = {0.0f, 0.0f, 0.0f};  // posição do ouvinte, usada no teste local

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

            if (!GSnd || GSnd->IsNull())
                return;

            g_streamAttempted = true;

            g_stream = GSnd->CreateStream(VoiceStreamCallback, kStreamBufferBytes,
                SampleType_Int16, ChannelConfig_Stereo, static_cast<int>(kSampleRate), nullptr, false);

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
            if (!netgame)
            {
                // Sem rede (-voiptest): a voz volta para o próprio jogador, para testar
                // captura, codec, jitter e mixagem localmente.
                UZDoomVoip::OnRemotePacket(static_cast<uint8_t>(consoleplayer), data, len,
                    g_listener[0], g_listener[1], g_listener[2]);
                return;
            }

            Net_SendVoice(data, len);
        }

        // Aplica os volumes do submenu (voip_vol_k) ao mixer. Slot k do menu
        // corresponde ao jogador de índice k-1 (o id usado pelo motor Rust).
        void SyncPlayerVolumes()
        {
            if (!g_engine)
                return;

            const float volumes[32] = {
                static_cast<float>(voip_vol_1),  static_cast<float>(voip_vol_2),
                static_cast<float>(voip_vol_3),  static_cast<float>(voip_vol_4),
                static_cast<float>(voip_vol_5),  static_cast<float>(voip_vol_6),
                static_cast<float>(voip_vol_7),  static_cast<float>(voip_vol_8),
                static_cast<float>(voip_vol_9),  static_cast<float>(voip_vol_10),
                static_cast<float>(voip_vol_11), static_cast<float>(voip_vol_12),
                static_cast<float>(voip_vol_13), static_cast<float>(voip_vol_14),
                static_cast<float>(voip_vol_15), static_cast<float>(voip_vol_16),
                static_cast<float>(voip_vol_17), static_cast<float>(voip_vol_18),
                static_cast<float>(voip_vol_19), static_cast<float>(voip_vol_20),
                static_cast<float>(voip_vol_21), static_cast<float>(voip_vol_22),
                static_cast<float>(voip_vol_23), static_cast<float>(voip_vol_24),
                static_cast<float>(voip_vol_25), static_cast<float>(voip_vol_26),
                static_cast<float>(voip_vol_27), static_cast<float>(voip_vol_28),
                static_cast<float>(voip_vol_29), static_cast<float>(voip_vol_30),
                static_cast<float>(voip_vol_31), static_cast<float>(voip_vol_32),
            };

            for (uint32_t i = 0; i < 32; ++i)
                uzrs_voip_set_speaker_gain(g_engine, static_cast<uint8_t>(i), volumes[i]);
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

        // I_CloseSound também é usado ao reiniciar o áudio. Permite recriar
        // engine e stream quando o novo renderer estiver disponível.
        g_streamAttempted = false;
        g_engineInitAttempted = false;
    }

    void SetListener(float x, float y, float z, float yawRadians)
    {
        g_listener[0] = x;
        g_listener[1] = y;
        g_listener[2] = z;

        if (!g_engine)
            return;

        uzrs_voip_set_listener(g_engine, x, y, z, yawRadians);
    }

    void TickImpl();

    // Inicialização preguiçosa: cria o engine Rust uma única vez.
    void Tick()
    {
        if (!g_engine && !g_engineInitAttempted)
        {
            g_engineInitAttempted = true;
            Initialize();
        }

        TickImpl();
    }

    void TickImpl()
    {
        if (!g_engine)
            return;

        EnsureOutputStream();
        SyncPlayerVolumes();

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

    void SetSpeakerGain(uint8_t speakerId, float gain)
    {
        if (g_engine)
            uzrs_voip_set_speaker_gain(g_engine, speakerId, gain);
    }

    float GetSpeakerGain(uint8_t speakerId)
    {
        return g_engine ? uzrs_voip_get_speaker_gain(g_engine, speakerId) : 1.0f;
    }

    bool IsSpeakerTalking(uint8_t speakerId)
    {
        return g_engine && uzrs_voip_speaker_talking(g_engine, speakerId);
    }

    float GetSpeakerVoiceLevel(uint8_t speakerId)
    {
        return g_engine ? uzrs_voip_speaker_voice_level(g_engine, speakerId) : 0.0f;
    }

    bool IsTalking()
    {
        return voip_enabled && g_capture != nullptr && IsPushToTalkDown();
    }

    bool IsTestModeEnabled()
    {
        return Args != nullptr && Args->CheckParm(FArg_voiptest) != 0;
    }

    bool IsPushToTalkDown()
    {
        // "voicetalk" está registrado em DoomButtons (d_main.cpp).
        const FButtonStatus* button = buttonMap.FindButton("voicetalk", -1);
        return button != nullptr && button->bDown;
    }
}
