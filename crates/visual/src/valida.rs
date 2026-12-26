//! Conferência das invariantes de [`Modelo`]: quem consome pode indexar sem medo.

use crate::{FORMAS_MAX, Malha, Modelo, Parte, Valores};

impl Modelo {
    /// Confere índices, tamanhos e valores finitos. O importador e o cache só entregam modelos que
    /// passam aqui; ferramentas que montam um [`Modelo`] à mão devem chamar também.
    pub fn validar(&self) -> Result<(), String> {
        for (i, n) in self.nos.iter().enumerate() {
            if n.pai.is_some_and(|p| p as usize >= i) {
                return Err(format!("nó {i} ({}): o pai precisa vir antes", n.nome));
            }
            if n.malha.is_some_and(|m| m as usize >= self.malhas.len()) {
                return Err(format!("nó {i} ({}): malha inexistente", n.nome));
            }
            if n.esqueleto
                .is_some_and(|e| e as usize >= self.esqueletos.len())
            {
                return Err(format!("nó {i} ({}): esqueleto inexistente", n.nome));
            }
            if n.luz.is_some_and(|l| l as usize >= self.luzes.len()) {
                return Err(format!("nó {i} ({}): luz inexistente", n.nome));
            }
            let formas = n.malha.map_or(0, |m| self.malhas[m as usize].formas.len());
            if !n.pesos.is_empty() && n.pesos.len() != formas
                || n.pesos.iter().any(|p| !p.is_finite())
            {
                return Err(format!("nó {i} ({}): pesos inconsistentes", n.nome));
            }
            if !(n.local.translation.is_finite()
                && n.local.rotation.is_finite()
                && n.local.scale.is_finite())
            {
                return Err(format!("nó {i} ({}): transformação não finita", n.nome));
            }
        }
        for (i, e) in self.esqueletos.iter().enumerate() {
            if e.juntas.len() != e.inversas.len() {
                return Err(format!("esqueleto {i}: juntas e inversas não combinam"));
            }
            if e.juntas.iter().any(|j| *j as usize >= self.nos.len()) {
                return Err(format!("esqueleto {i}: junta inexistente"));
            }
            if e.inversas.iter().any(|m| !m.is_finite()) {
                return Err(format!("esqueleto {i}: matriz não finita"));
            }
        }
        for (i, t) in self.texturas.iter().enumerate() {
            let bytes = u64::from(t.largura) * u64::from(t.altura) * 4;
            if bytes == 0 || bytes != t.rgba.len() as u64 {
                return Err(format!("textura {i} ({}): tamanho inconsistente", t.nome));
            }
        }
        for (i, m) in self.materiais.iter().enumerate() {
            let texturas = [
                m.tex_cor,
                m.tex_metal_rug,
                m.tex_normal,
                m.tex_oclusao,
                m.tex_emissivo,
            ];
            if texturas
                .into_iter()
                .flatten()
                .any(|t| t as usize >= self.texturas.len())
            {
                return Err(format!("material {i} ({}): textura inexistente", m.nome));
            }
        }
        for (i, l) in self.luzes.iter().enumerate() {
            if !(l.cor.is_finite()
                && l.intensidade.is_finite()
                && l.direcao.is_normalized()
                && l.alcance.is_none_or(|a| a.is_finite() && a > 0.0))
            {
                return Err(format!("luz {i} ({}): valor inválido", l.nome));
            }
        }
        for (i, m) in self.malhas.iter().enumerate() {
            if m.formas.len() > FORMAS_MAX || m.formas.iter().any(|f| !f.peso.is_finite()) {
                return Err(format!("malha {i} ({}): formas inválidas", m.nome));
            }
            for p in m.niveis.iter().flat_map(|n| &n.partes) {
                self.validar_parte(m, p)
                    .map_err(|e| format!("malha {i} ({}): {e}", m.nome))?;
            }
        }
        // cada malha com pele só pode citar juntas do esqueleto do nó que a usa
        for n in &self.nos {
            let (Some(m), Some(e)) = (n.malha, n.esqueleto) else {
                continue;
            };
            let juntas = self.esqueletos[e as usize].juntas.len();
            let ruim = self.malhas[m as usize]
                .niveis
                .iter()
                .flat_map(|n| &n.partes)
                .flat_map(|p| &p.juntas)
                .flatten()
                .any(|j| *j as usize >= juntas);
            if ruim {
                return Err(format!("nó {}: vértice com junta fora da pele", n.nome));
            }
        }
        for (i, c) in self.clipes.iter().enumerate() {
            if !c.duracao.is_finite() || c.duracao < 0.0 {
                return Err(format!("clipe {i} ({}): duração inválida", c.nome));
            }
            for canal in &c.canais {
                let valores = canal.valores.chaves();
                let inteiro = match &canal.valores {
                    Valores::Pesos { formas, valores } => {
                        *formas > 0
                            && valores.len().is_multiple_of(*formas as usize)
                            && valores.iter().all(|v| v.is_finite())
                    }
                    _ => true,
                };
                if !inteiro
                    || canal.no as usize >= self.nos.len()
                    || valores != canal.tempos.len()
                    || canal.tempos.iter().any(|t| !t.is_finite())
                    || canal.tempos.windows(2).any(|w| w[0] > w[1])
                {
                    return Err(format!("clipe {i} ({}): canal inconsistente", c.nome));
                }
            }
        }
        Ok(())
    }

    fn validar_parte(&self, m: &Malha, p: &Parte) -> Result<(), String> {
        let n = p.posicoes.len();
        if p.material
            .is_some_and(|m| m as usize >= self.materiais.len())
        {
            return Err("material inexistente".into());
        }
        if p.normais.len() != n {
            return Err("normais não combinam com as posições".into());
        }
        let opcional = |tamanho: usize| tamanho == 0 || tamanho == n;
        if ![
            p.tangentes.len(),
            p.uvs.len(),
            p.cores.len(),
            p.juntas.len(),
        ]
        .into_iter()
        .chain(p.uvs_extras.iter().map(Vec::len))
        .all(opcional)
            || p.pesos.len() != p.juntas.len()
        {
            return Err("vetor por vértice com tamanho errado".into());
        }
        if !p.indices.len().is_multiple_of(3) || p.indices.iter().any(|i| *i as usize >= n) {
            return Err("índice de triângulo fora da malha".into());
        }
        if p.posicoes.iter().any(|v| !v.is_finite()) {
            return Err("posição não finita".into());
        }
        if p.formas.len() != m.formas.len() {
            return Err("quantidade de formas diferente da malha".into());
        }
        for f in &p.formas {
            let k = f.vertices.len();
            let tamanho = |v: usize| v == 0 || v == k;
            if f.posicoes.len() != k || !tamanho(f.normais.len()) || !tamanho(f.tangentes.len()) {
                return Err("forma com vetores de tamanho diferente".into());
            }
            if f.vertices.windows(2).any(|w| w[0] >= w[1])
                || f.vertices.last().is_some_and(|v| *v as usize >= n)
            {
                return Err("forma com vértice repetido, fora de ordem ou inexistente".into());
            }
            if [&f.posicoes, &f.normais, &f.tangentes]
                .into_iter()
                .flatten()
                .any(|v| !v.is_finite())
            {
                return Err("forma com deslocamento não finito".into());
            }
        }
        Ok(())
    }
}
