//! Ponte C ABI do transporte Rust P2P. Contrato em rust/include/uzdoom_p2p_core.h.
//!
//! Convenções:
//! - Um handle opaco (`void*`) por transporte. Use a partir de uma única thread (a thread principal do engine).
//! - Eventos são enfileirados em `uzrs_p2p_poll` e retirados um a um com `uzrs_p2p_next_event`.
//! - Endereços são strings "ip:porta" (IPv4 nesta fase).

use std::collections::VecDeque;
use std::ffi::{c_char, c_void, CStr};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, ToSocketAddrs};
use std::time::Instant;

use crate::transport::{Event, State, Transport};

pub const UZRS_P2P_EVENT_CONNECTED: u32 = 1;
pub const UZRS_P2P_EVENT_DATA: u32 = 2;
pub const UZRS_P2P_EVENT_DISCONNECTED: u32 = 3;

pub const UZRS_P2P_STATE_IDLE: i32 = 0;
pub const UZRS_P2P_STATE_CONNECTING: i32 = 1;
pub const UZRS_P2P_STATE_CONNECTED: i32 = 2;
pub const UZRS_P2P_STATE_DISCONNECTED: i32 = 3;

struct Handle {
    transport: Transport,
    events: VecDeque<Event>,
}

fn handle_mut<'a>(p: *mut c_void) -> Option<&'a mut Handle> {
    if p.is_null() {
        None
    } else {
        // SAFETY: `p` foi criado por uzrs_p2p_create e ainda não foi destruído.
        Some(unsafe { &mut *(p as *mut Handle) })
    }
}

/// Cria o socket UDP em 0.0.0.0:`port` (use 0 para porta automática).
/// Retorna null em caso de erro.
#[no_mangle]
pub extern "C" fn uzrs_p2p_create(port: u16) -> *mut c_void {
    let local = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port));
    match Transport::bind(local) {
        Ok(transport) => Box::into_raw(Box::new(Handle {
            transport,
            events: VecDeque::new(),
        })) as *mut c_void,
        Err(_) => std::ptr::null_mut(),
    }
}

#[no_mangle]
pub extern "C" fn uzrs_p2p_destroy(p: *mut c_void) {
    if p.is_null() {
        return;
    }
    // SAFETY: ponteiro criado por Box::into_raw em uzrs_p2p_create.
    unsafe { drop(Box::from_raw(p as *mut Handle)) };
}

/// Inicia a conexão com "ip:porta". Retorna false se o endereço for inválido.
#[no_mangle]
pub extern "C" fn uzrs_p2p_connect(p: *mut c_void, addr: *const c_char) -> bool {
    let Some(h) = handle_mut(p) else {
        return false;
    };
    if addr.is_null() {
        return false;
    }
    // SAFETY: o chamador passa uma string C terminada em nulo.
    let Ok(text) = unsafe { CStr::from_ptr(addr) }.to_str() else {
        return false;
    };
    // Accept hostnames as well as numeric addresses. A bare hostname uses the
    // engine's default multiplayer port, matching -port's default value.
    let address = if text.rsplit_once(':').is_some() {
        text.to_owned()
    } else {
        format!("{text}:5029")
    };
    let Ok(mut peers) = address.to_socket_addrs() else {
        return false;
    };
    let Some(peer) = peers.find(SocketAddr::is_ipv4) else {
        return false;
    };
    h.transport.connect(peer, Instant::now());
    true
}

/// Lê os pacotes disponíveis e atualiza a fila de eventos. Chame uma vez por tic.
#[no_mangle]
pub extern "C" fn uzrs_p2p_poll(p: *mut c_void) -> bool {
    let Some(h) = handle_mut(p) else {
        return false;
    };
    let events = h.transport.poll(Instant::now());
    h.events.extend(events);
    true
}

