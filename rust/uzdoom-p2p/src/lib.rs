//! uzdoom-rs-p2p: transporte do netmode "Rust P2P" do UZDoom-RS.
//!
//! Esta primeira camada define o que todo pacote carrega:
//! - cabeçalho fixo de 12 bytes (versão, tipo, flags, sequência, ACK e bitfield);
//! - janela de recebimento de 32 posições, que informa ao par quais pacotes
//!   chegaram (base para retransmissão seletiva e detecção de perda);
//! - comparação de sequências de 16 bits com aritmética modular.
//!
//! Ainda não há sockets aqui: a camada de transporte (UDP, IPv4/IPv6,
//! hole punching) e a integração com o C++ virão em módulos próprios.
//!
//! Formato do cabeçalho (little-endian):
//!   [0]     versão (PROTOCOL_VERSION)
//!   [1]     tipo de pacote (PacketKind)
//!   [2]     flags (FLAG_*)
//!   [3]     reservado (0)
//!   [4..6]  sequência u16 deste pacote
//!   [6..8]  maior sequência recebida do par (ACK)
//!   [8..12] bitfield: bit i marca o recebimento de (ACK - 1 - i)

pub mod ffi;
pub mod transport;

pub const PROTOCOL_VERSION: u8 = 1;
pub const HEADER_LEN: usize = 12;

/// Tamanho máximo de payload para evitar fragmentação IP comum (MTU 1500 menos cabeçalhos).
pub const MAX_PAYLOAD: usize = 1200;

/// Payload comprimido (ver módulo de compressão, a ser adicionado).
pub const FLAG_COMPRESSED: u8 = 1 << 0;
/// ACK and ack_bits contain received-packet state when this bit is set.
pub const FLAG_ACK_VALID: u8 = 1 << 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum PacketKind {
    Hello = 1,
    HelloAck = 2,
    Data = 3,
    Ack = 4,
    Keepalive = 5,
    Disconnect = 6,
}

