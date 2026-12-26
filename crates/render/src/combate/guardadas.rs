//! As marcas que vão no save: um bloco binário próprio, com versão. Todo campo é gravado sempre, mesmo vazio ou
//! zero: campo omitido desloca a leitura do resto.
//!
//! Vale só para a aparência. Não entra no hash do mundo nem no replay, e um bloco que não se lê não impede o resto
//! do save de abrir.

use glam::{Mat4, Vec3};

/// Versão do bloco. Mudou um campo de [`Guardada`] ou [`VidroGuardado`], sobe aqui.
const VERSAO: u16 = 1;
/// Marcas de impacto e queimado que vão no save, as mais novas.
pub(crate) const IMPACTOS: usize = 256;
/// Respingos e poças que vão no save, os mais novos.
pub(crate) const MANCHAS: usize = 64;
/// Maior id de entidade aceito, bytes.
const ID_MAX: usize = 512;

/// Marca presa a uma superfície.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Guardada {
    pub tipo: u8,
    /// Idade ao gravar, s: ela não recomeça a secar nem a desbotar.
    pub idade: f32,
    pub semente: f32,
    pub raio: f32,
    pub comprimento: f32,
    pub fundo: f32,
    pub forca: f32,
    pub cor: Vec3,
    /// Lugar no referencial de quem a segura.
    pub lugar: Mat4,
    /// Nó do modelo que a segura.
    pub no: Option<u32>,
    /// Entidade que a segura (vazio = mundo).
    pub presa: String,
}

/// Trinca colada num vidro.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct VidroGuardado {
    pub idade: f32,
    pub lugar: Vec3,
    pub normal: Vec3,
    pub giro: f32,
    pub raio: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Bloco {
    pub marcas: Vec<Guardada>,
    pub vidros: Vec<VidroGuardado>,
}

struct Leitor<'a>(&'a [u8]);

impl<'a> Leitor<'a> {
    fn bytes(&mut self, n: usize) -> Result<&'a [u8], String> {
        if n > self.0.len() {
            return Err("bloco de marcas cortado".into());
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }

    fn fixo<const N: usize>(&mut self) -> Result<[u8; N], String> {
        self.bytes(N)?
            .try_into()
            .map_err(|_| "bloco de marcas cortado".to_string())
    }

    fn u16(&mut self) -> Result<u16, String> {
        Ok(u16::from_le_bytes(self.fixo()?))
    }

    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.fixo()?))
    }

    fn f32(&mut self) -> Result<f32, String> {
        let x = f32::from_le_bytes(self.fixo()?);
        x.is_finite()
            .then_some(x)
            .ok_or_else(|| "bloco de marcas com número inválido".to_string())
    }

    fn vec3(&mut self) -> Result<Vec3, String> {
        Ok(Vec3::new(self.f32()?, self.f32()?, self.f32()?))
    }

    fn quantos(&mut self, teto: usize) -> Result<usize, String> {
        let n = usize::from(self.u16()?);
        if n > teto {
            return Err(format!("bloco de marcas com {n} itens (máximo {teto})"));
        }
        Ok(n)
    }
}

fn por_vec3(out: &mut Vec<u8>, v: Vec3) {
    for x in v.to_array() {
        out.extend(x.to_le_bytes());
    }
}

impl Bloco {
    pub(crate) fn gravar(&self) -> Vec<u8> {
        let mut o = Vec::with_capacity(8 + self.marcas.len() * 120 + self.vidros.len() * 36);
        o.extend(VERSAO.to_le_bytes());
        o.extend((self.marcas.len() as u16).to_le_bytes());
        for m in &self.marcas {
            o.push(m.tipo);
            for x in [m.idade, m.semente, m.raio, m.comprimento, m.fundo, m.forca] {
                o.extend(x.to_le_bytes());
            }
            por_vec3(&mut o, m.cor);
            for c in [
                m.lugar.x_axis,
                m.lugar.y_axis,
                m.lugar.z_axis,
                m.lugar.w_axis,
            ] {
                por_vec3(&mut o, c.truncate());
            }
            // `u32::MAX` = sem nó
            o.extend(m.no.unwrap_or(u32::MAX).to_le_bytes());
            o.extend((m.presa.len() as u16).to_le_bytes());
            o.extend(m.presa.as_bytes());
        }
        o.extend((self.vidros.len() as u16).to_le_bytes());
        for v in &self.vidros {
            o.extend(v.idade.to_le_bytes());
            por_vec3(&mut o, v.lugar);
            por_vec3(&mut o, v.normal);
            o.extend(v.giro.to_le_bytes());
            o.extend(v.raio.to_le_bytes());
        }
        o
    }

