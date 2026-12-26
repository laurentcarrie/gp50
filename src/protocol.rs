//! Trames SysEx de la GP-50 : `F0 <quartets de [crc, cmd, index, longueur, données]> F7`.
//! Protocole décrit par le projet drewmerc302/valeton-gp50 (MIT).

pub const BODY_LEN: usize = 511;
pub const NAME_LEN: usize = 16;
/// La trame réserve 16 octets, mais la pédale n'affiche que 10 caractères.
pub const NAME_MAX_CHARS: usize = 10;
pub const SLOTS: u8 = 100;

pub const SEL_NAMES: u8 = 0x40;
pub const SEL_BODY: u8 = 0x41;
pub const SEL_CURRENT: u8 = 0x43;

const CMD_READ: u8 = 0x01;
const CMD_WRITE_PATCH: u8 = 0x1D;
const CATEGORY: u8 = 0x12;
const BLOCK: usize = 19;

/// CRC-8, polynôme 0x07.
pub fn crc8(data: &[u8]) -> u8 {
    data.iter().fold(0, |mut c, &b| {
        c ^= b;
        for _ in 0..8 {
            c = if c & 0x80 != 0 {
                (c << 1) ^ 0x07
            } else {
                c << 1
            };
        }
        c
    })
}

fn packet(cmd: u8, index: u8, payload: &[u8]) -> Vec<u8> {
    let mut buf = vec![0, cmd, index, payload.len() as u8];
    buf.extend_from_slice(payload);
    buf[0] = crc8(&buf);
    let mut wire = vec![0xF0];
    wire.extend(buf.iter().flat_map(|b| [b >> 4, b & 0x0F]));
    wire.push(0xF7);
    wire
}

pub fn read_request(selector: u8) -> Vec<u8> {
    packet(CMD_READ, 0, &[CATEGORY, selector])
}

/// Paquets d'écriture d'un patch dans l'emplacement `slot`.
pub fn write_patch_packets(slot: u8, name: &[u8; NAME_LEN], body: &[u8; BODY_LEN]) -> Vec<Vec<u8>> {
    assert!(slot < SLOTS);
    let mut payload = vec![0x11, 0x4F, slot, 0, 0, 0];
    payload.extend_from_slice(name);
    payload.extend_from_slice(body);
    payload
        .chunks(BLOCK)
        .enumerate()
        .map(|(i, c)| packet(CMD_WRITE_PATCH, i as u8, c))
        .collect()
}

/// Un paquet reçu : (index, données), si la trame est bien formée.
pub fn parse_packet(wire: &[u8]) -> Option<(u8, Vec<u8>)> {
    let inner = wire.strip_prefix(&[0xF0])?.strip_suffix(&[0xF7])?;
    if inner.len() % 2 != 0 || inner.iter().any(|&n| n > 0x0F) {
        return None;
    }
    let buf: Vec<u8> = inner.chunks(2).map(|p| p[0] << 4 | p[1]).collect();
    if buf.len() < 4 || buf.len() - 4 != buf[3] as usize {
        return None;
    }
    Some((buf[2], buf[4..].to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_match_frames_accepted_by_the_pedal() {
        let hex = |v: Vec<u8>| v.iter().map(|b| format!("{b:02X}")).collect::<String>();
        assert_eq!(hex(read_request(SEL_BODY)), "F0000900010000000201020401F7");
        assert_eq!(
            hex(read_request(SEL_CURRENT)),
            "F0000700010000000201020403F7"
        );
        assert_eq!(hex(read_request(SEL_NAMES)), "F0000E00010000000201020400F7");
    }

    #[test]
    fn write_stream_layout() {
        let packets = write_patch_packets(99, &[b'A'; NAME_LEN], &[7; BODY_LEN]);
        assert_eq!(packets.len(), 29);
        let mut payload = Vec::new();
        for (i, p) in packets.iter().enumerate() {
            let (index, data) = parse_packet(p).unwrap();
            assert_eq!(index as usize, i);
            payload.extend(data);
        }
        assert_eq!(payload.len(), 533);
        assert_eq!(&payload[..7], &[0x11, 0x4F, 99, 0, 0, 0, b'A']);
    }
}
