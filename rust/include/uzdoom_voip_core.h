#pragma once

#include <cstdint>
#include <stdbool.h>

// Contrato C ABI de uzdoom-rs-voip. Deve bater com rust/uzdoom-voip/src/lib.rs.

#define UZRS_VOIP_MAX_FRAME_SAMPLES 960
#define UZRS_VOIP_MAX_PACKET_SIZE 965

#ifdef __cplusplus
extern "C" {
#endif

typedef struct UzrsVoipConfig
{
    uint32_t sample_rate;
    uint32_t frame_samples;
    float full_volume_distance;
    float max_distance;
} UzrsVoipConfig;

void* uzrs_voip_create(const UzrsVoipConfig* config);
void uzrs_voip_destroy(void* handle);

void uzrs_voip_set_listener(const void* handle, float x, float y, float z, float yaw);

// Envia um quadro PCM mono 16 bits (count <= UZRS_VOIP_MAX_FRAME_SAMPLES).
bool uzrs_voip_submit_capture(const void* handle, const int16_t* pcm, uint32_t count);

// Retorna o tamanho do pacote copiado, ou 0 se não houver pacote ou capacity for pequeno.
uint32_t uzrs_voip_pop_packet(const void* handle, uint8_t* out, uint32_t capacity);

bool uzrs_voip_receive(
    const void* handle,
    uint8_t speaker_id,
    const uint8_t* data,
    uint32_t len,
    float x,
    float y,
    float z
);

void uzrs_voip_remove_speaker(const void* handle, uint8_t speaker_id);

// Ganho por emissor: 1.0 = 100%, faixa 0.0 a 3.0 (0% a 300%).
void uzrs_voip_set_speaker_gain(const void* handle, uint8_t speaker_id, float gain);
float uzrs_voip_get_speaker_gain(const void* handle, uint8_t speaker_id);
bool uzrs_voip_speaker_talking(const void* handle, uint8_t speaker_id);
float uzrs_voip_speaker_voice_level(const void* handle, uint8_t speaker_id);

// Preenche sample_count amostras estéreo intercalado (L, R, L, R...).
void uzrs_voip_mix_stereo(const void* handle, int16_t* out, uint32_t sample_count);

#ifdef __cplusplus
}
#endif