impl PacketKind {
    pub fn from_u8(v: u8) -> Option<Self> {
        Some(match v {
            1 => Self::Hello,
            2 => Self::HelloAck,
            3 => Self::Data,
            4 => Self::Ack,
            5 => Self::Keepalive,
            6 => Self::Disconnect,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub kind: PacketKind,
    pub flags: u8,
    pub seq: u16,
    pub ack: u16,
    pub ack_bits: u32,
}

/// Retorna true se `a` é posterior a `b` na aritmética modular de 16 bits.
pub fn seq_newer(a: u16, b: u16) -> bool {
    (a.wrapping_sub(b) as i16) > 0
}

impl Header {
    pub fn encode(&self, out: &mut [u8; HEADER_LEN]) {
        out[0] = PROTOCOL_VERSION;
        out[1] = self.kind as u8;
        out[2] = self.flags;
        out[3] = 0;
        out[4..6].copy_from_slice(&self.seq.to_le_bytes());
        out[6..8].copy_from_slice(&self.ack.to_le_bytes());
        out[8..12].copy_from_slice(&self.ack_bits.to_le_bytes());
    }

    /// Lê o cabeçalho e devolve também o payload que vem depois dele.
    pub fn decode(data: &[u8]) -> Option<(Header, &[u8])> {
        if data.len() < HEADER_LEN || data[0] != PROTOCOL_VERSION {
            return None;
        }
        let kind = PacketKind::from_u8(data[1])?;
        let header = Header {
            kind,
            flags: data[2],
            seq: u16::from_le_bytes([data[4], data[5]]),
            ack: u16::from_le_bytes([data[6], data[7]]),
            ack_bits: u32::from_le_bytes([data[8], data[9], data[10], data[11]]),
        };
        let payload = &data[HEADER_LEN..];
        if payload.len() > MAX_PAYLOAD {
            return None;
        }
        Some((header, payload))
    }
}

/// Registra quais sequências foram recebidas do par.
///
/// Mantém a maior sequência vista (`latest`) e um bitfield com as 32 anteriores.
/// Pacotes mais antigos que a janela são considerados já processados e descartados.
#[derive(Default, Debug)]
pub struct AckTracker {
    latest: u16,
    bits: u32,
    started: bool,
}

impl AckTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_started(&self) -> bool {
        self.started
    }

    /// Registra a chegada de `seq`. Retorna true se o pacote é novo e deve ser processado.
    pub fn on_receive(&mut self, seq: u16) -> bool {
        if !self.started {
            self.started = true;
            self.latest = seq;
            self.bits = 0;
            return true;
        }

        if seq_newer(seq, self.latest) {
            // Quantas posições o novo maior avançou (1..=32767).
            let shift = seq.wrapping_sub(self.latest) as u32;
            // O antigo `latest` passa a ocupar o bit (shift - 1), se ainda couber na janela.
            self.bits = if shift > 32 {
                0
            } else if shift == 32 {
                1u32 << 31
            } else {
                (self.bits << shift) | (1u32 << (shift - 1))
            };
            self.latest = seq;
            return true;
        }

        let diff = self.latest.wrapping_sub(seq) as u32;
        if diff == 0 || diff > 32 {
            return false;
        }
        let mask = 1u32 << (diff - 1);
        if self.bits & mask != 0 {
            return false;
        }
        self.bits |= mask;
        true
    }

    /// Valores a serem enviados no campo ACK e ack_bits do próximo cabeçalho.
    pub fn ack_fields(&self) -> (u16, u32) {
        (self.latest, self.bits)
    }

    /// Verdadeiro se `seq` já foi recebida (ou está antes da janela).
    pub fn has_received(&self, seq: u16) -> bool {
        if !self.started {
            return false;
        }
        if seq == self.latest {
            return true;
        }
        if seq_newer(seq, self.latest) {
            return false;
        }
        let diff = self.latest.wrapping_sub(seq) as u32;
        if diff > 32 {
            return true;
        }
        self.bits & (1u32 << (diff - 1)) != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_roundtrip() {
        let h = Header {
            kind: PacketKind::Data,
            flags: FLAG_COMPRESSED,
            seq: 65535,
            ack: 3,
            ack_bits: 0xDEAD_BEEF,
        };
        let mut buf = [0u8; HEADER_LEN + 4];
        let mut head = [0u8; HEADER_LEN];
        h.encode(&mut head);
        buf[..HEADER_LEN].copy_from_slice(&head);
        buf[HEADER_LEN..].copy_from_slice(&[1, 2, 3, 4]);

        let (decoded, payload) = Header::decode(&buf).expect("cabeçalho válido");
        assert_eq!(decoded, h);
        assert_eq!(payload, &[1, 2, 3, 4]);
    }

    #[test]
    fn rejects_wrong_version_and_short_packets() {
        let mut head = [0u8; HEADER_LEN];
        Header {
            kind: PacketKind::Ack,
            flags: 0,
            seq: 0,
            ack: 0,
            ack_bits: 0,
        }
        .encode(&mut head);
        head[0] = 99;
        assert!(Header::decode(&head).is_none());
        assert!(Header::decode(&head[..HEADER_LEN - 1]).is_none());
    }

    #[test]
    fn sequence_comparison_wraps() {
        assert!(seq_newer(1, 0));
        assert!(seq_newer(0, 65535));
        assert!(!seq_newer(65535, 0));
        assert!(!seq_newer(5, 5));
    }

    #[test]
    fn duplicate_is_rejected() {
        let mut t = AckTracker::new();
        assert!(t.on_receive(10));
        assert!(!t.on_receive(10));
    }

    #[test]
    fn out_of_order_within_window_is_accepted_once() {
        let mut t = AckTracker::new();
        assert!(t.on_receive(10));
        assert!(t.on_receive(13)); // pulou 11 e 12
        assert!(t.on_receive(11));
        assert!(t.on_receive(12));
        assert!(!t.on_receive(11));
        let (latest, bits) = t.ack_fields();
        assert_eq!(latest, 13);
        // Bits 0,1,2 = 12, 11, 10 recebidas.
        assert_eq!(bits & 0b111, 0b111);
    }

    #[test]
    fn packets_older_than_window_are_dropped() {
        let mut t = AckTracker::new();
        assert!(t.on_receive(0));
        assert!(t.on_receive(100));
        assert!(!t.on_receive(0));
        assert!(t.has_received(0));
    }

    #[test]
    fn wraparound_keeps_tracking() {
        let mut t = AckTracker::new();
        assert!(t.on_receive(65534));
        assert!(t.on_receive(65535));
        assert!(t.on_receive(0));
        assert!(t.on_receive(1));
        assert!(!t.on_receive(65535));
        let (latest, _) = t.ack_fields();
        assert_eq!(latest, 1);
    }
}

// Testes: cargo test -p uzdoom-rs-p2p
