//! O combate visto pela câmera: mãos e arma em 1ª pessoa, clarão, cápsula, rastro, marcas e sangue.
//!
//! É só apresentação. Quem desenha o jogo (runtime, editor em jogo) entrega as regras uma vez
//! ([`RegrasVisuais`]), os acontecimentos conforme chegam ([`Combate::receber`]) e, a cada quadro, a câmera e
//! a situação do jogador ([`Combate::preparar`]); depois da extração, [`Combate::completar`] soma os efeitos à
//! cena. Cada acontecimento espera o relógio de exibição chegar ao instante dele, para o clarão sair junto
//! com o que a tela mostra.

mod efeitos;
pub(crate) mod guardadas;
mod maos;
mod respingo;

pub use maos::{SituacaoMaos, VisaoNaMao};

use crate::extract::{ExtractCache, NaMao, Sangue};
use crate::hibridos::LuzCena;
use crate::pose::CameraPose;
use crate::scene::RenderScene;
use efeitos::Momento;
use glam::Vec3;
use std::collections::{BTreeMap, VecDeque};
use world::quadro::QuadroPar;
use world::{Value, ValueMap};

/// Acontecimento mais adiantado que isto, s, é de outra linha do tempo (carregou um save).
const ADIANTE_MAX: f64 = 2.0;
/// Acontecimento mais velho que isto, s, já não aparece (a janela ficou parada).
const ATRASO_MAX: f64 = 1.0;

/// Quanto esperar as malhas do cenário antes de conferir as marcas de um save, s.
const ESPERA_MALHAS: f64 = 5.0;

/// O que uma arma mostra.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ArmaVisual {
    /// Dispara com pólvora: clarão, cápsula e rastro.
    pub fogo: bool,
    /// Golpe em vez de tiro.
    pub corpo_a_corpo: bool,
    /// Tempo entre ataques, s.
    pub cadencia_s: f32,
    /// Mãos e arma em 1ª pessoa.
    pub visao: Option<VisaoNaMao>,
}

/// O que as regras do jogo dizem sobre a aparência do combate.
#[derive(Clone, Debug, PartialEq)]
pub struct RegrasVisuais {
    /// Armas pelo id.
    pub armas: BTreeMap<String, ArmaVisual>,
    /// O máximo de sangue que o projeto permite.
    pub sangue: Sangue,
    /// Cor linear do sangue.
    pub cor_do_sangue: Vec3,
}

impl Default for RegrasVisuais {
    fn default() -> Self {
        Self {
            armas: BTreeMap::new(),
            sangue: Sangue::default(),
            cor_do_sangue: Vec3::new(0.28, 0.015, 0.012),
        }
    }
}

/// Acontecimento do jogo, como `combat.attack` e `combat.impact`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Acontecimento {
    /// Tipo.
    pub tipo: String,
    /// Instante simulado, s.
    pub tempo_s: f64,
    /// Origem.
    pub origem: String,
    /// Alvo.
    pub alvo: String,
    /// Dados.
    pub dados: ValueMap,
}

impl Acontecimento {
    fn vetor(&self, k: &str) -> Option<Vec3> {
        self.dados
            .get(k)
            .and_then(Value::as_vec3)
            .filter(|v| v.is_finite())
    }

    fn texto(&self, k: &str) -> &str {
        self.dados.get(k).and_then(Value::as_str).unwrap_or("")
    }

    fn numero(&self, k: &str) -> Option<f32> {
        self.dados
            .get(k)
            .and_then(Value::as_f32)
            .filter(|v| v.is_finite())
    }

    fn sim(&self, k: &str) -> bool {
        self.dados.get(k).and_then(Value::as_bool).unwrap_or(false)
    }
}

/// Instante simulado que a tela mostra, s.
pub fn tempo_na_tela(par: &QuadroPar, alpha: f32) -> f64 {
    let q = &*par.atual;
    if par.interpolavel() {
        q.tempo_s - f64::from(1.0 - alpha) * f64::from(q.dt)
    } else {
        q.tempo_s
    }
}

/// Estado do combate na tela.
#[derive(Debug, Default)]
pub struct Combate {
    regras: RegrasVisuais,
    /// O jogador não quer ver respingos.
    sem_respingos: bool,
    fila: VecDeque<Acontecimento>,
    maos: maos::Maos,
    efeitos: efeitos::Efeitos,
    na_mao: Vec<NaMao>,
    luzes: Vec<LuzCena>,
    ultimo: Option<f64>,
    /// Até quando esperar as malhas para conferir as marcas de um save, s.
    confere_ate: Option<f64>,
}

impl Combate {
    /// Outra fase: troca as regras e esquece tudo.
    pub fn usar_regras(&mut self, regras: RegrasVisuais) {
        *self = Self {
            regras,
            sem_respingos: self.sem_respingos,
            ..Self::default()
        };
    }

    /// O acontecimento interessa a esta apresentação.
    pub fn interessa(tipo: &str) -> bool {
        tipo.starts_with("combat.")
            || matches!(tipo, "superficie.rastro" | "respawn")
            || respingo::Respingos::interessa(tipo)
    }

