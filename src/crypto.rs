//! Primitivas criptográficas implementadas desde cero en Rust puro (0 crates):
//! - SHA-512 (FIPS 180-4)
//! - AES-128 y AES-128-CTR con flujo continuo (FIPS 197)
//! - X25519 / Curve25519 Diffie-Hellman (RFC 7748)
//! - Ed25519 firmas digitales (RFC 8032)

// ============================================================================
// 1. SHA-512 (FIPS 180-4)
// ============================================================================

const SHA512_K: [u64; 80] = [
    0x428a2f98d728ae22, 0x7137449123ef65cd, 0xb5c0fbcfec4d3b2f, 0xe9b5dba58189dbbc,
    0x3956c25bf348b538, 0x59f111f1b605d019, 0x923f82a4af194f9b, 0xab1c5ed5da6d8118,
    0xd807aa98a3030242, 0x12835b0145706fbe, 0x243185be4ee4b28c, 0x550c7dc3d5ffb4e2,
    0x72be5d74f27b896f, 0x80deb1fe3b1696b1, 0x9bdc06a725c71235, 0xc19bf174cf692694,
    0xe49b69c19ef14ad2, 0xefbe4786384f25e3, 0x0fc19dc68b8cd5b5, 0x240ca1cc77ac9c65,
    0x2de92c6f592b0275, 0x4a7484aa6ea6e483, 0x5cb0a9dcbd41fbd4, 0x76f988da831153b5,
    0x983e5152ee66dfab, 0xa831c66d2db43210, 0xb00327c898fb213f, 0xbf597fc7beef0ee4,
    0xc6e00bf33da88fc2, 0xd5a79147930aa725, 0x06ca6351e003826f, 0x142929670a0e6e70,
    0x27b70a8546d22ffc, 0x2e1b21385c26c926, 0x4d2c6dfc5ac42aed, 0x53380d139d95b3df,
    0x650a73548baf63de, 0x766a0abb3c77b2a8, 0x81c2c92e47edaee6, 0x92722c851482353b,
    0xa2bfe8a14cf10364, 0xa81a664bbc423001, 0xc24b8b70d0f89791, 0xc76c51a30654be30,
    0xd192e819d6ef5218, 0xd69906245565a910, 0xf40e35855771202a, 0x106aa07032bbd1b8,
    0x19a4c116b8d2d0c8, 0x1e376c085141ab53, 0x2748774cdf8eeb99, 0x34b0bcb5e19b48a8,
    0x391c0cb3c5c95a63, 0x4ed8aa4ae3418acb, 0x5b9cca4f7763e373, 0x682e6ff3d6b2b8a3,
    0x748f82ee5defb2fc, 0x78a5636f43172f60, 0x84c87814a1f0ab72, 0x8cc702081a6439ec,
    0x90befffa23631e28, 0xa4506cebde82bde9, 0xbef9a3f7b2c67915, 0xc67178f2e372532b,
    0xca273eceea26619c, 0xd186b8c721c0c207, 0xeada7dd6cde0eb1e, 0xf57d4f7fee6ed178,
    0x06f067aa72176fba, 0x0a637dc5a2c898a6, 0x113f9804bef90dae, 0x1b710b35131c471b,
    0x28db77f523047d84, 0x32caab7b40c72493, 0x3c9ebe0a15c9bebc, 0x431d67c49c100d4c,
    0x4cc5d4becb3e42b6, 0x597f299cfc657e2a, 0x5fcb6fab3ad6faec, 0x6c44198c4a475817,
];

pub struct Sha512 {
    state: [u64; 8],
    buffer: [u8; 128],
    buf_len: usize,
    total_len: u128,
}

impl Sha512 {
    pub fn new() -> Self {
        Self {
            state: [
                0x6a09e667f3bcc908,
                0xbb67ae8584caa73b,
                0x3c6ef372fe94f82b,
                0xa54ff53a5f1d36f1,
                0x510e527fade682d1,
                0x9b05688c2b3e6c1f,
                0x1f83d9abfb41bd6b,
                0x5be0cd19137e2179,
            ],
            buffer: [0u8; 128],
            buf_len: 0,
            total_len: 0,
        }
    }

