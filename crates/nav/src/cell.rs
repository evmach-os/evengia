//! Célula de navegação: um piso andável numa coluna da grade, com o vão livre acima, o líquido
//! por cima, o material da superfície, o calor e a inclinação.
//!
//! Cada coluna vertical da grade (no plano XZ em 3D, só em X em 2D) tem zero ou mais células, uma
//! por piso (chão, plataforma, laje): a grade é 2,5D em camadas. Os sólidos da coluna são
//! `[base, piso]` de cada célula; o espaço livre é `[piso, teto]`.

use sim_core::MaterialId;

/// Marcadores de uma célula (bits).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct CellFlags(pub u8);

impl CellFlags {
    /// Sem marcadores.
    pub const NONE: Self = Self(0);
    /// Há partícula em chamas (ou material de fogo, como brasa) sobre ou junto ao piso.
    pub const FOGO: Self = Self(1 << 0);
    /// Há fogo a menos de `NavConfig::raio_calor` (vizinhança perigosa).
    pub const FOGO_PROXIMO: Self = Self(1 << 1);

    /// Tem todos os bits de `o`.
    pub fn contains(self, o: Self) -> bool {
        self.0 & o.0 == o.0
    }

    /// Liga os bits.
    pub fn insert(&mut self, o: Self) {
        self.0 |= o.0;
    }

    /// Desliga os bits.
    pub fn remove(&mut self, o: Self) {
        self.0 &= !o.0;
    }
}

/// Um piso andável numa coluna.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NavCell {
    /// Base do sólido que sustenta o piso, m (`-inf` para terreno).
    pub base: f32,
    /// Altura do piso, m.
    pub piso: f32,
    /// Altura do primeiro sólido acima do piso, m (`+inf` = céu aberto).
    pub teto: f32,
    /// Profundidade de líquido acima do piso, m.
    pub agua: f32,
    /// Líquido dominante acima do piso (válido quando `agua > 0`).
    pub liquido: MaterialId,
    /// Material da superfície do piso.
    pub material: MaterialId,
    /// Maior temperatura de sólidos e líquidos junto ao piso, °C (`-inf` sem partículas).
    pub calor: f32,
    /// Maior temperatura de gás junto ao piso, °C (`-inf` sem gás).
    pub calor_gas: f32,
    /// Maior temperatura na vizinhança (`NavConfig::raio_calor`), °C.
    pub calor_proximo: f32,
    /// Inclinação do piso, rad.
    pub inclinacao: f32,
    /// Topo do terreno (ou plano) dentro do sólido deste piso, m (`-inf` = nenhum): a parte que obstrui a
    /// coluna inteira. O resto é medido pela forma (`folga`).
    pub terreno: f32,
    /// Marcadores.
    pub flags: CellFlags,
}

impl NavCell {
    /// Célula de piso plano com céu aberto, sem líquido nem calor.
    pub fn plana(piso: f32, material: MaterialId) -> Self {
        Self {
            base: f32::NEG_INFINITY,
            piso,
            teto: f32::INFINITY,
            agua: 0.0,
            liquido: MaterialId::UNKNOWN,
            material,
            calor: f32::NEG_INFINITY,
            calor_gas: f32::NEG_INFINITY,
            calor_proximo: f32::NEG_INFINITY,
            inclinacao: 0.0,
            terreno: f32::NEG_INFINITY,
            flags: CellFlags::NONE,
        }
    }

    /// Vão livre acima do piso, m.
    pub fn vao(&self) -> f32 {
        self.teto - self.piso
    }

    /// O terreno desta coluna barra quem ocupa as alturas de `lo` a `hi`.
    pub(crate) fn barranco(&self, lo: f32, hi: f32) -> bool {
        self.base < hi && self.terreno > lo
    }

    /// Está em chamas.
    pub fn em_chamas(&self) -> bool {
        self.flags.contains(CellFlags::FOGO)
    }

    /// Difere de `o` nos dados físicos (sem os derivados: inclinação e vizinhança), com
    /// tolerâncias para não acusar mudança a cada tremida de partícula.
    pub(crate) fn difere(&self, o: &NavCell) -> bool {
        fn dif(a: f32, b: f32, tol: f32) -> bool {
            if a == b {
                return false;
            }
            if !(a.is_finite() && b.is_finite()) {
                return true;
            }
            (a - b).abs() > tol
        }
        let fogo = |c: &NavCell| c.flags.contains(CellFlags::FOGO);
        dif(self.base, o.base, 0.05)
            || dif(self.piso, o.piso, 0.03)
            || dif(self.teto, o.teto, 0.05)
            || dif(self.terreno, o.terreno, 0.05)
            || dif(self.agua, o.agua, 0.04)
            || dif(self.calor, o.calor, 5.0)
            || dif(self.calor_gas, o.calor_gas, 5.0)
            || self.material != o.material
            || (self.agua > 0.0 && o.agua > 0.0 && self.liquido != o.liquido)
            || fogo(self) != fogo(o)
    }
}