    /// Liga ou desliga o que salta do chão e das coisas quando algo pisa ou bate (padrão: ligado).
    pub fn ligar_respingos(&mut self, sim: bool) {
        self.sem_respingos = !sim;
    }

    /// Guarda um acontecimento até a tela chegar ao instante dele. O que não interessa é ignorado.
    pub fn receber(&mut self, a: Acontecimento) {
        let respingo = respingo::Respingos::interessa(&a.tipo);
        if Self::interessa(&a.tipo) && (!self.sem_respingos || !respingo) {
            self.fila.push_back(a);
        }
    }

    /// Quanto a arma está na mira, 0..1: aproxime a câmera por ele.
    pub fn mira(&self) -> f32 {
        self.maos.mira()
    }

    /// Modelos presos à câmera deste quadro ([`crate::ExtractOptions::na_mao`]).
    pub fn na_mao(&self) -> &[NaMao] {
        &self.na_mao
    }

    /// Luzes curtas deste quadro ([`crate::ExtractOptions::luzes_extras`]).
    pub fn luzes(&self) -> &[LuzCena] {
        &self.luzes
    }

    /// O sangue que aparece agora: o menor entre a escolha do jogador e o que o projeto permite. Passe em
    /// [`crate::ExtractOptions::sangue`].
    pub fn sangue(&self, escolha: Sangue) -> Sangue {
        escolha.min(self.regras.sangue)
    }

    /// As marcas de tiro e de sangue mais novas, para o save: um bloco binário com versão própria.
    pub fn guardar(&self, cache: &ExtractCache) -> Vec<u8> {
        let agora = self.ultimo.unwrap_or(0.0);
        guardadas::Bloco {
            marcas: cache.marcas().guardar(agora),
            vidros: self.efeitos.guardar(agora),
        }
        .gravar()
    }

    /// Põe de volta as marcas de um save aberto agora. `agora` = tempo simulado do save, s. Save sem o bloco:
    /// não chame. Com erro, fica sem marcas e o resto do save vale.
    pub fn restaurar(
        &mut self,
        bytes: &[u8],
        agora: f64,
        cache: &mut ExtractCache,
    ) -> Result<(), String> {
        let b = guardadas::Bloco::ler(bytes)?;
        cache.marcas_mut().restaurar(b.marcas, agora);
        self.efeitos.restaurar(&b.vidros, agora);
        self.confere_ate = Some(agora + ESPERA_MALHAS);
        Ok(())
    }

    /// Tira as marcas recarregadas que ficaram no ar. Espera as malhas do cenário, que chegam aos poucos.
    fn conferir_recarregadas(&mut self, par: &QuadroPar, agora: f64, cache: &mut ExtractCache) {
        let Some(ate) = self.confere_ate else {
            return;
        };
        let q = &*par.atual;
        if agora < ate && !efeitos::malhas_prontas(q) {
            return;
        }
        self.confere_ate = None;
        if cache.marcas().a_conferir() || self.efeitos.a_conferir() {
            let ha = |p: Vec3, n: Vec3| efeitos::ha_superficie(q, p, n);
            cache.marcas_mut().conferir(ha);
            self.efeitos.conferir(ha);
        }
    }

    /// Antes da extração: anda o estado até o instante da tela e registra as marcas novas.
    ///
    /// `escolha` é a opção de sangue do jogador: vale o menor entre ela e o que o projeto permite. `dt` é o tempo
    /// entre quadros na tela, s.
    pub fn preparar(
        &mut self,
        par: &QuadroPar,
        pose: &CameraPose,
        situacao: &SituacaoMaos<'_>,
        escolha: Sangue,
        dt: f32,
        cache: &mut ExtractCache,
    ) {
        let agora = tempo_na_tela(par, par.alpha());
        let passou = match self.ultimo {
            // o tempo voltou: outro mundo na tela
            Some(u) if agora + 0.25 < u => {
                self.efeitos.voltar(agora);
                self.maos = maos::Maos::default();
                0.0
            }
            Some(u) => (agora - u).clamp(0.0, 0.1) as f32,
            None => 0.0,
        };
        self.ultimo = Some(self.ultimo.map_or(agora, |u| {
            if agora + 0.25 < u {
                agora
            } else {
                agora.max(u)
            }
        }));
        self.fila
            .retain(|a| a.tempo_s <= agora + ADIANTE_MAX && a.tempo_s >= agora - ATRASO_MAX);
        self.conferir_recarregadas(par, agora, cache);
        let sangue = self.sangue(escolha);
        let mut prontos = Vec::new();
        self.fila.retain(|a| {
            let pronto = a.tempo_s <= agora + 1e-6;
            if pronto {
                prontos.push(a.clone());
            }
            !pronto
        });
        // volta ao checkpoint: o tempo segue, mas o mundo é o de antes. O que foi marcado depois dele some, como os
        // corpos; a volta ao ponto de nascimento não restaura nada e não traz o instante
        if let Some(i) = prontos.iter().rposition(|a| a.tipo == "respawn")
            && let Some(t) = prontos[i]
                .dados
                .get("tempo_do_checkpoint")
                .and_then(Value::as_f64)
        {
            self.efeitos.voltar(t);
            cache.marcas_mut().voltar(t);
            prontos.drain(..=i);
        }
        for a in &prontos {
            if a.tipo == "combat.attack" && situacao.jogador == Some(a.origem.as_str()) {
                let golpe = self
                    .regras
                    .armas
                    .get(a.texto("arma"))
                    .is_some_and(|x| x.corpo_a_corpo);
                self.maos.atacar(golpe);
            }
        }
        let arma = self.regras.armas.get(situacao.arma);
        self.na_mao.clear();
        self.na_mao.extend(self.maos.quadro(
            arma.and_then(|a| a.visao.as_ref()),
            situacao,
            pose,
            passou,
            dt,
            cache,
        ));
        self.efeitos.quadro(
            &Momento {
                par,
                pose,
                agora,
                regras: &self.regras,
                sangue,
                respingos: !self.sem_respingos,
                jogador: situacao.jogador.filter(|_| !self.na_mao.is_empty()),
                na_mao: self.na_mao.first(),
                visao: arma.and_then(|a| a.visao.as_ref()),
            },
            &prontos,
            cache,
        );
        self.luzes.clear();
        self.efeitos.luzes(agora, &mut self.luzes);
    }

