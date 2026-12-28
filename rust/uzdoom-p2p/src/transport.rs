//! Transporte UDP do netmode "Rust P2P".
//!
//! Modelo: conexão direta entre dois pares, com endereço informado manualmente
//! (ex.: IP da rede virtual do Radmin VPN). Não há servidor de rendezvous.
//!
//! - Handshake Hello / HelloAck, retransmitido até ser confirmado.
//! - Qualquer um dos lados pode iniciar: quem recebe um Hello de um par livre
//!   adota esse par automaticamente (base para host migration futura).
//! - Confiabilidade: pacotes Data são retransmitidos até serem confirmados pelo
//!   bitfield de ACK do par; duplicatas são descartadas pelo AckTracker.
//! - Keepalive a cada KEEPALIVE_INTERVAL; timeout após TIMEOUT sem nada recebido.
//! - Reconexão automática opcional ao par anterior após timeout.
//! - RTT e jitter medidos a partir de pacotes confirmados (sem amostras de
//!   retransmissões, conforme o algoritmo de Karn).
//!
//! Esta camada não faz criptografia nem compressão; ambas vêm depois.

use std::collections::VecDeque;
use std::io::{self, ErrorKind};
use std::net::{SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

use crate::{AckTracker, Header, PacketKind, FLAG_ACK_VALID, HEADER_LEN, MAX_PAYLOAD};

const HELLO_INTERVAL: Duration = Duration::from_millis(250);
const KEEPALIVE_INTERVAL: Duration = Duration::from_millis(500);
const TIMEOUT: Duration = Duration::from_secs(10);
const RTO_MIN: Duration = Duration::from_millis(100);
const RTO_DEFAULT: Duration = Duration::from_millis(200);
const MAX_UNACKED: usize = 128;
const RECV_BUF_LEN: usize = HEADER_LEN + MAX_PAYLOAD + 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Idle,
    Connecting,
    Connected,
    Disconnected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisconnectReason {
    Remote,
    TimedOut,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    Connected(SocketAddr),
    Data(Vec<u8>),
    Disconnected(DisconnectReason),
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Stats {
    pub rtt_ms: f64,
    pub jitter_ms: f64,
}

struct Pending {
    seq: u16,
    payload: Vec<u8>,
    sent_at: Instant,
    retransmitted: bool,
}

/// Verdadeiro se `seq` já foi confirmada pelo par, dado o ACK e o bitfield recebidos.
fn is_acked(seq: u16, ack: u16, bits: u32) -> bool {
    if seq == ack {
        return true;
    }
    let d = ack.wrapping_sub(seq) as u32;
    if (1..=32).contains(&d) {
        bits & (1u32 << (d - 1)) != 0
    } else {
        false
    }
}

pub struct Transport {
    socket: UdpSocket,
    state: State,
    peer: Option<SocketAddr>,
    last_peer: Option<SocketAddr>,
    auto_reconnect: bool,
    ack: AckTracker,
    next_seq: u16,
    unacked: VecDeque<Pending>,
    last_recv: Instant,
    last_send: Instant,
    last_hello: Option<Instant>,
    /// Em segundos.
    rtt: Option<f64>,
    /// Em segundos.
    jitter: f64,
}

impl Transport {
    /// Cria o socket local em modo não bloqueante. Use `127.0.0.1:0` para testes
    /// ou `0.0.0.0:<porta>` para escutar em IPv4 em todas as interfaces.
    pub fn bind(local: SocketAddr) -> io::Result<Self> {
        let socket = UdpSocket::bind(local)?;
        socket.set_nonblocking(true)?;
        let now = Instant::now();
        Ok(Self {
            socket,
            state: State::Idle,
            peer: None,
            last_peer: None,
            auto_reconnect: false,
            ack: AckTracker::new(),
            next_seq: 0,
            unacked: VecDeque::new(),
            last_recv: now,
            last_send: now,
            last_hello: None,
            rtt: None,
            jitter: 0.0,
        })
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.socket.local_addr()
    }

    pub fn state(&self) -> State {
        self.state
    }

    pub fn peer(&self) -> Option<SocketAddr> {
        self.peer
    }

    pub fn stats(&self) -> Stats {
        Stats {
            rtt_ms: self.rtt.unwrap_or(0.0) * 1000.0,
            jitter_ms: self.jitter * 1000.0,
        }
    }

    /// Se ligado, após um timeout o transporte tenta reconectar ao último par.
    pub fn set_auto_reconnect(&mut self, on: bool) {
        self.auto_reconnect = on;
    }

    /// Inicia (ou reinicia) a conexão com `peer`. O Hello é reenviado em `poll`.
    pub fn connect(&mut self, peer: SocketAddr, now: Instant) {
        self.reset_session(now);
        self.peer = Some(peer);
        self.last_peer = Some(peer);
        self.state = State::Connecting;
        self.send_hello(now);
    }

    /// Enfileira um payload confirmável. Falha se não estiver conectado ou se a
    /// janela de envio estiver cheia (o chamador deve tentar de novo depois).
    pub fn send(&mut self, payload: &[u8], now: Instant) -> io::Result<()> {
        if self.state != State::Connected {
            return Err(io::Error::new(
                ErrorKind::NotConnected,
                "sessão P2P não está conectada",
            ));
        }
        if payload.len() > MAX_PAYLOAD {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                "payload maior que MAX_PAYLOAD",
            ));
        }
        if self.unacked.len() >= MAX_UNACKED {
            return Err(io::Error::new(
                ErrorKind::WouldBlock,
                "janela de envio cheia",
            ));
        }
        let peer = self
            .peer
            .ok_or_else(|| io::Error::new(ErrorKind::NotConnected, "sem par definido"))?;

        let seq = self.next_seq;
        self.next_seq = seq.wrapping_add(1);
        self.unacked.push_back(Pending {
            seq,
            payload: payload.to_vec(),
            sent_at: now,
            retransmitted: false,
        });
        self.send_packet(PacketKind::Data, seq, payload, peer, now);
        Ok(())
    }

    /// Encerra a sessão avisando o par. Não emite evento: quem chama já sabe.
    pub fn disconnect(&mut self, now: Instant) {
        if let Some(peer) = self.peer {
            for _ in 0..3 {
                self.send_packet(PacketKind::Disconnect, 0, &[], peer, now);
            }
        }
        self.enter_disconnected();
    }

    /// Lê todos os pacotes disponíveis, reenvia o que for preciso e devolve os eventos.
    /// Deve ser chamado regularmente (por exemplo, uma vez por tic).
    pub fn poll(&mut self, now: Instant) -> Vec<Event> {
        let mut events = Vec::new();
        let mut buf = [0u8; RECV_BUF_LEN];
        loop {
            match self.socket.recv_from(&mut buf) {
                Ok((n, from)) => self.handle_packet(&buf[..n], from, now, &mut events),
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                // No Windows, ICMP "porta inacessível" de envios anteriores aparece como
                // ConnectionReset na próxima leitura. Não é fatal: ignora e continua.
                Err(e) if e.kind() == ErrorKind::ConnectionReset => continue,
                Err(_) => break,
            }
        }
        self.tick(now, &mut events);
        events
    }

    // -----------------------------------------------------------------------

    fn reset_session(&mut self, now: Instant) {
        self.ack = AckTracker::new();
        self.next_seq = 0;
        self.unacked.clear();
        self.last_recv = now;
        self.last_send = now;
        self.last_hello = None;
        self.rtt = None;
        self.jitter = 0.0;
    }

    fn enter_disconnected(&mut self) {
        self.state = State::Disconnected;
        self.peer = None;
        self.unacked.clear();
        self.last_hello = None;
    }

    fn send_packet(&mut self, kind: PacketKind, seq: u16, payload: &[u8], to: SocketAddr, now: Instant) {
        let (ack, ack_bits) = self.ack.ack_fields();
        let header = Header {
            kind,
            flags: if self.ack.is_started() { FLAG_ACK_VALID } else { 0 },
            seq,
            ack,
            ack_bits,
        };
        let mut head = [0u8; HEADER_LEN];
        header.encode(&mut head);

        let mut pkt = Vec::with_capacity(HEADER_LEN + payload.len());
        pkt.extend_from_slice(&head);
        pkt.extend_from_slice(payload);
        // Erros de envio em UDP são transitórios; os timers de retransmissão cobrem a perda.
        let _ = self.socket.send_to(&pkt, to);
        self.last_send = now;
    }

    fn send_hello(&mut self, now: Instant) {
        if let Some(peer) = self.peer {
            self.send_packet(PacketKind::Hello, 0, &[], peer, now);
            self.last_hello = Some(now);
        }
    }

    fn handle_packet(&mut self, data: &[u8], from: SocketAddr, now: Instant, events: &mut Vec<Event>) {
        let Some((h, payload)) = Header::decode(data) else {
            return;
        };

        if self.peer.is_none() {
            // Sem par: só aceita um Hello, adotando quem chamou.
            if h.kind != PacketKind::Hello {
                return;
            }
            self.reset_session(now);
            self.peer = Some(from);
            self.last_peer = Some(from);
            self.state = State::Connecting;
        }
        if self.peer != Some(from) {
            return;
        }
        self.last_recv = now;

        match h.kind {
            PacketKind::Hello => {
                // Responde sempre: se o nosso HelloAck se perdeu, o par tenta de novo.
                if self.state != State::Connected {
                    self.state = State::Connected;
                    self.last_hello = None;
                    events.push(Event::Connected(from));
                }
                self.send_packet(PacketKind::HelloAck, 0, &[], from, now);
            }
            PacketKind::HelloAck => self.mark_connected(from, events),
            PacketKind::Disconnect => {
                self.enter_disconnected();
                events.push(Event::Disconnected(DisconnectReason::Remote));
            }
            PacketKind::Keepalive | PacketKind::Ack => {
                self.mark_connected(from, events);
                if h.flags & FLAG_ACK_VALID != 0 {
                    self.process_ack(h.ack, h.ack_bits, now);
                }
            }
            PacketKind::Data => {
                self.mark_connected(from, events);
                if self.ack.on_receive(h.seq) {
                    events.push(Event::Data(payload.to_vec()));
                }
                if h.flags & FLAG_ACK_VALID != 0 {
                    self.process_ack(h.ack, h.ack_bits, now);
                }
                self.send_packet(PacketKind::Ack, 0, &[], from, now);
            }
        }
    }

    /// Se recebemos tráfego do par antes do HelloAck, consideramos a sessão aberta.
    fn mark_connected(&mut self, from: SocketAddr, events: &mut Vec<Event>) {
        if self.state == State::Connecting {
            self.state = State::Connected;
            self.last_hello = None;
            events.push(Event::Connected(from));
        }
    }

    fn process_ack(&mut self, ack: u16, bits: u32, now: Instant) {
        let mut sample: Option<f64> = None;
        self.unacked.retain(|p| {
            let acked = is_acked(p.seq, ack, bits);
            if acked && !p.retransmitted {
                sample = Some(now.duration_since(p.sent_at).as_secs_f64());
            }
            !acked
        });
        if let Some(s) = sample {
            self.update_rtt(s);
        }
    }

    fn update_rtt(&mut self, sample: f64) {
        match self.rtt {
            None => {
                self.rtt = Some(sample);
                self.jitter = sample / 2.0;
            }
            Some(r) => {
                // Mesmos ganhos do TCP (RFC 6298): 1/8 para RTT, 1/4 para variação.
                self.jitter = self.jitter * 0.75 + (r - sample).abs() * 0.25;
                self.rtt = Some(r * 0.875 + sample * 0.125);
            }
        }
    }

    fn rto(&self) -> Duration {
        match self.rtt {
            None => RTO_DEFAULT,
            Some(r) => {
                let secs = r * 2.0 + 4.0 * self.jitter;
                Duration::from_secs_f64(secs.max(RTO_MIN.as_secs_f64()))
            }
        }
    }

    fn on_timeout(&mut self, now: Instant, events: &mut Vec<Event>) {
        self.enter_disconnected();
        events.push(Event::Disconnected(DisconnectReason::TimedOut));
        if self.auto_reconnect {
            if let Some(peer) = self.last_peer {
                self.connect(peer, now);
            }
        }
    }

    fn tick(&mut self, now: Instant, events: &mut Vec<Event>) {
        match self.state {
            State::Connecting => {
                if now.duration_since(self.last_recv) > TIMEOUT {
                    self.on_timeout(now, events);
                    return;
                }
                let due = self
                    .last_hello
                    .map_or(true, |t| now.duration_since(t) >= HELLO_INTERVAL);
                if due {
                    self.send_hello(now);
                }
            }
            State::Connected => {
                if now.duration_since(self.last_recv) > TIMEOUT {
                    self.on_timeout(now, events);
                    return;
                }
                let Some(peer) = self.peer else {
                    return;
                };
                if now.duration_since(self.last_send) >= KEEPALIVE_INTERVAL {
                    self.send_packet(PacketKind::Keepalive, 0, &[], peer, now);
                }

                let rto = self.rto();
                let mut resend: Vec<(u16, Vec<u8>)> = Vec::new();
                for p in self.unacked.iter_mut() {
                    if now.duration_since(p.sent_at) >= rto {
                        p.sent_at = now;
                        p.retransmitted = true;
                        resend.push((p.seq, p.payload.clone()));
                    }
                }
                for (seq, payload) in resend {
                    self.send_packet(PacketKind::Data, seq, &payload, peer, now);
                }
            }
            State::Idle | State::Disconnected => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;
    use std::thread::sleep;

    fn loopback() -> SocketAddr {
        SocketAddr::from((Ipv4Addr::LOCALHOST, 0))
    }

    #[test]
    fn ack_bitfield_maps_to_sequences() {
        // latest = 13, bit 2 = 10 recebido; bit 1 = 11 não recebido.
        assert!(is_acked(10, 13, 0b100));
        assert!(!is_acked(11, 13, 0b100));
        assert!(is_acked(13, 13, 0));
        assert!(!is_acked(14, 13, 0b100));
    }

    #[test]
    fn ack_without_valid_flag_does_not_confirm_sequence_zero() {
        let mut transport = Transport::bind(loopback()).unwrap();
        let peer = SocketAddr::from((Ipv4Addr::LOCALHOST, 12345));
        let now = Instant::now();
        transport.peer = Some(peer);
        transport.state = State::Connected;
        transport.unacked.push_back(Pending {
            seq: 0,
            payload: b"first packet".to_vec(),
            sent_at: now,
            retransmitted: false,
        });

        let mut packet = [0u8; HEADER_LEN];
        Header {
            kind: PacketKind::Ack,
            flags: 0,
            seq: 0,
            ack: 0,
            ack_bits: 0,
        }
        .encode(&mut packet);
        transport.handle_packet(&packet, peer, now, &mut Vec::new());
        assert_eq!(transport.unacked.len(), 1);

        Header {
            kind: PacketKind::Ack,
            flags: FLAG_ACK_VALID,
            seq: 0,
            ack: 0,
            ack_bits: 0,
        }
        .encode(&mut packet);
        transport.handle_packet(&packet, peer, now, &mut Vec::new());
        assert!(transport.unacked.is_empty());
    }

    #[test]
    fn send_before_connect_fails() {
        let mut a = Transport::bind(loopback()).unwrap();
        assert!(a.send(b"x", Instant::now()).is_err());
    }

    #[test]
    fn handshake_and_reliable_data_over_loopback() {
        let mut a = Transport::bind(loopback()).unwrap();
        let mut b = Transport::bind(loopback()).unwrap();
        let b_addr = b.local_addr().unwrap();

        let mut now = Instant::now();
        a.connect(b_addr, now);

        let mut a_events = Vec::new();
        let mut b_events = Vec::new();
        for _ in 0..400 {
            now = Instant::now();
            a_events.extend(a.poll(now));
            b_events.extend(b.poll(now));
            if a.state() == State::Connected && b.state() == State::Connected {
                break;
            }
            sleep(Duration::from_millis(5));
        }
        assert_eq!(a.state(), State::Connected);
        assert_eq!(b.state(), State::Connected);
        assert!(a_events.iter().any(|e| matches!(e, Event::Connected(_))));
        assert!(b_events.iter().any(|e| matches!(e, Event::Connected(_))));

        a.send(b"ola", now).unwrap();
        for _ in 0..400 {
            now = Instant::now();
            a_events.extend(a.poll(now));
            b_events.extend(b.poll(now));
            if b_events.iter().any(|e| matches!(e, Event::Data(d) if d.as_slice() == &b"ola"[..])) {
                break;
            }
            sleep(Duration::from_millis(5));
        }
        assert!(b_events.iter().any(|e| matches!(e, Event::Data(d) if d.as_slice() == &b"ola"[..])));

        // Depois do ACK do par, o pacote sai da fila de retransmissão.
        for _ in 0..100 {
            now = Instant::now();
            a_events.extend(a.poll(now));
            b_events.extend(b.poll(now));
            if a.unacked.is_empty() {
                break;
            }
            sleep(Duration::from_millis(5));
        }
        assert!(a.unacked.is_empty());
    }
}

// Testes: cargo test -p uzdoom-rs-p2p
