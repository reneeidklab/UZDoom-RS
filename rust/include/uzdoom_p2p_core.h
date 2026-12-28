#pragma once

#include <cstdint>
#include <stdbool.h>

// Contrato C ABI de uzdoom-rs-p2p (netmode 2, -hostrust). Deve bater com rust/uzdoom-p2p/src/ffi.rs.
// Um handle por transporte, usado somente a partir da thread principal do engine.

#define UZRS_P2P_EVENT_CONNECTED 1u
#define UZRS_P2P_EVENT_DATA 2u
#define UZRS_P2P_EVENT_DISCONNECTED 3u

#define UZRS_P2P_STATE_IDLE 0
#define UZRS_P2P_STATE_CONNECTING 1
#define UZRS_P2P_STATE_CONNECTED 2
#define UZRS_P2P_STATE_DISCONNECTED 3

#ifdef __cplusplus
extern "C" {
#endif

// Abre o socket UDP em 0.0.0.0:port (0 = automática). Retorna NULL em caso de erro.
void* uzrs_p2p_create(uint16_t port);
void uzrs_p2p_destroy(void* handle);

// Inicia a conexão com um endereço "ip:porta". Retorna false se o endereço for inválido.
bool uzrs_p2p_connect(void* handle, const char* addr);

// Lê pacotes disponíveis e enfileira eventos. Chame uma vez por tic.
bool uzrs_p2p_poll(void* handle);

// Retira o próximo evento.
// Retorna o tamanho do payload (0 para eventos sem dados), -1 se não houver evento,
// ou -2 se cap for menor que o payload (o evento permanece na fila).
int32_t uzrs_p2p_next_event(void* handle, uint32_t* kind, uint8_t* out, uint32_t cap);

// Envia um payload confirmável (até 1200 bytes).
bool uzrs_p2p_send(void* handle, const uint8_t* data, uint32_t len);

// Um dos UZRS_P2P_STATE_*. Retorna -1 se handle for NULL.
int32_t uzrs_p2p_state(void* handle);

void uzrs_p2p_disconnect(void* handle);
void uzrs_p2p_set_auto_reconnect(void* handle, bool on);

// Escreve RTT e jitter em milissegundos.
bool uzrs_p2p_stats(void* handle, float* rtt_ms, float* jitter_ms);

#ifdef __cplusplus
}
#endif