    /// Depois da extração: soma clarões, faíscas, gotas, cápsulas e rastros à cena.
    pub fn completar(&mut self, pose: &CameraPose, cache: &ExtractCache, cena: &mut RenderScene) {
        if let Some(agora) = self.ultimo {
            self.efeitos
                .desenhar(agora, pose, self.na_mao.first(), cache, cena);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn so_guarda_o_que_e_de_combate() {
        let mut c = Combate::default();
        for t in ["combat.attack", "ui.show", "combat.hit"] {
            c.receber(Acontecimento {
                tipo: t.into(),
                ..Default::default()
            });
        }
        assert_eq!(c.fila.len(), 2);
    }

    #[test]
    fn respingos_ligados_ate_o_jogador_desligar() {
        let quantos = |c: &mut Combate| {
            c.fila.clear();
            c.receber(Acontecimento {
                tipo: "personagem.pisou".into(),
                ..Default::default()
            });
            c.fila.len()
        };
        let mut c = Combate::default();
        assert_eq!(quantos(&mut c), 1);
        c.ligar_respingos(false);
        // a escolha passa para a outra fase
        c.usar_regras(RegrasVisuais::default());
        assert_eq!(quantos(&mut c), 0);
    }

    #[test]
    fn vale_o_menor_sangue() {
        assert_eq!(Sangue::Normal.min(Sangue::Reduzido), Sangue::Reduzido);
        assert_eq!(Sangue::Desligado.min(Sangue::Normal), Sangue::Desligado);
    }

    /// O tempo da partida não volta no checkpoint; o evento diz até onde o mundo voltou.
    #[test]
    fn volta_ao_checkpoint_tira_so_as_marcas_de_depois() {
        let par = |t: f64| QuadroPar {
            atual: std::sync::Arc::new(world::quadro::QuadroMundo {
                tempo_s: t,
                ..Default::default()
            }),
            ..Default::default()
        };
        let (mut c, mut cache) = (Combate::default(), ExtractCache::new());
        let tiro = |t: f64| Acontecimento {
            tipo: "combat.impact".into(),
            tempo_s: t,
            dados: [
                ("ponto".to_string(), Value::Vec3(Vec3::X * t as f32)),
                ("normal".to_string(), Value::Vec3(Vec3::Z)),
                ("material".to_string(), Value::Text("pedra".into())),
            ]
            .into_iter()
            .collect(),
            ..Default::default()
        };
        let volta = |t: f64, checkpoint: Option<f64>| Acontecimento {
            tipo: "respawn".into(),
            tempo_s: t,
            dados: checkpoint
                .map(|x| ("tempo_do_checkpoint".to_string(), Value::Float(x)))
                .into_iter()
                .collect(),
            ..Default::default()
        };
        let mut andar = |c: &mut Combate, t: f64, evs: Vec<Acontecimento>| {
            evs.into_iter().for_each(|a| c.receber(a));
            let s = SituacaoMaos::default();
            c.preparar(
                &par(t),
                &CameraPose::default(),
                &s,
                Sangue::Normal,
                0.016,
                &mut cache,
            );
            cache.marcas().len()
        };
        assert_eq!(andar(&mut c, 10.0, vec![tiro(10.0)]), 1);
        assert_eq!(andar(&mut c, 20.0, vec![tiro(20.0)]), 2);
        // nasceu de novo sem checkpoint: nada volta
        assert_eq!(andar(&mut c, 21.0, vec![volta(21.0, None)]), 2);
        // o tiro do mesmo lote, antes da volta, também some; o de depois fica
        let lote = vec![tiro(22.0), volta(22.1, Some(15.0)), tiro(22.2)];
        assert_eq!(andar(&mut c, 22.3, lote), 2);
    }
}
