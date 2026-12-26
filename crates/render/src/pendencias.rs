//! Quanto da cena ainda não está desenhado, para a tela de carregamento. Cada metade do quadro sabe da sua: some
//! [`crate::ExtractCache::pendencias`] e [`crate::Renderer::pendencias`] com [`Pendencias::juntar`].

/// O que mais pesa entre o que falta, na ordem em que o jogador daria falta.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum OQueFalta {
    /// Terreno e horizonte.
    Terreno,
    /// Casas, muros e outras construções.
    Construcoes,
    /// Corpos com pele.
    Corpos,
    /// Leitura e montagem de modelos.
    Modelos,
    /// Imagens soltas e as trocadas nos materiais.
    Texturas,
    /// Primeira superfície dos líquidos.
    Agua,
    /// Árvores, rochas e formas.
    Plantas,
    /// Montes e pedaços soltos.
    Soltos,
    /// Grama em volta da câmera.
    Grama,
    /// Tudo chegou; a imagem ainda assenta.
    Imagem,
    /// Nada.
    #[default]
    Nada,
}

/// Itens que faltam, de quantos. `total` cresce enquanto um arquivo lido revela outros.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pendencias {
    /// Ainda por chegar.
    pub faltam: u32,
    /// Já prontos e por chegar.
    pub total: u32,
    /// O que mais pesa no que falta.
    pub o_que: OQueFalta,
}

/// Sem o tamanho (o arquivo ainda não foi lido), um modelo faz falta até esta distância, m.
pub(crate) const PERTO: f32 = 60.0;

/// Fração da meia altura da tela a partir da qual um modelo que não está lá faz falta: uns 20 pixels de altura
/// em 1080p.
const NOTAVEL: f32 = 0.02;

/// Um objeto deste raio, a esta distância, faz falta na imagem. `escala` = quanto a projeção aumenta na vertical
/// (`1 / tan(campo / 2)`). Não olha para onde a câmera aponta: quem carregou pode se virar.
pub(crate) fn notavel(raio: f32, distancia: f32, escala: f32) -> bool {
    distancia <= raio || raio * escala >= NOTAVEL * distancia
}

impl Pendencias {
    /// Nada falta.
    pub fn pronto(&self) -> bool {
        self.faltam == 0
    }

    /// Soma as duas metades.
    #[must_use]
    pub fn juntar(self, outra: Self) -> Self {
        Self {
            faltam: self.faltam + outra.faltam,
            total: self.total + outra.total,
            o_que: self.o_que.min(outra.o_que),
        }
    }

    pub(crate) fn mais(&mut self, faltam: usize, prontos: usize, o_que: OQueFalta) {
        *self = self.juntar(Self {
            faltam: faltam as u32,
            total: (faltam + prontos) as u32,
            o_que: if faltam > 0 { o_que } else { OQueFalta::Nada },
        });
    }
}

/// Só dá por pronto depois de alguns quadros seguidos sem nada novo: um arquivo que chega revela o próximo.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Assentar {
    quietos: u32,
    pub(crate) agora: Pendencias,
}

impl Assentar {
    pub(crate) fn quadro(&mut self, p: Pendencias, quadros: u32) {
        self.quietos = if p.pronto() {
            (self.quietos + 1).min(quadros)
        } else {
            0
        };
        self.agora = p;
        self.agora
            .mais((quadros - self.quietos) as usize, 0, OQueFalta::Imagem);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn longe_so_o_grande_faz_falta() {
        let escala = 1.0 / 30f32.to_radians().tan();
        // pessoa de 1 m de raio, casa de 6 m, torre de 30 m
        assert!(notavel(1.0, 60.0, escala) && !notavel(1.0, 120.0, escala));
        assert!(notavel(6.0, 400.0, escala) && !notavel(6.0, 700.0, escala));
        assert!(notavel(30.0, 2000.0, escala));
        assert!(notavel(5.0, 0.0, escala));
    }

    #[test]
    fn zero_so_depois_de_quadros_quietos() {
        let nada = Pendencias::default();
        let mut um = nada;
        um.mais(1, 4, OQueFalta::Texturas);
        assert_eq!((um.faltam, um.total), (1, 5));
        let mut a = Assentar::default();
        a.quadro(um, 3);
        assert_eq!((a.agora.faltam, a.agora.o_que), (4, OQueFalta::Texturas));
        // chega e revela outro: a espera recomeça
        a.quadro(nada, 3);
        assert_eq!((a.agora.faltam, a.agora.o_que), (2, OQueFalta::Imagem));
        a.quadro(um, 3);
        for faltam in [2, 1, 0, 0] {
            a.quadro(nada, 3);
            assert_eq!(a.agora.faltam, faltam);
        }
        assert!(a.agora.pronto() && a.agora.o_que == OQueFalta::Nada);
        let mut chao = nada;
        chao.mais(1, 0, OQueFalta::Terreno);
        assert_eq!(um.juntar(chao).o_que, OQueFalta::Terreno);
    }
}
