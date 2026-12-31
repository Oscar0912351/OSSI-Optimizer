//! Deterministic revision digest for a concrete plan selection.
//!
//! Covers the scan, catalogue version, plan kind, and every selected tweak and
//! change (target place, optional entry id, desired value, costs and reboot).

use crate::catalog::{Cost, OpValue, Reboot};

use super::{Plan, PlanKind};

const DOMAIN: &[u8] = b"ossi-plan-revision-v1";

pub(crate) fn compute(scan_id: &str, catalog_version: u32, plan: &Plan) -> String {
    let mut hasher = Sha256::new();
    hasher.bytes(DOMAIN);
    hasher.str(scan_id);
    hasher.u32(catalog_version);
    hasher.u8(match plan.kind {
        PlanKind::Optimized => 1,
        PlanKind::AllIn => 2,
        PlanKind::Extreme => 3,
    });

    let selected_items: Vec<_> = plan.items.iter().filter(|i| i.selected).collect();
    hasher.u64(selected_items.len() as u64);
    for item in selected_items {
        hasher.str(&item.tweak);
        hasher.u64(item.costs.len() as u64);
        for cost in &item.costs {
            hasher.u8(cost_tag(*cost));
        }
        hasher.u8(reboot_tag(item.reboot));

        let selected_changes: Vec<_> = item.changes.iter().filter(|c| c.selected).collect();
        hasher.u64(selected_changes.len() as u64);
        for change in selected_changes {
            match &change.id {
                Some(id) => {
                    hasher.u8(1);
                    hasher.str(id);
                }
                None => hasher.u8(0),
            }
            hasher.str(&change.target.place_key());
            hash_value(&mut hasher, &change.desired);
        }
    }

    hex(&hasher.finish())
}

fn cost_tag(cost: Cost) -> u8 {
    match cost {
        Cost::Power => 1,
        Cost::Feature => 2,
        Cost::Security => 3,
        Cost::Stability => 4,
        Cost::Irreversible => 5,
        Cost::Latency => 6,
    }
}

fn reboot_tag(reboot: Reboot) -> u8 {
    match reboot {
        Reboot::None => 0,
        Reboot::SignOut => 1,
        Reboot::Required => 2,
    }
}

fn hash_value(hasher: &mut Sha256, value: &OpValue) {
    match value {
        OpValue::Absent => hasher.u8(0),
        OpValue::Dword(n) => {
            hasher.u8(1);
            hasher.u32(*n);
        }
        OpValue::Qword(n) => {
            hasher.u8(2);
            hasher.u64(*n);
        }
        OpValue::String(s) => {
            hasher.u8(3);
            hasher.str(s);
        }
        OpValue::ExpandString(s) => {
            hasher.u8(4);
            hasher.str(s);
        }
        OpValue::MultiString(items) => {
            hasher.u8(5);
            hasher.u64(items.len() as u64);
            for item in items {
                hasher.str(item);
            }
        }
        OpValue::Binary(bytes) => {
            hasher.u8(6);
            hasher.bytes(bytes);
        }
        OpValue::Text(s) => {
            hasher.u8(7);
            hasher.str(s);
        }
        OpValue::Guid(s) => {
            hasher.u8(8);
            hasher.str(s);
        }
        OpValue::ChangedScheme(s) => {
            hasher.u8(9);
            hasher.str(s);
        }
        OpValue::Bool(b) => {
            hasher.u8(10);
            hasher.u8(u8::from(*b));
        }
        OpValue::Megahertz(mhz) => {
            hasher.u8(12);
            hasher.str(&mhz.to_string());
        }
        OpValue::Package(s) => {
            hasher.u8(11);
            hasher.str(s);
        }
    }
}

fn hex(bytes: &[u8; 32]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for &byte in bytes {
        out.push(DIGITS[(byte >> 4) as usize] as char);
        out.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    out
}

/// Minimal FIPS 180-4 SHA-256 with no external crate dependency.
struct Sha256 {
    state: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total_len: u64,
}

impl Sha256 {
    const H0: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    fn new() -> Self {
        Self {
            state: Self::H0,
            buf: [0; 64],
            buf_len: 0,
            total_len: 0,
        }
    }

    fn u8(&mut self, value: u8) {
        self.update(&[value]);
    }

    fn u32(&mut self, value: u32) {
        self.update(&value.to_le_bytes());
    }

    fn u64(&mut self, value: u64) {
        self.update(&value.to_le_bytes());
    }

    fn bytes(&mut self, data: &[u8]) {
        self.u64(data.len() as u64);
        self.update(data);
    }

    fn str(&mut self, text: &str) {
        self.bytes(text.as_bytes());
    }

    fn update(&mut self, mut data: &[u8]) {
        self.total_len = self.total_len.wrapping_add(data.len() as u64);
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let block = self.buf;
                self.compress(&block);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&data[..64]);
            self.compress(&block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    fn finish(mut self) -> [u8; 32] {
        let bit_len = self.total_len.wrapping_mul(8);
        self.update(&[0x80]);
        if self.buf_len > 56 {
            let zeros = [0u8; 64];
            let pad = 64 - self.buf_len;
            self.update(&zeros[..pad]);
        }
        let zeros = [0u8; 56];
        let pad = 56 - self.buf_len;
        self.update(&zeros[..pad]);
        self.update(&bit_len.to_be_bytes());

        let mut out = [0u8; 32];
        for (chunk, word) in out.as_chunks_mut::<4>().0.iter_mut().zip(self.state) {
            *chunk = word.to_be_bytes();
        }
        out
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for (slot, chunk) in w[..16].iter_mut().zip(block.as_chunks::<4>().0) {
            *slot = u32::from_be_bytes(*chunk);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for (&k, &word) in Self::K.iter().zip(&w) {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(k)
                .wrapping_add(word);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
        self.state[4] = self.state[4].wrapping_add(e);
        self.state[5] = self.state[5].wrapping_add(f);
        self.state[6] = self.state[6].wrapping_add(g);
        self.state[7] = self.state[7].wrapping_add(h);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sha256_hex(input: &[u8]) -> String {
        let mut h = Sha256::new();
        h.update(input);
        hex(&h.finish())
    }

    #[test]
    fn sha256_matches_standard_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            sha256_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }
}