/// Retira o próximo evento.
/// Retorna o tamanho do payload (0 para eventos sem dados), -1 se a fila estiver vazia,
/// ou -2 se `cap` for menor que o payload (o evento continua na fila).
/// `kind` recebe um dos UZRS_P2P_EVENT_*.
#[no_mangle]
pub extern "C" fn uzrs_p2p_next_event(
    p: *mut c_void,
    kind: *mut u32,
    out: *mut u8,
    cap: u32,
) -> i32 {
    let Some(h) = handle_mut(p) else {
        return -1;
    };
    if kind.is_null() {
        return -1;
    }

    let (code, len) = match h.events.front() {
        None => return -1,
        Some(Event::Connected(_)) => (UZRS_P2P_EVENT_CONNECTED, 0usize),
        Some(Event::Disconnected(_)) => (UZRS_P2P_EVENT_DISCONNECTED, 0usize),
        Some(Event::Data(d)) => {
            if d.len() > cap as usize {
                return -2;
            }
            if !d.is_empty() {
                if out.is_null() {
                    return -2;
                }
                // SAFETY: `out` tem pelo menos `cap` bytes, e `cap >= d.len()`.
                unsafe { std::ptr::copy_nonoverlapping(d.as_ptr(), out, d.len()) };
            }
            (UZRS_P2P_EVENT_DATA, d.len())
        }
    };

    // SAFETY: `kind` foi verificado como não nulo acima.
    unsafe { *kind = code };
    h.events.pop_front();
    len as i32
}

/// Envia um payload confirmável. Retorna false se não estiver conectado ou a janela estiver cheia.
#[no_mangle]
pub extern "C" fn uzrs_p2p_send(p: *mut c_void, data: *const u8, len: u32) -> bool {
    let Some(h) = handle_mut(p) else {
        return false;
    };
    let slice: &[u8] = if len == 0 {
        &[]
    } else {
        if data.is_null() {
            return false;
        }
        // SAFETY: o chamador garante `len` bytes válidos em `data`.
        unsafe { std::slice::from_raw_parts(data, len as usize) }
    };
    h.transport.send(slice, Instant::now()).is_ok()
}

/// Estado atual: UZRS_P2P_STATE_*. Retorna -1 se o handle for nulo.
#[no_mangle]
pub extern "C" fn uzrs_p2p_state(p: *mut c_void) -> i32 {
    let Some(h) = handle_mut(p) else {
        return -1;
    };
    match h.transport.state() {
        State::Idle => UZRS_P2P_STATE_IDLE,
        State::Connecting => UZRS_P2P_STATE_CONNECTING,
        State::Connected => UZRS_P2P_STATE_CONNECTED,
        State::Disconnected => UZRS_P2P_STATE_DISCONNECTED,
    }
}

#[no_mangle]
pub extern "C" fn uzrs_p2p_disconnect(p: *mut c_void) {
    if let Some(h) = handle_mut(p) {
        h.transport.disconnect(Instant::now());
    }
}

#[no_mangle]
pub extern "C" fn uzrs_p2p_set_auto_reconnect(p: *mut c_void, on: bool) {
    if let Some(h) = handle_mut(p) {
        h.transport.set_auto_reconnect(on);
    }
}

/// Escreve RTT e jitter em milissegundos. Retorna false se o handle ou os ponteiros forem nulos.
#[no_mangle]
pub extern "C" fn uzrs_p2p_stats(p: *mut c_void, rtt_ms: *mut f32, jitter_ms: *mut f32) -> bool {
    let Some(h) = handle_mut(p) else {
        return false;
    };
    if rtt_ms.is_null() || jitter_ms.is_null() {
        return false;
    }
    let s = h.transport.stats();
    // SAFETY: ponteiros verificados como não nulos.
    unsafe {
        *rtt_ms = s.rtt_ms as f32;
        *jitter_ms = s.jitter_ms as f32;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;

    #[test]
    fn create_connect_with_bad_address_and_destroy() {
        let p = uzrs_p2p_create(0);
        assert!(!p.is_null());
        assert_eq!(uzrs_p2p_state(p), UZRS_P2P_STATE_IDLE);

        let bad = CString::new("nao-e-um-endereco").unwrap();
        assert!(!uzrs_p2p_connect(p, bad.as_ptr()));
        assert!(!uzrs_p2p_connect(p, std::ptr::null()));

        let mut kind = 0u32;
        let mut buf = [0u8; 8];
        assert_eq!(
            uzrs_p2p_next_event(p, &mut kind, buf.as_mut_ptr(), buf.len() as u32),
            -1
        );

        uzrs_p2p_destroy(p);
    }

    #[test]
    fn null_handles_are_safe() {
        assert_eq!(uzrs_p2p_state(std::ptr::null_mut()), -1);
        assert!(!uzrs_p2p_send(std::ptr::null_mut(), std::ptr::null(), 0));
        uzrs_p2p_disconnect(std::ptr::null_mut());
        uzrs_p2p_destroy(std::ptr::null_mut());
    }
}