    pub fn update(&mut self, mut data: &[u8]) {
        self.total_len += data.len() as u128;

        if self.buf_len > 0 {
            let take = (128 - self.buf_len).min(data.len());
            self.buffer[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 128 {
                let block = self.buffer;
                self.compress(&block);
                self.buf_len = 0;
            }
        }

        while data.len() >= 128 {
            let mut block = [0u8; 128];
            block.copy_from_slice(&data[..128]);
            self.compress(&block);
            data = &data[128..];
        }

        if !data.is_empty() {
            self.buffer[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    pub fn finalize(mut self) -> [u8; 64] {
        let bit_len = self.total_len * 8;
        self.update(&[0x80]);

        if self.buf_len > 112 {
            let pad = 128 - self.buf_len;
            let zeros = [0u8; 128];
            self.update(&zeros[..pad]);
        }
        let pad = 112 - self.buf_len;
        let zeros = [0u8; 112];
        self.update(&zeros[..pad]);
        self.update(&bit_len.to_be_bytes());

        let mut out = [0u8; 64];
        for (i, &w) in self.state.iter().enumerate() {
            out[i * 8..(i + 1) * 8].copy_from_slice(&w.to_be_bytes());
        }
        out
    }

    fn compress(&mut self, block: &[u8; 128]) {
        let mut w = [0u64; 80];
        for i in 0..16 {
            w[i] = u64::from_be_bytes([
                block[i * 8],
                block[i * 8 + 1],
                block[i * 8 + 2],
                block[i * 8 + 3],
                block[i * 8 + 4],
                block[i * 8 + 5],
                block[i * 8 + 6],
                block[i * 8 + 7],
            ]);
        }
        for i in 16..80 {
            let s0 = w[i - 15].rotate_right(1) ^ w[i - 15].rotate_right(8) ^ (w[i - 15] >> 7);
            let s1 = w[i - 2].rotate_right(19) ^ w[i - 2].rotate_right(61) ^ (w[i - 2] >> 6);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for i in 0..80 {
            let s1 = e.rotate_right(14) ^ e.rotate_right(18) ^ e.rotate_right(41);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA512_K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(28) ^ a.rotate_right(34) ^ a.rotate_right(39);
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

pub fn sha512(parts: &[&[u8]]) -> [u8; 64] {
    let mut h = Sha512::new();
    for p in parts {
        h.update(p);
    }
    h.finalize()
}

// ============================================================================
// 2. AES-128 y AES-128-CTR (FIPS 197)
// ============================================================================

const AES_SBOX: [u8; 256] = [
    0x63, 0x7c, 0x77, 0x7b, 0xf2, 0x6b, 0x6f, 0xc5, 0x30, 0x01, 0x67, 0x2b, 0xfe, 0xd7, 0xab, 0x76,
    0xca, 0x82, 0xc9, 0x7d, 0xfa, 0x59, 0x47, 0xf0, 0xad, 0xd4, 0xa2, 0xaf, 0x9c, 0xa4, 0x72, 0xc0,
    0xb7, 0xfd, 0x93, 0x26, 0x36, 0x3f, 0xf7, 0xcc, 0x34, 0xa5, 0xe5, 0xf1, 0x71, 0xd8, 0x31, 0x15,
    0x04, 0xc7, 0x23, 0xc3, 0x18, 0x96, 0x05, 0x9a, 0x07, 0x12, 0x80, 0xe2, 0xeb, 0x27, 0xb2, 0x75,
    0x09, 0x83, 0x2c, 0x1a, 0x1b, 0x6e, 0x5a, 0xa0, 0x52, 0x3b, 0xd6, 0xb3, 0x29, 0xe3, 0x2f, 0x84,
    0x53, 0xd1, 0x00, 0xed, 0x20, 0xfc, 0xb1, 0x5b, 0x6a, 0xcb, 0xbe, 0x39, 0x4a, 0x4c, 0x58, 0xcf,
    0xd0, 0xef, 0xaa, 0xfb, 0x43, 0x4d, 0x33, 0x85, 0x45, 0xf9, 0x02, 0x7f, 0x50, 0x3c, 0x9f, 0xa8,
    0x51, 0xa3, 0x40, 0x8f, 0x92, 0x9d, 0x38, 0xf5, 0xbc, 0xb6, 0xda, 0x21, 0x10, 0xff, 0xf3, 0xd2,
    0xcd, 0x0c, 0x13, 0xec, 0x5f, 0x97, 0x44, 0x17, 0xc4, 0xa7, 0x7e, 0x3d, 0x64, 0x5d, 0x19, 0x73,
    0x60, 0x81, 0x4f, 0xdc, 0x22, 0x2a, 0x90, 0x88, 0x46, 0xee, 0xb8, 0x14, 0xde, 0x5e, 0x0b, 0xdb,
    0xe0, 0x32, 0x3a, 0x0a, 0x49, 0x06, 0x24, 0x5c, 0xc2, 0xd3, 0xac, 0x62, 0x91, 0x95, 0xe4, 0x79,
    0xe7, 0xc8, 0x37, 0x6d, 0x8d, 0xd5, 0x4e, 0xa9, 0x6c, 0x56, 0xf4, 0xea, 0x65, 0x7a, 0xae, 0x08,
    0xba, 0x78, 0x25, 0x2e, 0x1c, 0xa6, 0xb4, 0xc6, 0xe8, 0xdd, 0x74, 0x1f, 0x4b, 0xbd, 0x8b, 0x8a,
    0x70, 0x3e, 0xb5, 0x66, 0x48, 0x03, 0xf6, 0x0e, 0x61, 0x35, 0x57, 0xb9, 0x86, 0xc1, 0x1d, 0x9e,
    0xe1, 0xf8, 0x98, 0x11, 0x69, 0xd9, 0x8e, 0x94, 0x9b, 0x1e, 0x87, 0xe9, 0xce, 0x55, 0x28, 0xdf,
    0x8c, 0xa1, 0x89, 0x0d, 0xbf, 0xe6, 0x42, 0x68, 0x41, 0x99, 0x2d, 0x0f, 0xb0, 0x54, 0xbb, 0x16,
];

const AES_INV_SBOX: [u8; 256] = [
    0x52, 0x09, 0x6a, 0xd5, 0x30, 0x36, 0xa5, 0x38, 0xbf, 0x40, 0xa3, 0x9e, 0x81, 0xf3, 0xd7, 0xfb,
    0x7c, 0xe3, 0x39, 0x82, 0x9b, 0x2f, 0xff, 0x87, 0x34, 0x8e, 0x43, 0x44, 0xc4, 0xde, 0xe9, 0xcb,
    0x54, 0x7b, 0x94, 0x32, 0xa6, 0xc2, 0x23, 0x3d, 0xee, 0x4c, 0x95, 0x0b, 0x42, 0xfa, 0xc3, 0x4e,
    0x08, 0x2e, 0xa1, 0x66, 0x28, 0xd9, 0x24, 0xb2, 0x76, 0x5b, 0xa2, 0x49, 0x6d, 0x8b, 0xd1, 0x25,
    0x72, 0xf8, 0xf6, 0x64, 0x86, 0x68, 0x98, 0x16, 0xd4, 0xa4, 0x5c, 0xcc, 0x5d, 0x65, 0xb6, 0x92,
    0x6c, 0x70, 0x48, 0x50, 0xfd, 0xed, 0xb9, 0xda, 0x5e, 0x15, 0x46, 0x57, 0xa7, 0x8d, 0x9d, 0x84,
    0x90, 0xd8, 0xab, 0x00, 0x8c, 0xbc, 0xd3, 0x0a, 0xf7, 0xe4, 0x58, 0x05, 0xb8, 0xb3, 0x45, 0x06,
    0xd0, 0x2c, 0x1e, 0x8f, 0xca, 0x3f, 0x0f, 0x02, 0xc1, 0xaf, 0xbd, 0x03, 0x01, 0x13, 0x8a, 0x6b,
    0x3a, 0x91, 0x11, 0x41, 0x4f, 0x67, 0xdc, 0xea, 0x97, 0xf2, 0xcf, 0xce, 0xf0, 0xb4, 0xe6, 0x73,
    0x96, 0xac, 0x74, 0x22, 0xe7, 0xad, 0x35, 0x85, 0xe2, 0xf9, 0x37, 0xe8, 0x1c, 0x75, 0xdf, 0x6e,
    0x47, 0xf1, 0x1a, 0x71, 0x1d, 0x29, 0xc5, 0x89, 0x6f, 0xb7, 0x62, 0x0e, 0xaa, 0x18, 0xbe, 0x1b,
    0xfc, 0x56, 0x3e, 0x4b, 0xc6, 0xd2, 0x79, 0x20, 0x9a, 0xdb, 0xc0, 0xfe, 0x78, 0xcd, 0x5a, 0xf4,
    0x1f, 0xdd, 0xa8, 0x33, 0x88, 0x07, 0xc7, 0x31, 0xb1, 0x12, 0x10, 0x59, 0x27, 0x80, 0xec, 0x5f,
    0x60, 0x51, 0x7f, 0xa9, 0x19, 0xb5, 0x4a, 0x0d, 0x2d, 0xe5, 0x7a, 0x9f, 0x93, 0xc9, 0x9c, 0xef,
    0xa0, 0xe0, 0x3b, 0x4d, 0xae, 0x2a, 0xf5, 0xb0, 0xc8, 0xeb, 0xbb, 0x3c, 0x83, 0x53, 0x99, 0x61,
    0x17, 0x2b, 0x04, 0x7e, 0xba, 0x77, 0xd6, 0x26, 0xe1, 0x69, 0x14, 0x63, 0x55, 0x21, 0x0c, 0x7d,
];

const AES_RCON: [u8; 10] = [0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80, 0x1b, 0x36];

#[inline]
fn xtime(a: u8) -> u8 {
    (a << 1) ^ (((a >> 7) & 1) * 0x1b)
}

#[inline]
fn gf_mul(mut a: u8, mut b: u8) -> u8 {
    let mut p = 0u8;
    for _ in 0..8 {
        if (b & 1) != 0 {
            p ^= a;
        }
        a = xtime(a);
        b >>= 1;
    }
    p
}

fn aes128_expand_key(key: &[u8; 16]) -> [[u8; 16]; 11] {
    let mut rk = [[0u8; 16]; 11];
    rk[0] = *key;
    for r in 1..=10 {
        let prev = rk[r - 1];
        let mut tmp = [
            AES_SBOX[prev[13] as usize] ^ AES_RCON[r - 1],
            AES_SBOX[prev[14] as usize],
            AES_SBOX[prev[15] as usize],
            AES_SBOX[prev[12] as usize],
        ];
        for c in 0..4 {
            for b in 0..4 {
                tmp[b] ^= prev[c * 4 + b];
                rk[r][c * 4 + b] = tmp[b];
            }
        }
    }
    rk
}

#[derive(Clone)]
pub struct Aes128Ctr {
    round_keys: [[u8; 16]; 11],
    counter: [u8; 16],
    keystream: [u8; 16],
    pos: usize,
}

impl Aes128Ctr {
    pub fn new(key: &[u8; 16], iv: &[u8; 16]) -> Self {
        Self {
            round_keys: aes128_expand_key(key),
            counter: *iv,
            keystream: [0u8; 16],
            pos: 16,
        }
    }

    fn encrypt_block(&self, input: &[u8; 16]) -> [u8; 16] {
        let mut s = *input;
        for i in 0..16 {
            s[i] ^= self.round_keys[0][i];
        }

        for r in 1..=10 {
            // SubBytes
            for b in &mut s {
                *b = AES_SBOX[*b as usize];
            }
            // ShiftRows (column-major)
            let t = s;
            s[1] = t[5];
            s[5] = t[9];
            s[9] = t[13];
            s[13] = t[1];

            s[2] = t[10];
            s[6] = t[14];
            s[10] = t[2];
            s[14] = t[6];

            s[3] = t[15];
            s[7] = t[3];
            s[11] = t[7];
            s[15] = t[11];

            // MixColumns (except final round)
            if r < 10 {
                for c in 0..4 {
                    let i = c * 4;
                    let a0 = s[i];
                    let a1 = s[i + 1];
                    let a2 = s[i + 2];
                    let a3 = s[i + 3];
                    let xor_all = a0 ^ a1 ^ a2 ^ a3;
                    s[i] = a0 ^ xor_all ^ xtime(a0 ^ a1);
                    s[i + 1] = a1 ^ xor_all ^ xtime(a1 ^ a2);
                    s[i + 2] = a2 ^ xor_all ^ xtime(a2 ^ a3);
                    s[i + 3] = a3 ^ xor_all ^ xtime(a3 ^ a0);
                }
            }

            // AddRoundKey
            for i in 0..16 {
                s[i] ^= self.round_keys[r][i];
            }
        }

        s
    }

    fn increment_counter(&mut self) {
        for i in (0..16).rev() {
            self.counter[i] = self.counter[i].wrapping_add(1);
            if self.counter[i] != 0 {
                break;
            }
        }
    }

    /// Aplica XOR del keystream CTR sobre `data` (cifra o descifra in-place).
    pub fn apply_keystream(&mut self, data: &mut [u8]) {
        for byte in data.iter_mut() {
            if self.pos >= 16 {
                self.keystream = self.encrypt_block(&self.counter);
                self.increment_counter();
                self.pos = 0;
            }
            *byte ^= self.keystream[self.pos];
            self.pos += 1;
        }
    }
}

/// Descifrador AES-128-CBC (utilizado para paquetes RTP de audio AirPlay RAOP).
#[derive(Clone)]
pub struct Aes128Cbc {
    round_keys: [[u8; 16]; 11],
    iv: [u8; 16],
}

impl Aes128Cbc {
    pub fn new(key: &[u8; 16], iv: &[u8; 16]) -> Self {
        Self {
            round_keys: aes128_expand_key(key),
            iv: *iv,
        }
    }

    fn decrypt_block(&self, input: &[u8; 16]) -> [u8; 16] {
        let mut s = *input;
        for i in 0..16 {
            s[i] ^= self.round_keys[10][i];
        }

        for r in (0..10).rev() {
            // InvShiftRows
            let t = s;
            s[1] = t[13];
            s[5] = t[1];
            s[9] = t[5];
            s[13] = t[9];

            s[2] = t[10];
            s[6] = t[14];
            s[10] = t[2];
            s[14] = t[6];

            s[3] = t[7];
            s[7] = t[11];
            s[11] = t[15];
            s[15] = t[3];

            // InvSubBytes
            for b in &mut s {
                *b = AES_INV_SBOX[*b as usize];
            }

            // AddRoundKey
            for i in 0..16 {
                s[i] ^= self.round_keys[r][i];
            }

            // InvMixColumns (except round 0)
            if r > 0 {
                for c in 0..4 {
                    let i = c * 4;
                    let a0 = s[i];
                    let a1 = s[i + 1];
                    let a2 = s[i + 2];
                    let a3 = s[i + 3];
                    s[i] = gf_mul(a0, 0x0e) ^ gf_mul(a1, 0x0b) ^ gf_mul(a2, 0x0d) ^ gf_mul(a3, 0x09);
                    s[i + 1] = gf_mul(a0, 0x09) ^ gf_mul(a1, 0x0e) ^ gf_mul(a2, 0x0b) ^ gf_mul(a3, 0x0d);
                    s[i + 2] = gf_mul(a0, 0x0d) ^ gf_mul(a1, 0x09) ^ gf_mul(a2, 0x0e) ^ gf_mul(a3, 0x0b);
                    s[i + 3] = gf_mul(a0, 0x0b) ^ gf_mul(a1, 0x0d) ^ gf_mul(a2, 0x09) ^ gf_mul(a3, 0x0e);
                }
            }
        }
        s
    }

    /// Descifra in-place todos los bloques completos de 16 bytes (reiniciando el IV por paquete
    /// y dejando sin modificar el remanente < 16 bytes, según la especificación RAOP de AirPlay).
    pub fn decrypt_raop_packet(&self, payload: &mut [u8]) {
        let full_len = (payload.len() / 16) * 16;
        let mut prev = self.iv;
        for chunk in payload[..full_len].chunks_exact_mut(16) {
            let mut ct = [0u8; 16];
            ct.copy_from_slice(chunk);
            let mut pt = self.decrypt_block(&ct);
            for i in 0..16 {
                pt[i] ^= prev[i];
            }
            chunk.copy_from_slice(&pt);
            prev = ct;
        }
    }
}

// ============================================================================
// 3. Aritmética de campo GF(2^255 - 19) para X25519 y Ed25519
// ============================================================================

#[derive(Clone, Copy, PartialEq, Eq)]
struct Fe([i64; 16]);

impl Fe {
    const ZERO: Fe = Fe([0; 16]);
    const ONE: Fe = Fe([1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);

    fn from_bytes(s: &[u8; 32]) -> Fe {
        let mut o = [0i64; 16];
        for i in 0..16 {
            o[i] = (s[2 * i] as i64) + ((s[2 * i + 1] as i64) << 8);
        }
        o[15] &= 0x7fff;
        Fe(o)
    }

    fn to_bytes(self) -> [u8; 32] {
        let mut t = self.0;
        car25519(&mut t);
        car25519(&mut t);
        car25519(&mut t);

        let mut m = [0i64; 16];
        for _ in 0..2 {
            m[0] = t[0] - 0xffed;
            for i in 1..15 {
                m[i] = t[i] - 0xffff - ((m[i - 1] >> 16) & 1);
                m[i - 1] &= 0xffff;
            }
            m[15] = t[15] - 0x7fff - ((m[14] >> 16) & 1);
            let b = ((m[15] >> 16) & 1) as i64;
            m[14] &= 0xffff;
            sel25519(&mut t, &mut m, 1 - b);
        }

        let mut out = [0u8; 32];
        for i in 0..16 {
            out[2 * i] = (t[i] & 0xff) as u8;
            out[2 * i + 1] = ((t[i] >> 8) & 0xff) as u8;
        }
        out
    }

    fn add(self, rhs: Fe) -> Fe {
        let mut o = [0i64; 16];
        for i in 0..16 {
            o[i] = self.0[i] + rhs.0[i];
        }
        Fe(o)
    }

    fn sub(self, rhs: Fe) -> Fe {
        let mut o = [0i64; 16];
        for i in 0..16 {
            o[i] = self.0[i] - rhs.0[i];
        }
        Fe(o)
    }

    fn mul(self, rhs: Fe) -> Fe {
        let mut t = [0i64; 31];
        for i in 0..16 {
            for j in 0..16 {
                t[i + j] += self.0[i] * rhs.0[j];
            }
        }
        for i in 0..15 {
            t[i] += 38 * t[i + 16];
        }
        let mut o = [0i64; 16];
        o.copy_from_slice(&t[..16]);
        car25519(&mut o);
        car25519(&mut o);
        Fe(o)
    }

    fn sq(self) -> Fe {
        self.mul(self)
    }

    fn inv(self) -> Fe {
        let mut c = self;
        for a in (0..=253).rev() {
            c = c.sq();
            if a != 2 && a != 4 {
                c = c.mul(self);
            }
        }
        c
    }

    fn pow2523(self) -> Fe {
        let mut c = self;
        for a in (0..=250).rev() {
            c = c.sq();
            if a != 1 {
                c = c.mul(self);
            }
        }
        c
    }
}

fn car25519(o: &mut [i64; 16]) {
    for i in 0..16 {
        o[i] += 1 << 16;
        let c = o[i] >> 16;
        if i < 15 {
            o[i + 1] += c - 1;
        } else {
            o[0] += 38 * (c - 1);
        }
        o[i] -= c << 16;
    }
}

fn sel25519(p: &mut [i64; 16], q: &mut [i64; 16], b: i64) {
    let c = !(b - 1);
    for i in 0..16 {
        let t = c & (p[i] ^ q[i]);
        p[i] ^= t;
        q[i] ^= t;
    }
}

// ============================================================================
// 4. X25519 (RFC 7748)
// ============================================================================

const X25519_A24: Fe = Fe([
    0xdb41, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
]);

pub fn x25519(scalar: &[u8; 32], u_coord: &[u8; 32]) -> [u8; 32] {
    let mut z = *scalar;
    z[0] &= 248;
    z[31] &= 127;
    z[31] |= 64;

    let x = Fe::from_bytes(u_coord);
    let mut a = Fe::ONE;
    let mut b = x;
    let mut c = Fe::ZERO;
    let mut d = Fe::ONE;

    for i in (0..255).rev() {
        let r = ((z[i >> 3] >> (i & 7)) & 1) as i64;
        sel25519(&mut a.0, &mut b.0, r);
        sel25519(&mut c.0, &mut d.0, r);

        let e = a.add(c);
        a = a.sub(c);
        c = b.add(d);
        b = b.sub(d);
        d = e.sq();
        let f = a.sq();
        a = c.mul(a);
        c = b.mul(e);
        e_sub_and_update(&mut a, &mut b, &mut c, &mut d, f, x);

        sel25519(&mut a.0, &mut b.0, r);
        sel25519(&mut c.0, &mut d.0, r);
    }

    a.mul(c.inv()).to_bytes()
}

fn e_sub_and_update(a: &mut Fe, b: &mut Fe, c: &mut Fe, d: &mut Fe, f: Fe, x: Fe) {
    let e = a.add(*c);
    let a_new = a.sub(*c);
    *b = a_new.sq();
    let c_new = d.sub(f);
    let t = c_new.mul(X25519_A24);
    let t = t.add(*d);
    *c = c_new.mul(t);
    *a = d.mul(f);
    *d = b.mul(x);
    *b = e.sq();
}

pub fn x25519_base(scalar: &[u8; 32]) -> [u8; 32] {
    let mut base = [0u8; 32];
    base[0] = 9;
    x25519(scalar, &base)
}

// ============================================================================
// 5. Ed25519 (RFC 8032)
// ============================================================================

const ED_D: Fe = Fe([
    0x78a3, 0x1359, 0x4dca, 0x75eb, 0xd8ab, 0x4141, 0x0a4d, 0x0070, 0xe898, 0x7779, 0x4079, 0x8cc7,
    0xfe73, 0x2b6f, 0x6cee, 0x5203,
]);
const ED_D2: Fe = Fe([
    0xf159, 0x26b2, 0x9b94, 0xebd6, 0xb156, 0x8283, 0x149a, 0x00e0, 0xd130, 0xeef3, 0x80f2, 0x198e,
    0xfce7, 0x56df, 0xd9dc, 0x2406,
]);
const ED_X: Fe = Fe([
    0xd51a, 0x8f25, 0x2d60, 0xc956, 0xa7b2, 0x9525, 0xc760, 0x692c, 0xdc5c, 0xfdd6, 0xe231, 0xc0a4,
    0x53fe, 0xcd6e, 0x36d3, 0x2169,
]);
const ED_Y: Fe = Fe([
    0x6658, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666, 0x6666,
    0x6666, 0x6666, 0x6666, 0x6666,
]);
const ED_I: Fe = Fe([
    0xa0b0, 0x4a0e, 0x1b27, 0xc4ee, 0xe478, 0xad2f, 0x1806, 0x2f43, 0xd7a7, 0x3dfb, 0x0099, 0x2b4d,
    0xdf0b, 0x4fc1, 0x2480, 0x2b83,
]);

const ED_L: [u64; 32] = [
    0xed, 0xd3, 0xf5, 0x5c, 0x1a, 0x63, 0x12, 0x58, 0xd6, 0x9c, 0xf7, 0xa2, 0xde, 0xf9, 0xde, 0x14,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10,
];

#[derive(Clone, Copy)]
struct Point([Fe; 4]); // (X, Y, Z, T)

impl Point {
    fn identity() -> Self {
        Point([Fe::ZERO, Fe::ONE, Fe::ONE, Fe::ZERO])
    }

    fn base() -> Self {
        Point([ED_X, ED_Y, Fe::ONE, ED_X.mul(ED_Y)])
    }

    fn add(self, q: Point) -> Point {
        let a = (self.0[1].sub(self.0[0])).mul(q.0[1].sub(q.0[0]));
        let b = (self.0[1].add(self.0[0])).mul(q.0[1].add(q.0[0]));
        let c = self.0[3].mul(q.0[3]).mul(ED_D2);
        let d = self.0[2].mul(q.0[2]);
        let d = d.add(d);
        let e = b.sub(a);
        let f = d.sub(c);
        let g = d.add(c);
        let h = b.add(a);
        Point([e.mul(f), h.mul(g), g.mul(f), e.mul(h)])
    }

    fn cswap(&mut self, other: &mut Point, b: i64) {
        for i in 0..4 {
            sel25519(&mut self.0[i].0, &mut other.0[i].0, b);
        }
    }

    fn scalar_mul(self, s: &[u8; 32]) -> Point {
        let mut p = Point::identity();
        let mut q = self;
        for i in (0..256).rev() {
            let bit = ((s[i >> 3] >> (i & 7)) & 1) as i64;
            p.cswap(&mut q, bit);
            q = q.add(p);
            p = p.add(p);
            p.cswap(&mut q, bit);
        }
        p
    }

    fn pack(self) -> [u8; 32] {
        let zi = self.0[2].inv();
        let tx = self.0[0].mul(zi);
        let ty = self.0[1].mul(zi);
        let mut r = ty.to_bytes();
        r[31] ^= (tx.to_bytes()[0] & 1) << 7;
        r
    }

    fn unpack(s: &[u8; 32]) -> Option<Point> {
        let y = Fe::from_bytes(s);
        let y2 = y.sq();
        let num = y2.sub(Fe::ONE);
        let den = y2.mul(ED_D).add(Fe::ONE);
        let den2 = den.sq();
        let den4 = den2.sq();
        let den6 = den4.mul(den2);
        let t = den6.mul(num).mul(den);
        let mut x = t.pow2523().mul(num).mul(den2).mul(den);

        let chk = x.sq().mul(den);
        if chk.to_bytes() != num.to_bytes() {
            x = x.mul(ED_I);
            let chk2 = x.sq().mul(den);
            if chk2.to_bytes() != num.to_bytes() {
                return None;
            }
        }
        if (x.to_bytes()[0] & 1) != ((s[31] >> 7) & 1) {
            x = Fe::ZERO.sub(x);
        }
        Some(Point([x, y, Fe::ONE, x.mul(y)]))
    }
}

fn mod_l(x: &mut [i64; 64]) -> [u8; 32] {
    for i in (32..64).rev() {
        let mut carry = 0i64;
        for j in (i - 32)..(i - 12) {
            x[j] += carry - 16 * x[i] * (ED_L[j - (i - 32)] as i64);
            carry = (x[j] + 128) >> 8;
            x[j] -= carry << 8;
        }
        x[i - 12] += carry;
        x[i] = 0;
    }

    let mut carry = 0i64;
    for j in 0..32 {
        x[j] += carry - (x[31] >> 4) * (ED_L[j] as i64);
        carry = x[j] >> 8;
        x[j] &= 255;
    }
    for j in 0..32 {
        x[j] -= carry * (ED_L[j] as i64);
    }

    let mut r = [0u8; 32];
    for i in 0..32 {
        x[i + 1] += x[i] >> 8;
        r[i] = (x[i] & 255) as u8;
    }
    r
}

fn reduce_mod_l(h: &[u8; 64]) -> [u8; 32] {
    let mut x = [0i64; 64];
    for i in 0..64 {
        x[i] = h[i] as i64;
    }
    mod_l(&mut x)
}

#[derive(Clone)]
pub struct Ed25519Keypair {
    pub seed: [u8; 32],
    pub public: [u8; 32],
}

impl Ed25519Keypair {
    pub fn from_seed(seed: [u8; 32]) -> Self {
        let mut d = sha512(&[&seed]);
        d[0] &= 248;
        d[31] &= 63;
        d[31] |= 64;
        let mut scalar = [0u8; 32];
        scalar.copy_from_slice(&d[..32]);
        let public = Point::base().scalar_mul(&scalar).pack();
        Self { seed, public }
    }

    pub fn sign(&self, message: &[u8]) -> [u8; 64] {
        let mut d = sha512(&[&self.seed]);
        d[0] &= 248;
        d[31] &= 63;
        d[31] |= 64;

        let r_hash = sha512(&[&d[32..64], message]);
        let r = reduce_mod_l(&r_hash);
        let r_enc = Point::base().scalar_mul(&r).pack();

        let h_hash = sha512(&[&r_enc, &self.public, message]);
        let h = reduce_mod_l(&h_hash);

        let mut x = [0i64; 64];
        for i in 0..32 {
            x[i] = r[i] as i64;
        }
        for i in 0..32 {
            for j in 0..32 {
                x[i + j] += (h[i] as i64) * (d[j] as i64);
            }
        }
        let s = mod_l(&mut x);

        let mut sig = [0u8; 64];
        sig[..32].copy_from_slice(&r_enc);
        sig[32..64].copy_from_slice(&s);
        sig
    }
}

pub fn ed25519_verify(public: &[u8; 32], message: &[u8], sig: &[u8; 64]) -> bool {
    let Some(a_pt) = Point::unpack(public) else {
        return false;
    };
    let mut r_bytes = [0u8; 32];
    r_bytes.copy_from_slice(&sig[..32]);
    let mut s_bytes = [0u8; 32];
    s_bytes.copy_from_slice(&sig[32..64]);

    let h_hash = sha512(&[&r_bytes, public, message]);
    let h = reduce_mod_l(&h_hash);

    // Verificar s*B == R + h*A  <=>  R == s*B - h*A
    let sb = Point::base().scalar_mul(&s_bytes);
    let ha = a_pt.scalar_mul(&h);
    let neg_ha = Point([Fe::ZERO.sub(ha.0[0]), ha.0[1], ha.0[2], Fe::ZERO.sub(ha.0[3])]);
    let r_calc = sb.add(neg_ha).pack();
    r_calc == r_bytes
}

#[link(name = "bcrypt")]
extern "system" {
    fn BCryptGenRandom(h_algorithm: *mut std::ffi::c_void, buf: *mut u8, len: u32, flags: u32) -> i32;
}

/// Genera 32 bytes con el generador criptográfico de Windows (`BCryptGenRandom`).
pub fn random_bytes_32() -> [u8; 32] {
    const BCRYPT_USE_SYSTEM_PREFERRED_RNG: u32 = 0x0000_0002;
    let mut out = [0u8; 32];
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            out.as_mut_ptr(),
            out.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    // Sin azar del sistema no hay claves seguras: mejor detenerse que inventar una predecible.
    assert!(status >= 0, "BCryptGenRandom falló: 0x{:08X}", status as u32);
    out
}

pub fn to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0x0f) as usize] as char);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_random_is_not_constant() {
        let (a, b) = (random_bytes_32(), random_bytes_32());
        assert_ne!(a, b);
        assert_ne!(a, [0u8; 32]);
    }

    #[test]
    fn sha512_nist_abc() {
        let digest = sha512(&[b"abc"]);
        assert_eq!(
            to_hex(&digest),
            "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a\
             2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
        );
    }

    #[test]
    fn aes128_ctr_nist_vector() {
        // NIST SP 800-38A F.5.1 CTR-AES128
        let key: [u8; 16] = [
            0x2b, 0x7e, 0x15, 0x16, 0x28, 0xae, 0xd2, 0xa6, 0xab, 0xf7, 0x15, 0x88, 0x09, 0xcf,
            0x4f, 0x3c,
        ];
        let iv: [u8; 16] = [
            0xf0, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8, 0xf9, 0xfa, 0xfb, 0xfc, 0xfd,
            0xfe, 0xff,
        ];
        let mut data: [u8; 16] = [
            0x6b, 0xc1, 0xbe, 0xe2, 0x2e, 0x40, 0x9f, 0x96, 0xe9, 0x3d, 0x7e, 0x11, 0x73, 0x93,
            0x17, 0x2a,
        ];
        let expected: [u8; 16] = [
            0x87, 0x4d, 0x61, 0x91, 0xb6, 0x20, 0xe3, 0x26, 0x1b, 0xef, 0x68, 0x64, 0x99, 0x0d,
            0xb6, 0xce,
        ];
        let mut ctr = Aes128Ctr::new(&key, &iv);
        ctr.apply_keystream(&mut data);
        assert_eq!(data, expected);
    }

    #[test]
    fn aes128_cbc_nist_vector() {
        // NIST SP 800-38A F.2.2 CBC-AES128.Decrypt (primer bloque)
        let key: [u8; 16] = [
            0x2b, 0x7e, 0x15, 0x16, 0x28, 0xae, 0xd2, 0xa6, 0xab, 0xf7, 0x15, 0x88, 0x09, 0xcf,
            0x4f, 0x3c,
        ];
        let iv: [u8; 16] = [
            0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d,
            0x0e, 0x0f,
        ];
        let mut block: [u8; 19] = [
            0x76, 0x49, 0xab, 0xac, 0x81, 0x19, 0xb2, 0x46, 0xce, 0xe9, 0x8e, 0x9b, 0x12, 0xe9,
            0x19, 0x7d, 0xAA, 0xBB, 0xCC,
        ];
        let expected_pt: [u8; 16] = [
            0x6b, 0xc1, 0xbe, 0xe2, 0x2e, 0x40, 0x9f, 0x96, 0xe9, 0x3d, 0x7e, 0x11, 0x73, 0x93,
            0x17, 0x2a,
        ];
        let cbc = Aes128Cbc::new(&key, &iv);
        cbc.decrypt_raop_packet(&mut block);
        assert_eq!(&block[..16], &expected_pt);
        // Los 3 bytes finales (< 16) permanecen sin cifrar según RAOP
        assert_eq!(&block[16..], &[0xAA, 0xBB, 0xCC]);
    }

    #[test]
    fn x25519_rfc7748_vector() {
        let a_priv: [u8; 32] = [
            0x77, 0x07, 0x6d, 0x0a, 0x73, 0x18, 0xa5, 0x7d, 0x3c, 0x16, 0xc1, 0x72, 0x51, 0xb2,
            0x66, 0x45, 0xdf, 0x4c, 0x2f, 0x87, 0xeb, 0xc0, 0x99, 0x2a, 0xb1, 0x77, 0xfb, 0xa5,
            0x1d, 0xb9, 0x2c, 0x2a,
        ];
        let b_pub: [u8; 32] = [
            0xde, 0x9e, 0xdb, 0x7d, 0x7b, 0x7d, 0xc1, 0xb4, 0xd3, 0x5b, 0x61, 0xc2, 0xec, 0xe4,
            0x35, 0x37, 0x3f, 0x83, 0x43, 0xc8, 0x5b, 0x78, 0x67, 0x4d, 0xad, 0xfc, 0x7e, 0x14,
            0x6f, 0x88, 0x2b, 0x4f,
        ];
        let shared = x25519(&a_priv, &b_pub);
        assert_eq!(
            to_hex(&shared),
            "4a5d9d5ba4ce2de1728e3bf480350f25e07e21c947d19e3376f09b3c1e161742"
        );
    }

    #[test]
    fn ed25519_rfc8032_vector1() {
        // RFC 8032 Test 1 (mensaje vacío)
        let seed: [u8; 32] = [
            0x9d, 0x61, 0xb1, 0x9d, 0xef, 0xfd, 0x5a, 0x60, 0xba, 0x84, 0x4a, 0xf4, 0x92, 0xec,
            0x2c, 0xc4, 0x44, 0x49, 0xc5, 0x69, 0x7b, 0x32, 0x69, 0x19, 0x70, 0x3b, 0xac, 0x03,
            0x1c, 0xae, 0x7f, 0x60,
        ];
        let kp = Ed25519Keypair::from_seed(seed);
        assert_eq!(
            to_hex(&kp.public),
            "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a"
        );
        let sig = kp.sign(b"");
        assert_eq!(
            to_hex(&sig),
            "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e06522490155\
             5fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b"
        );
        assert!(ed25519_verify(&kp.public, b"", &sig));
    }
}