    pub(crate) fn ler(bytes: &[u8]) -> Result<Self, String> {
        let mut l = Leitor(bytes);
        let versao = l.u16()?;
        if versao != VERSAO {
            return Err(format!(
                "bloco de marcas na versão {versao}, esta lê a {VERSAO}"
            ));
        }
        let mut b = Self::default();
        for _ in 0..l.quantos(IMPACTOS + MANCHAS)? {
            let tipo = l.bytes(1)?[0];
            let (idade, semente, raio) = (l.f32()?, l.f32()?, l.f32()?);
            let (comprimento, fundo, forca) = (l.f32()?, l.f32()?, l.f32()?);
            let cor = l.vec3()?;
            let lugar = Mat4::from_cols(
                l.vec3()?.extend(0.0),
                l.vec3()?.extend(0.0),
                l.vec3()?.extend(0.0),
                l.vec3()?.extend(1.0),
            );
            let no = Some(l.u32()?).filter(|n| *n != u32::MAX);
            let n = usize::from(l.u16()?);
            if n > ID_MAX {
                return Err("bloco de marcas com id grande demais".into());
            }
            let presa = std::str::from_utf8(l.bytes(n)?)
                .map_err(|_| "bloco de marcas com id ilegível".to_string())?
                .to_string();
            b.marcas.push(Guardada {
                tipo,
                idade,
                semente,
                raio,
                comprimento,
                fundo,
                forca,
                cor,
                lugar,
                no,
                presa,
            });
        }
        for _ in 0..l.quantos(IMPACTOS)? {
            b.vidros.push(VidroGuardado {
                idade: l.f32()?,
                lugar: l.vec3()?,
                normal: l.vec3()?,
                giro: l.f32()?,
                raio: l.f32()?,
            });
        }
        if !l.0.is_empty() {
            return Err(format!("sobraram {} bytes no bloco de marcas", l.0.len()));
        }
        Ok(b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marca(i: usize, presa: &str) -> Guardada {
        let f = i as f32;
        Guardada {
            tipo: (i % 10) as u8,
            idade: f * 0.5,
            semente: 0.25,
            raio: 0.11,
            comprimento: 0.0,
            fundo: 0.0,
            forca: 1.0,
            cor: Vec3::new(0.4, 0.3, 0.2),
            lugar: Mat4::from_translation(Vec3::new(f, 1.0, -f)),
            no: i.is_multiple_of(2).then_some(i as u32),
            presa: presa.into(),
        }
    }

    fn cheio() -> Bloco {
        Bloco {
            marcas: (0..IMPACTOS + MANCHAS)
                .map(|i| marca(i, "guarda_da_torre_leste_12"))
                .collect(),
            vidros: Vec::new(),
        }
    }

    #[test]
    fn vai_e_volta_cheio_e_vazio() {
        let misto = Bloco {
            marcas: vec![marca(0, ""), marca(3, "portão")],
            vidros: vec![VidroGuardado {
                idade: 0.0,
                lugar: Vec3::ZERO,
                normal: Vec3::Z,
                giro: 0.0,
                raio: 0.09,
            }],
        };
        for b in [Bloco::default(), misto, cheio()] {
            assert_eq!(Bloco::ler(&b.gravar()), Ok(b));
        }
    }

    #[test]
    fn cheio_cabe_em_100_kb() {
        let n = cheio().gravar().len();
        assert!(n < 100 * 1024, "{n} bytes");
    }

    /// O formato não muda sem subir a versão: bytes de uma marca com quase tudo zerado, campo a campo.
    #[test]
    fn todo_campo_ocupa_lugar_mesmo_vazio() {
        let zerada = Guardada {
            tipo: 0,
            idade: 0.0,
            semente: 0.0,
            raio: 0.0,
            comprimento: 0.0,
            fundo: 0.0,
            forca: 0.0,
            cor: Vec3::ZERO,
            lugar: Mat4::ZERO,
            no: None,
            presa: String::new(),
        };
        let b = Bloco {
            marcas: vec![zerada],
            vidros: Vec::new(),
        };
        // versão, quantidade, tipo, 6 números, cor, 4 colunas, nó, tamanho do id, quantidade de vidros
        let esperado = 2 + 2 + 1 + 6 * 4 + 12 + 4 * 12 + 4 + 2 + 2;
        assert_eq!((VERSAO, b.gravar().len()), (1, esperado));
    }

    #[test]
    fn bloco_estragado_e_erro_e_nao_panico() {
        let bom = cheio().gravar();
        for n in [0, 1, 3, 50, bom.len() - 1] {
            assert!(Bloco::ler(&bom[..n]).is_err(), "{n} bytes");
        }
        let mut sobra = bom.clone();
        sobra.push(0);
        assert!(Bloco::ler(&sobra).is_err());
        let mut outra = bom;
        outra[0] = 9;
        assert!(Bloco::ler(&outra).is_err());
    }
}
