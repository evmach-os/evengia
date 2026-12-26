//! Hash do estado para comparar execuções bit a bit (determinismo, replays de regressão).

/// FNV-1a de 64 bits incremental.
#[derive(Clone, Copy, Debug)]
pub struct StateHasher(u64);

impl Default for StateHasher {
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}

impl StateHasher {
    /// Mistura bytes.
    pub fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 ^= *b as u64;
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    /// Mistura um u32.
    pub fn write_u32(&mut self, v: u32) {
        self.write(&v.to_le_bytes());
    }

    /// Mistura um u64.
    pub fn write_u64(&mut self, v: u64) {
        self.write(&v.to_le_bytes());
    }

    /// Mistura os bits exatos de um f32.
    pub fn write_f32(&mut self, v: f32) {
        self.write_u32(v.to_bits());
    }

    /// Resultado.
    pub fn finish(&self) -> u64 {
        self.0
    }
}

/// Hash rápido de 64 bits por palavras (multiplicação dobrada), para chaves internas recalculadas a
/// todo passo (topologia, colisores). Não é o hash de estado dos replays, que é o [`StateHasher`].
#[derive(Clone, Copy, Debug)]
pub struct HashRapido(u64);

impl Default for HashRapido {
    fn default() -> Self {
        Self(0x9e37_79b9_7f4a_7c15)
    }
}

impl HashRapido {
    /// Mistura uma palavra.
    #[inline]
    pub fn u64(&mut self, v: u64) {
        let m = (self.0 ^ v) as u128 * 0xd6e8_feb8_6659_fd93_u128;
        self.0 = ((m as u64) ^ ((m >> 64) as u64)).wrapping_add(0x2545_f491_4f6c_dd1d);
    }

    /// Mistura dois inteiros de 32 bits.
    #[inline]
    pub fn par(&mut self, a: u32, b: u32) {
        self.u64(a as u64 | (b as u64) << 32);
    }

    /// Mistura uma lista de f32 (bits exatos).
    pub fn reais(&mut self, v: &[f32]) {
        let (pares, resto) = v.as_chunks::<2>();
        for [a, b] in pares {
            self.par(a.to_bits(), b.to_bits());
        }
        for x in resto {
            self.u64(x.to_bits() as u64);
        }
    }

    /// Resultado.
    #[inline]
    pub fn finish(&self) -> u64 {
        self.0
    }
}
