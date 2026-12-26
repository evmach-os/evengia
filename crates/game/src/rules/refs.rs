//! Visita a todos os textos da seção de jogo com o que cada um nomeia ([`RefKind`]) e onde está.
//! Base da instanciação de prefabs (prefixo de ids e `${id}`), da validação de referências e da
//! análise estática.

use super::{
    AcaoRoteiro, Effect, Elemento, Final, GameRules, Modelo, ModoArma, Saida, TipoElemento,
    TipoInteracao,
};
use crate::cond::{self, ParamKind};
use glam::EulerRot;
use sim_core::Transform;
use std::collections::BTreeMap;
use world::{Value, ValueMap};

/// O que um texto da seção de jogo nomeia.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefKind {
    /// Id declarado de um elemento (gatilho, objetivo...).
    Declaracao(TipoElemento),
    /// Entidade.
    Entidade,
    /// Região (gatilho, checkpoint ou entidade com volume).
    Regiao,
    /// Câmera (entidade).
    Camera,
    /// Objetivo.
    Objetivo,
    /// Diálogo.
    Dialogo,
    /// Roteiro.
    Roteiro,
    /// Máquina de estados.
    Maquina,
    /// Gatilho.
    Gatilho,
    /// Spawn.
    Spawn,
    /// Checkpoint.
    Checkpoint,
    /// Interação.
    Interacao,
    /// Origem de evento (id qualquer).
    Origem,
    /// Estado de máquina (local à máquina).
    EstadoMaquina,
    /// Nó de diálogo (local ao diálogo).
    NoDialogo,
    /// Variável de jogo.
    Variavel,
    /// Item.
    Item,
    /// Etiqueta.
    Tag,
    /// Tipo de evento.
    Evento,
    /// Material.
    Material,
    /// Tela de UI.
    Tela,
    /// Caminho de cena ou prefab.
    Caminho,
    /// Clipe de animação.
    Clipe,
    /// Expressão facial.
    Expressao,
    /// Áudio.
    Audio,
    /// Ação de controle.
    Acao,
    /// Estado de música.
    EstadoMusica,
    /// Texto de condição.
    Condicao,
    /// Som declarado, caminho ou receita de síntese.
    Som,
    /// Arma.
    Arma,
    /// Projétil.
    Projetil,
    /// Necessidade.
    Necessidade,
    /// Corrida.
    Corrida,
    /// Estado passageiro.
    EstadoPassageiro,
    /// Texto livre (títulos, falas).
    Texto,
}

impl RefKind {
    /// Ids que ganham o prefixo da instância de prefab.
    pub fn eh_local(self) -> bool {
        matches!(
            self,
            RefKind::Declaracao(_)
                | RefKind::Entidade
                | RefKind::Regiao
                | RefKind::Camera
                | RefKind::Objetivo
                | RefKind::Dialogo
                | RefKind::Roteiro
                | RefKind::Maquina
                | RefKind::Gatilho
                | RefKind::Spawn
                | RefKind::Checkpoint
                | RefKind::Interacao
                | RefKind::Origem
                | RefKind::Corrida
        )
    }

    /// Equivalente para um parâmetro de função de condição.
    pub fn de_param(p: ParamKind) -> RefKind {
        match p {
            ParamKind::Entidade | ParamKind::EntidadeOuVetor => RefKind::Entidade,
            ParamKind::Regiao => RefKind::Regiao,
            ParamKind::Gatilho => RefKind::Gatilho,
            ParamKind::Objetivo => RefKind::Objetivo,
            ParamKind::Maquina => RefKind::Maquina,
            ParamKind::Tag => RefKind::Tag,
            ParamKind::Material => RefKind::Material,
            ParamKind::Variavel => RefKind::Variavel,
            ParamKind::Item => RefKind::Item,
            ParamKind::Evento => RefKind::Evento,
            ParamKind::Origem => RefKind::Origem,
            ParamKind::Corrida => RefKind::Corrida,
            ParamKind::Texto | ParamKind::Numero | ParamKind::Valor => RefKind::Texto,
        }
    }
}

type Visitante<'a> = dyn FnMut(&str, RefKind, &mut String) + 'a;

struct W<'a, 'b> {
    caminho: Vec<String>,
    f: &'a mut Visitante<'b>,
}

impl W<'_, '_> {
    fn local(&self, campo: &str) -> String {
        let mut s = self.caminho.join(".");
        if !campo.is_empty() {
            if !s.is_empty() {
                s.push('.');
            }
            s.push_str(campo);
        }
        s
    }

    fn s(&mut self, campo: &str, kind: RefKind, v: &mut String) {
        let l = self.local(campo);
        (self.f)(&l, kind, v);
    }

    fn o(&mut self, campo: &str, kind: RefKind, v: &mut Option<String>) {
        if let Some(x) = v {
            self.s(campo, kind, x);
        }
    }

    fn em<R>(&mut self, seg: String, g: impl FnOnce(&mut Self) -> R) -> R {
        self.caminho.push(seg);
        let r = g(self);
        self.caminho.pop();
        r
    }

    fn efeitos(&mut self, campo: &str, lista: &mut [Effect]) {
        for (i, e) in lista.iter_mut().enumerate() {
            self.em(format!("{campo}[{i}]"), |w| w.efeito(e));
        }
    }

    fn saida(&mut self, s: &mut Saida) {
        self.o("camera", RefKind::Camera, &mut s.camera);
        self.o("dialogo", RefKind::Dialogo, &mut s.dialogo);
        self.o("roteiro", RefKind::Roteiro, &mut s.roteiro);
        self.o("tela", RefKind::Tela, &mut s.tela);
        self.o("proxima", RefKind::Caminho, &mut s.proxima);
        self.o("musica", RefKind::EstadoMusica, &mut s.musica);
        self.efeitos("efeitos", &mut s.efeitos);
    }

    fn modelo(&mut self, m: &mut Modelo) {
        match m {
            Modelo::Prefab { caminho, .. } => self.s("modelo.caminho", RefKind::Caminho, caminho),
            Modelo::Entidade { id } => self.s("modelo.id", RefKind::Entidade, id),
        }
    }

    fn efeito(&mut self, e: &mut Effect) {
        use RefKind as K;
        match e {
            Effect::DefinirVar { nome, .. }
            | Effect::SomarVar { nome, .. }
            | Effect::ApagarVar { nome } => self.s("nome", K::Variavel, nome),
            Effect::DarItem { entidade, item, .. } | Effect::TirarItem { entidade, item, .. } => {
                self.s("entidade", K::Entidade, entidade);
                self.s("item", K::Item, item);
            }
            Effect::Evento {
                tipo, origem, alvo, ..
            } => {
                self.s("tipo", K::Evento, tipo);
                self.s("origem", K::Origem, origem);
                self.s("alvo", K::Origem, alvo);
            }
            Effect::IniciarDialogo { id } => self.s("id", K::Dialogo, id),
            Effect::EncerrarDialogo => {}
            Effect::IniciarRoteiro { id } | Effect::PararRoteiro { id } => {
                self.s("id", K::Roteiro, id)
            }
            Effect::Camera { id, .. } => self.s("id", K::Camera, id),
            Effect::Cena { .. } => {}
            Effect::Spawnar { spawn } => self.s("spawn", K::Spawn, spawn),
            Effect::Criar { id, modelo, .. } => {
                self.s("id", K::Entidade, id);
                self.modelo(modelo);
            }
            Effect::Remover { entidade }
            | Effect::Esconder { entidade }
            | Effect::Mostrar { entidade }
            | Effect::Mover { entidade, .. }
            | Effect::Matar { entidade }
            | Effect::Dano { entidade, .. }
            | Effect::Empurrar { entidade, .. }
            | Effect::Invulneravel { entidade, .. }
            | Effect::Emitir { entidade, .. }
            | Effect::Deslizar { entidade, .. }
            | Effect::Amassar { entidade, .. }
            | Effect::Reparar { entidade, .. }
            | Effect::SoltarParte { entidade, .. }
            | Effect::Sujar { entidade, .. }
            | Effect::Limpar { entidade, .. }
            | Effect::Molhar { entidade, .. }
            | Effect::Secar { entidade, .. }
            | Effect::Alertar { entidade, .. }
            | Effect::Curar { entidade, .. } => self.s("entidade", K::Entidade, entidade),
            Effect::MostrarTela { tela, .. } | Effect::EsconderTela { tela } => {
                self.s("tela", K::Tela, tela)
            }
            Effect::Checkpoint { id } => self.s("id", K::Checkpoint, id),
            Effect::Vencer { motivo, saida } | Effect::Perder { motivo, saida } => {
                self.s("motivo", K::Texto, motivo);
                self.em("saida".into(), |w| w.saida(saida));
            }
            Effect::Falar {
                falante,
                texto,
                ouvinte,
                audio,
                ..
            } => {
                self.s("falante", K::Entidade, falante);
                self.s("texto", K::Texto, texto);
                self.s("ouvinte", K::Entidade, ouvinte);
                self.o("audio", K::Audio, audio);
            }
            Effect::Animar {
                entidade, clipe, ..
            } => {
                self.s("entidade", K::Entidade, entidade);
                self.s("clipe", K::Clipe, clipe);
            }
            Effect::Expressao {
                entidade,
                expressao,
                ..
            } => {
                self.s("entidade", K::Entidade, entidade);
                self.s("expressao", K::Expressao, expressao);
            }
            Effect::Musica { estado } => self.o("estado", K::EstadoMusica, estado),
            Effect::ConcluirObjetivo { id } | Effect::FalharObjetivo { id } => {
                self.s("id", K::Objetivo, id)
            }
            Effect::AtivarGatilho { id, .. } => self.s("id", K::Gatilho, id),
            Effect::IrPara { maquina, estado } => {
                self.s("maquina", K::Maquina, maquina);
                self.s("estado", K::EstadoMaquina, estado);
            }
            Effect::Acao { entidade, acao, .. } => {
                self.s("entidade", K::Entidade, entidade);
                self.s("acao", K::Acao, acao);
            }
            Effect::TocarSom { som, entidade, .. } | Effect::PararSom { som, entidade } => {
                self.s("som", K::Som, som);
                self.s("entidade", K::Entidade, entidade);
            }
            Effect::Atacar { entidade, alvo } => {
                self.s("entidade", K::Entidade, entidade);
                self.s("alvo", K::Entidade, alvo);
            }
            Effect::Ferir {
                entidade, autor, ..
            } => {
                self.s("entidade", K::Entidade, entidade);
                self.s("autor", K::Entidade, autor);
            }
            Effect::AplicarEstado {
                entidade, estado, ..
            }
            | Effect::TirarEstado { entidade, estado } => {
                self.s("entidade", K::Entidade, entidade);
                self.s("estado", K::EstadoPassageiro, estado);
            }
            Effect::Turbo { entidade, .. } => self.s("entidade", K::Entidade, entidade),
            Effect::Tremer { .. } => {}
            Effect::TirarParticulas { regiao, material } => {
                self.s("regiao", K::Regiao, regiao);
                self.s("material", K::Material, material);
            }
            Effect::Equipar { entidade, arma } => {
                self.s("entidade", K::Entidade, entidade);
                self.s("arma", K::Arma, arma);
            }
            Effect::Explodir {
                entidade, explosao, ..
            } => {
                self.s("entidade", K::Entidade, entidade);
                self.o("explosao.som", K::Som, &mut explosao.som);
            }
            Effect::Repor { necessidade, .. } => self.s("necessidade", K::Necessidade, necessidade),
            Effect::Largar { corrida } => self.s("corrida", K::Corrida, corrida),
            Effect::EmitirParticulas { material, .. } => self.s("material", K::Material, material),
            Effect::Aquecer { regiao, .. } => self.s("regiao", K::Regiao, regiao),
            Effect::Se {
                condicao,
                entao,
                senao,
            } => {
                self.s("condicao", K::Condicao, condicao);
                self.efeitos("entao", entao);
                self.efeitos("senao", senao);
            }
        }
    }

    fn final_(&mut self, campo: &str, lista: &mut [Final], tipo: TipoElemento) {
        for (i, f) in lista.iter_mut().enumerate() {
            let seg = format!("{campo}[{i}] '{}'", f.id);
            self.em(seg, |w| {
                w.s("id", RefKind::Declaracao(tipo), &mut f.id);
                w.s("titulo", RefKind::Texto, &mut f.titulo);
                for (k, c) in f.condicoes.iter_mut().enumerate() {
                    w.s(&format!("condicoes[{k}]"), RefKind::Condicao, c);
                }
                w.em("saida".into(), |w| w.saida(&mut f.saida));
            });
        }
    }

    fn regras(&mut self, r: &mut GameRules) {
        use RefKind as K;
        use TipoElemento as T;
        self.o("jogador", K::Entidade, &mut r.jogador);
        for (i, g) in r.gatilhos.iter_mut().enumerate() {
            let seg = format!("gatilhos[{i}] '{}'", g.id);
            self.em(seg, |w| {
                w.s("id", K::Declaracao(T::Gatilho), &mut g.id);
                w.s("nome", K::Texto, &mut g.nome);
                w.o("seguir", K::Entidade, &mut g.seguir);
                for t in g.filtro.tags.iter_mut() {
                    w.s("filtro.tags", K::Tag, t);
                }
                for e in g.filtro.entidades.iter_mut() {
                    w.s("filtro.entidades", K::Entidade, e);
                }
                w.o("se", K::Condicao, &mut g.se);
                w.efeitos("ao_entrar", &mut g.ao_entrar);
                w.efeitos("ao_sair", &mut g.ao_sair);
                if let Some(p) = &mut g.ao_permanecer {
                    w.efeitos("ao_permanecer.efeitos", &mut p.efeitos);
                }
                w.o("condicao", K::Condicao, &mut g.condicao);
                w.efeitos("ao_condicao", &mut g.ao_condicao);
            });
        }
        for (i, s) in r.spawns.iter_mut().enumerate() {
            let seg = format!("spawns[{i}] '{}'", s.id);
            self.em(seg, |w| {
                w.s("id", K::Declaracao(T::Spawn), &mut s.id);
                w.modelo(&mut s.modelo);
                w.o("condicao", K::Condicao, &mut s.condicao);
                for t in s.tags.iter_mut() {
                    w.s("tags", K::Tag, t);
                }
                w.efeitos("ao_spawnar", &mut s.ao_spawnar);
            });
        }
        for (i, c) in r.checkpoints.iter_mut().enumerate() {
            let seg = format!("checkpoints[{i}] '{}'", c.id);
            self.em(seg, |w| {
                w.s("id", K::Declaracao(T::Checkpoint), &mut c.id);
                w.s("nome", K::Texto, &mut c.nome);
                w.o("condicao", K::Condicao, &mut c.condicao);
                w.efeitos("efeitos", &mut c.efeitos);
            });
        }
        for (i, o) in r.objetivos.iter_mut().enumerate() {
            let seg = format!("objetivos[{i}] '{}'", o.id);
            self.em(seg, |w| {
                w.s("id", K::Declaracao(T::Objetivo), &mut o.id);
                w.s("titulo", K::Texto, &mut o.titulo);
                w.s("descricao", K::Texto, &mut o.descricao);
                for d in o.depende_de.iter_mut() {
                    w.s("depende_de", K::Objetivo, d);
                }
                w.o("concluir", K::Condicao, &mut o.concluir);
                w.o("falhar", K::Condicao, &mut o.falhar);
                w.efeitos("ao_ativar", &mut o.ao_ativar);
                w.efeitos("ao_concluir", &mut o.ao_concluir);
                w.efeitos("ao_falhar", &mut o.ao_falhar);
            });
        }
        self.final_("vitoria", &mut r.vitoria, T::Vitoria);
        self.final_("derrota", &mut r.derrota, T::Derrota);
        for (i, ro) in r.roteiros.iter_mut().enumerate() {
            let seg = format!("roteiros[{i}] '{}'", ro.id);
            self.em(seg, |w| {
                w.s("id", K::Declaracao(T::Roteiro), &mut ro.id);
                w.s("nome", K::Texto, &mut ro.nome);
                w.o("iniciar_quando", K::Condicao, &mut ro.iniciar_quando);
                for (fi, fx) in ro.faixas.iter_mut().enumerate() {
                    for (ci, ch) in fx.chaves.iter_mut().enumerate() {
                        w.em(format!("faixas[{fi}].chaves[{ci}]"), |w| {
                            match &mut ch.acao {
                                AcaoRoteiro::Camera { camera, .. } => {
                                    w.s("camera", K::Camera, camera)
                                }
                                AcaoRoteiro::Fala {
                                    falante,
                                    texto,
                                    audio,
                                    ouvinte,
                                    ..
                                } => {
                                    w.s("falante", K::Entidade, falante);
                                    w.s("texto", K::Texto, texto);
                                    w.o("audio", K::Audio, audio);
                                    w.s("ouvinte", K::Entidade, ouvinte);
                                }
                                AcaoRoteiro::Animacao {
                                    entidade, clipe, ..
                                } => {
                                    w.s("entidade", K::Entidade, entidade);
                                    w.s("clipe", K::Clipe, clipe);
                                }
                                AcaoRoteiro::Expressao {
                                    entidade,
                                    expressao,
                                    ..
                                } => {
                                    w.s("entidade", K::Entidade, entidade);
                                    w.s("expressao", K::Expressao, expressao);
                                }
                                AcaoRoteiro::Evento { tipo, alvo, .. } => {
                                    w.s("tipo", K::Evento, tipo);
                                    w.s("alvo", K::Origem, alvo);
                                }
                                AcaoRoteiro::Variavel { nome, .. } => {
                                    w.s("nome", K::Variavel, nome)
                                }
                                AcaoRoteiro::Esperar { condicao, .. } => {
                                    w.s("condicao", K::Condicao, condicao)
                                }
                                AcaoRoteiro::Efeitos { efeitos } => w.efeitos("efeitos", efeitos),
                            }
                        });
                    }
                }
                w.efeitos("ao_terminar", &mut ro.ao_terminar);
            });
        }
        for (i, m) in r.maquinas.iter_mut().enumerate() {
            let seg = format!("maquinas[{i}] '{}'", m.id);
            self.em(seg, |w| {
                w.s("id", K::Declaracao(T::Maquina), &mut m.id);
                w.s("inicial", K::EstadoMaquina, &mut m.inicial);
                for (ei, e) in m.estados.iter_mut().enumerate() {
                    let seg = format!("estados[{ei}] '{}'", e.id);
                    w.em(seg, |w| {
                        w.s("id", K::EstadoMaquina, &mut e.id);
                        w.efeitos("ao_entrar", &mut e.ao_entrar);
                        w.efeitos("ao_sair", &mut e.ao_sair);
                        for (ti, t) in e.transicoes.iter_mut().enumerate() {
                            w.em(format!("transicoes[{ti}]"), |w| {
                                w.s("para", K::EstadoMaquina, &mut t.para);
                                w.o("condicao", K::Condicao, &mut t.condicao);
                                w.o("evento", K::Evento, &mut t.evento);
                                w.o("de", K::Origem, &mut t.de);
                                w.efeitos("efeitos", &mut t.efeitos);
                            });
                        }
                    });
                }
            });
        }
        for (i, it) in r.interacoes.iter_mut().enumerate() {
            let seg = format!("interacoes[{i}] '{}'", it.id);
            self.em(seg, |w| {
                w.s("id", K::Declaracao(T::Interacao), &mut it.id);
                if let TipoInteracao::Personalizada(s) = &mut it.tipo {
                    w.s("tipo", K::Texto, s);
                }
                w.s("rotulo", K::Texto, &mut it.rotulo);
                w.o("entidade", K::Entidade, &mut it.entidade);
                w.o("tag", K::Tag, &mut it.tag);
                for t in it.ator.tags.iter_mut() {
                    w.s("ator.tags", K::Tag, t);
                }
                for e in it.ator.entidades.iter_mut() {
                    w.s("ator.entidades", K::Entidade, e);
                }
                w.o("condicao", K::Condicao, &mut it.condicao);
                w.efeitos("efeitos", &mut it.efeitos);
            });
        }
        for (i, d) in r.dialogos.iter_mut().enumerate() {
            let seg = format!("dialogos[{i}] '{}'", d.id);
            self.em(seg, |w| {
                w.s("id", K::Declaracao(T::Dialogo), &mut d.id);
                w.s("inicio", K::NoDialogo, &mut d.inicio);
                for (ni, n) in d.nos.iter_mut().enumerate() {
                    let seg = format!("nos[{ni}] '{}'", n.id);
                    w.em(seg, |w| {
                        w.s("id", K::NoDialogo, &mut n.id);
                        w.s("falante", K::Entidade, &mut n.falante);
                        w.s("texto", K::Texto, &mut n.texto);
                        w.s("ouvinte", K::Entidade, &mut n.ouvinte);
                        w.o("audio", K::Audio, &mut n.audio);
                        w.o("expressao", K::Expressao, &mut n.expressao);
                        w.o("animacao", K::Clipe, &mut n.animacao);
                        w.o("condicao", K::Condicao, &mut n.condicao);
                        w.efeitos("efeitos", &mut n.efeitos);
                        w.o("proximo", K::NoDialogo, &mut n.proximo);
                        for (oi, op) in n.opcoes.iter_mut().enumerate() {
                            w.em(format!("opcoes[{oi}]"), |w| {
                                w.s("texto", K::Texto, &mut op.texto);
                                w.o("condicao", K::Condicao, &mut op.condicao);
                                w.efeitos("efeitos", &mut op.efeitos);
                                w.o("proximo", K::NoDialogo, &mut op.proximo);
                            });
                        }
                    });
                }
                w.efeitos("ao_terminar", &mut d.ao_terminar);
            });
        }
        for (i, it) in r.itens.iter_mut().enumerate() {
            let seg = format!("itens[{i}] '{}'", it.id);
            self.em(seg, |w| {
                w.s("id", K::Item, &mut it.id);
                w.s("nome", K::Texto, &mut it.nome);
                w.s("descricao", K::Texto, &mut it.descricao);
            });
        }
        for (ent, pilhas) in r.inventarios.iter_mut() {
            let seg = format!("inventarios['{ent}']");
            self.em(seg, |w| {
                for p in pilhas.iter_mut() {
                    w.s("item", K::Item, &mut p.item);
                }
            });
        }
        self.s("musica.padrao", K::EstadoMusica, &mut r.musica.padrao);
        for (i, m) in r.musica.regras.iter_mut().enumerate() {
            self.em(format!("musica.regras[{i}]"), |w| {
                w.s("estado", K::EstadoMusica, &mut m.estado);
                w.s("condicao", K::Condicao, &mut m.condicao);
            });
        }
        for (i, rg) in r.regras.iter_mut().enumerate() {
            let seg = format!("regras[{i}] '{}'", rg.id);
            self.em(seg, |w| {
                w.s("id", K::Declaracao(T::Regra), &mut rg.id);
                w.o("quando", K::Condicao, &mut rg.quando);
                w.o("evento", K::Evento, &mut rg.evento);
                w.o("de", K::Origem, &mut rg.de);
                w.efeitos("efeitos", &mut rg.efeitos);
            });
        }
        for (i, m) in r.movimento.iter_mut().enumerate() {
            self.em(format!("movimento[{i}]"), |w| {
                w.o("entidade", K::Entidade, &mut m.entidade);
                w.o("tag", K::Tag, &mut m.tag);
                w.s("acao", K::Acao, &mut m.acao);
                w.s("correr", K::Acao, &mut m.correr);
            });
        }
        for e in r.escondidas.iter_mut() {
            self.s("escondidas", K::Entidade, e);
        }
        self.jogabilidade(r);
    }
}

impl W<'_, '_> {
    fn pilhas(&mut self, campo: &str, v: &mut [super::Pilha]) {
        for p in v {
            self.s(campo, RefKind::Item, &mut p.item);
        }
    }

    fn quem(&mut self, entidade: &mut Option<String>, tag: &mut Option<String>) {
        self.o("entidade", RefKind::Entidade, entidade);
        self.o("tag", RefKind::Tag, tag);
    }

    fn jogabilidade(&mut self, r: &mut GameRules) {
        use RefKind as K;
        use TipoElemento as T;
        for (i, x) in r.sons.iter_mut().enumerate() {
            self.em(format!("sons[{i}] '{}'", x.id), |w| {
                w.s("id", K::Texto, &mut x.id);
                for a in x.arquivos.iter_mut() {
                    w.s("arquivos", K::Audio, a);
                }
            });
        }
        for (i, x) in r.armas.iter_mut().enumerate() {
            self.em(format!("armas[{i}] '{}'", x.id), |w| {
                w.s("id", K::Texto, &mut x.id);
                w.s("nome", K::Texto, &mut x.nome);
                w.o("item", K::Item, &mut x.item);
                if let ModoArma::Projetil { projetil, .. } = &mut x.modo {
                    w.s("modo.projetil", K::Projetil, projetil);
                }
                if let Some(m) = &mut x.municao {
                    w.s("municao.item", K::Item, &mut m.item);
                }
                if let Some(m) = &mut x.modelo {
                    w.modelo(m);
                }
                if let Some(v) = &mut x.visao_em_primeira_pessoa {
                    w.s("visao_em_primeira_pessoa.modelo", K::Caminho, &mut v.modelo);
                }
                w.s("clipe", K::Clipe, &mut x.clipe);
                w.s("clipe_recarga", K::Clipe, &mut x.clipe_recarga);
                w.o("som", K::Som, &mut x.som);
                w.o("som_acerto", K::Som, &mut x.som_acerto);
                w.o("som_recarga", K::Som, &mut x.som_recarga);
                w.o("som_vazia", K::Som, &mut x.som_vazia);
            });
        }
        for (i, x) in r.projeteis.iter_mut().enumerate() {
            self.em(format!("projeteis[{i}] '{}'", x.id), |w| {
                w.s("id", K::Texto, &mut x.id);
                if let Some(m) = &mut x.modelo {
                    w.modelo(m);
                }
                if let Some(e) = &mut x.explosao {
                    w.o("explosao.som", K::Som, &mut e.som);
                }
            });
        }
        for (i, x) in r.combatentes.iter_mut().enumerate() {
            self.em(format!("combatentes[{i}] '{}'", x.id), |w| {
                w.s("id", K::Declaracao(T::Combatente), &mut x.id);
                w.quem(&mut x.entidade, &mut x.tag);
                for a in x.armas.iter_mut() {
                    w.s("armas", K::Arma, a);
                }
                w.pilhas("saque", &mut x.saque);
                if let Some(d) = &mut x.defesa {
                    w.o("defesa.som", K::Som, &mut d.som);
                    w.o("defesa.som_aparar", K::Som, &mut d.som_aparar);
                }
                if let Some(e) = &mut x.esquiva {
                    w.s("esquiva.clipe", K::Clipe, &mut e.clipe);
                    w.o("esquiva.som", K::Som, &mut e.som);
                }
            });
        }
        for (i, x) in r.inimigos.iter_mut().enumerate() {
            self.em(format!("inimigos[{i}] '{}'", x.id), |w| {
                w.s("id", K::Declaracao(T::Inimigo), &mut x.id);
                w.quem(&mut x.entidade, &mut x.tag);
                w.s("alvo", K::Tag, &mut x.alvo);
                for f in x.fases.iter_mut() {
                    w.o("fases.arma", K::Arma, &mut f.arma);
                }
            });
        }
        for (i, x) in r.usos.iter_mut().enumerate() {
            self.em(format!("usos[{i}] '{}'", x.item), |w| {
                w.s("item", K::Item, &mut x.item);
                w.o("condicao", K::Condicao, &mut x.condicao);
            });
        }
        for (i, x) in r.receitas.iter_mut().enumerate() {
            self.em(format!("receitas[{i}] '{}'", x.id), |w| {
                w.s("id", K::Texto, &mut x.id);
                w.s("nome", K::Texto, &mut x.nome);
                w.pilhas("gasta", &mut x.gasta);
                w.pilhas("produz", &mut x.produz);
                w.o("estacao", K::Tag, &mut x.estacao);
                w.o("condicao", K::Condicao, &mut x.condicao);
            });
        }
        for (i, x) in r.lojas.iter_mut().enumerate() {
            self.em(format!("lojas[{i}] '{}'", x.id), |w| {
                w.s("id", K::Declaracao(T::Loja), &mut x.id);
                w.s("nome", K::Texto, &mut x.nome);
                w.s("moeda", K::Item, &mut x.moeda);
                w.o("entidade", K::Entidade, &mut x.entidade);
                for f in x.ofertas.iter_mut() {
                    w.s("ofertas.item", K::Item, &mut f.item);
                }
            });
        }
        for (i, x) in r.construcoes.iter_mut().enumerate() {
            self.em(format!("construcoes[{i}] '{}'", x.id), |w| {
                w.s("id", K::Declaracao(T::Construcao), &mut x.id);
                w.s("nome", K::Texto, &mut x.nome);
                w.modelo(&mut x.modelo);
                w.pilhas("gasta", &mut x.gasta);
            });
        }
        for (i, x) in r.necessidades.iter_mut().enumerate() {
            self.em(format!("necessidades[{i}] '{}'", x.id), |w| {
                w.s("id", K::Texto, &mut x.id);
                w.s("nome", K::Texto, &mut x.nome);
                w.s("entidade", K::Entidade, &mut x.entidade);
                w.o("condicao", K::Condicao, &mut x.condicao);
            });
        }
        for (i, x) in r.corridas.iter_mut().enumerate() {
            self.em(format!("corridas[{i}] '{}'", x.id), |w| {
                w.s("id", K::Declaracao(T::Corrida), &mut x.id);
                for c in x.corredores.iter_mut() {
                    w.s("corredores", K::Entidade, c);
                }
                for a in x.adversarios.iter_mut() {
                    w.s("adversarios.entidade", K::Entidade, &mut a.entidade);
                }
            });
        }
        for (i, x) in r.sensores.iter_mut().enumerate() {
            self.em(format!("sensores[{i}] '{}'", x.id), |w| {
                w.s("id", K::Declaracao(T::Sensor), &mut x.id);
                w.s("material", K::Material, &mut x.material);
            });
        }
        for (i, x) in r.estados.iter_mut().enumerate() {
            self.em(format!("estados[{i}] '{}'", x.id), |w| {
                w.s("id", K::Texto, &mut x.id);
                w.s("nome", K::Texto, &mut x.nome);
            });
        }
        for (i, x) in r.coletaveis.iter_mut().enumerate() {
            self.em(format!("coletaveis[{i}] '{}'", x.id), |w| {
                w.s("id", K::Declaracao(T::Coletavel), &mut x.id);
                w.s("tag", K::Tag, &mut x.tag);
                w.o("condicao", K::Condicao, &mut x.condicao);
                w.pilhas("da", &mut x.da);
                w.o("som", K::Som, &mut x.som);
            });
        }
        for (i, x) in r.trocas_calor.iter_mut().enumerate() {
            self.em(format!("trocas_calor[{i}] '{}'", x.id), |w| {
                w.s("id", K::Texto, &mut x.id);
                w.s("frio", K::Material, &mut x.frio);
                for q in &mut x.quentes {
                    w.s("quentes", K::Material, q);
                }
            });
        }
        for som in r.passos.sons.values_mut() {
            self.s("passos.sons", K::Som, som);
        }
        for (local, lista) in listas_mut(r) {
            self.efeitos(&local, lista);
        }
    }
}

/// Listas de efeitos das regras de jogabilidade, com o local de cada uma.
fn listas_mut(r: &mut GameRules) -> Vec<(String, &mut Vec<Effect>)> {
    let mut v: Vec<(String, &mut Vec<Effect>)> = Vec::new();
    for x in r.armas.iter_mut() {
        v.push((format!("armas['{}'].ao_atacar", x.id), &mut x.ao_atacar));
        v.push((format!("armas['{}'].ao_acertar", x.id), &mut x.ao_acertar));
    }
    for x in r.projeteis.iter_mut() {
        v.push((
            format!("projeteis['{}'].ao_acertar", x.id),
            &mut x.ao_acertar,
        ));
    }
    for x in r.combatentes.iter_mut() {
        v.push((
            format!("combatentes['{}'].ao_sofrer", x.id),
            &mut x.ao_sofrer,
        ));
        v.push((
            format!("combatentes['{}'].ao_morrer", x.id),
            &mut x.ao_morrer,
        ));
    }
    for x in r.inimigos.iter_mut() {
        v.push((
            format!("inimigos['{}'].ao_perceber", x.id),
            &mut x.ao_perceber,
        ));
        for (k, f) in x.fases.iter_mut().enumerate() {
            let local = format!("inimigos['{}'].fases[{k}].ao_entrar", x.id);
            v.push((local, &mut f.ao_entrar));
        }
    }
    for x in r.usos.iter_mut() {
        v.push((format!("usos['{}'].efeitos", x.item), &mut x.efeitos));
    }
    for x in r.construcoes.iter_mut() {
        let local = format!("construcoes['{}'].ao_construir", x.id);
        v.push((local, &mut x.ao_construir));
    }
    for x in r.necessidades.iter_mut() {
        v.push((
            format!("necessidades['{}'].ao_zerar", x.id),
            &mut x.ao_zerar,
        ));
    }
    for x in r.corridas.iter_mut() {
        v.push((format!("corridas['{}'].ao_largar", x.id), &mut x.ao_largar));
        let local = format!("corridas['{}'].ao_completar_volta", x.id);
        v.push((local, &mut x.ao_completar_volta));
        v.push((format!("corridas['{}'].ao_chegar", x.id), &mut x.ao_chegar));
    }
    for x in r.sensores.iter_mut() {
        v.push((format!("sensores['{}'].ao_ativar", x.id), &mut x.ao_ativar));
        let local = format!("sensores['{}'].ao_desativar", x.id);
        v.push((local, &mut x.ao_desativar));
    }
    for x in r.estados.iter_mut() {
        v.push((format!("estados['{}'].ao_comecar", x.id), &mut x.ao_comecar));
        v.push((
            format!("estados['{}'].ao_terminar", x.id),
            &mut x.ao_terminar,
        ));
    }
    for x in r.coletaveis.iter_mut() {
        v.push((format!("coletaveis['{}'].efeitos", x.id), &mut x.efeitos));
    }
    v.push(("ciclo.ao_amanhecer".into(), &mut r.ciclo.ao_amanhecer));
    v.push(("ciclo.ao_anoitecer".into(), &mut r.ciclo.ao_anoitecer));
    v
}

/// Efeitos de primeiro nível das regras de jogabilidade.
pub(crate) fn efeitos_de_jogabilidade(r: &GameRules) -> Vec<Effect> {
    listas_mut(&mut r.clone())
        .into_iter()
        .flat_map(|(_, l)| std::mem::take(l))
        .collect()
}

impl GameRules {
    /// Visita todos os textos com o local (`gatilhos[0] 'chegada'.ao_entrar[1].entidade`) e o
    /// que nomeiam; o visitante pode trocá-los. Chaves de mapas (variáveis, inventários) não
    /// passam por aqui.
    pub fn visit_refs(&mut self, f: &mut dyn FnMut(&str, RefKind, &mut String)) {
        let mut w = W {
            caminho: Vec::new(),
            f,
        };
        w.regras(self);
    }
}

impl Elemento {
    /// Visita os textos de um elemento solto (operações de jogo).
    pub fn visit_refs(&mut self, f: &mut dyn FnMut(&str, RefKind, &mut String)) {
        let mut r = GameRules::default();
        self.clone().inserir_em(&mut r);
        r.visit_refs(f);
        if let Some(e) = Elemento::primeiro_de(&r) {
            *self = e;
        }
    }
}

/// Junta todos os efeitos de primeiro nível (os aninhados vêm com [`Effect::walk`]).
pub(crate) fn colher_efeitos(r: &GameRules, out: &mut Vec<Effect>) {
    let mut ext = |l: &[Effect]| out.extend(l.iter().cloned());
    for g in &r.gatilhos {
        ext(&g.ao_entrar);
        ext(&g.ao_sair);
        ext(&g.ao_condicao);
        if let Some(p) = &g.ao_permanecer {
            ext(&p.efeitos);
        }
    }
    for s in &r.spawns {
        ext(&s.ao_spawnar);
    }
    for c in &r.checkpoints {
        ext(&c.efeitos);
    }
    for o in &r.objetivos {
        ext(&o.ao_ativar);
        ext(&o.ao_concluir);
        ext(&o.ao_falhar);
    }
    for f in r.vitoria.iter().chain(r.derrota.iter()) {
        ext(&f.saida.efeitos);
    }
    for ro in &r.roteiros {
        for fx in &ro.faixas {
            for ch in &fx.chaves {
                if let AcaoRoteiro::Efeitos { efeitos } = &ch.acao {
                    ext(efeitos);
                }
            }
        }
        ext(&ro.ao_terminar);
    }
    for m in &r.maquinas {
        for e in &m.estados {
            ext(&e.ao_entrar);
            ext(&e.ao_sair);
            for t in &e.transicoes {
                ext(&t.efeitos);
            }
        }
    }
    for it in &r.interacoes {
        ext(&it.efeitos);
    }
    for d in &r.dialogos {
        for n in &d.nos {
            ext(&n.efeitos);
            for o in &n.opcoes {
                ext(&o.efeitos);
            }
        }
        ext(&d.ao_terminar);
    }
    for rg in &r.regras {
        ext(&rg.efeitos);
    }
    for (_, l) in listas_mut(&mut r.clone()) {
        ext(l);
    }
}

fn efeitos_mut(lista: &mut [Effect], f: &mut dyn FnMut(&mut Effect)) {
    for e in lista.iter_mut() {
        f(e);
        match e {
            Effect::Se { entao, senao, .. } => {
                efeitos_mut(entao, f);
                efeitos_mut(senao, f);
            }
            Effect::Vencer { saida, .. } | Effect::Perder { saida, .. } => {
                efeitos_mut(&mut saida.efeitos, f)
            }
            _ => {}
        }
    }
}

/// Visita todos os efeitos, mutáveis (inclusive aninhados).
pub(crate) fn visitar_efeitos_mut(r: &mut GameRules, f: &mut dyn FnMut(&mut Effect)) {
    for g in r.gatilhos.iter_mut() {
        efeitos_mut(&mut g.ao_entrar, f);
        efeitos_mut(&mut g.ao_sair, f);
        efeitos_mut(&mut g.ao_condicao, f);
        if let Some(p) = &mut g.ao_permanecer {
            efeitos_mut(&mut p.efeitos, f);
        }
    }
    for s in r.spawns.iter_mut() {
        efeitos_mut(&mut s.ao_spawnar, f);
    }
    for c in r.checkpoints.iter_mut() {
        efeitos_mut(&mut c.efeitos, f);
    }
    for o in r.objetivos.iter_mut() {
        efeitos_mut(&mut o.ao_ativar, f);
        efeitos_mut(&mut o.ao_concluir, f);
        efeitos_mut(&mut o.ao_falhar, f);
    }
    for fi in r.vitoria.iter_mut().chain(r.derrota.iter_mut()) {
        efeitos_mut(&mut fi.saida.efeitos, f);
    }
    for ro in r.roteiros.iter_mut() {
        for fx in ro.faixas.iter_mut() {
            for ch in fx.chaves.iter_mut() {
                if let AcaoRoteiro::Efeitos { efeitos } = &mut ch.acao {
                    efeitos_mut(efeitos, f);
                }
            }
        }
        efeitos_mut(&mut ro.ao_terminar, f);
    }
    for m in r.maquinas.iter_mut() {
        for e in m.estados.iter_mut() {
            efeitos_mut(&mut e.ao_entrar, f);
            efeitos_mut(&mut e.ao_sair, f);
            for t in e.transicoes.iter_mut() {
                efeitos_mut(&mut t.efeitos, f);
            }
        }
    }
    for it in r.interacoes.iter_mut() {
        efeitos_mut(&mut it.efeitos, f);
    }
    for d in r.dialogos.iter_mut() {
        for n in d.nos.iter_mut() {
            efeitos_mut(&mut n.efeitos, f);
            for o in n.opcoes.iter_mut() {
                efeitos_mut(&mut o.efeitos, f);
            }
        }
        efeitos_mut(&mut d.ao_terminar, f);
    }
    for rg in r.regras.iter_mut() {
        efeitos_mut(&mut rg.efeitos, f);
    }
    for (_, l) in listas_mut(r) {
        efeitos_mut(l, f);
    }
}

/// Prefixa um id local (`porta` → `casa1/porta`); `/x` vira `x` (global) e `@...` fica.
pub(crate) fn prefixar(s: &mut String, prefixo: &str) {
    if s.is_empty() || s.starts_with('@') {
        return;
    }
    if let Some(global) = s.strip_prefix('/') {
        *s = global.to_string();
        return;
    }
    *s = format!("{prefixo}{}{s}", world::scene::ID_SEPARATOR);
}

/// Texto de um valor de parâmetro dentro de outro texto.
fn texto_param(v: &Value) -> String {
    match v {
        Value::Text(t) => t.clone(),
        outro => outro.to_string(),
    }
}

/// Troca `${nome}` pelos parâmetros da instância (`${id}` = id da instância, mesmo sem
/// parâmetros). Parâmetros desconhecidos ficam como estão.
fn substituir(s: &mut String, prefixo: &str, params: &ValueMap) {
    if !s.contains("${") {
        return;
    }
    let mut out = String::with_capacity(s.len());
    let mut resto = s.as_str();
    while let Some(i) = resto.find("${") {
        out.push_str(&resto[..i]);
        let depois = &resto[i + 2..];
        match depois.find('}') {
            Some(j) => {
                let nome = &depois[..j];
                match params.get(nome) {
                    Some(v) => out.push_str(&texto_param(v)),
                    None if nome == "id" => out.push_str(prefixo),
                    None => {
                        out.push_str("${");
                        out.push_str(nome);
                        out.push('}');
                    }
                }
                resto = &depois[j + 1..];
            }
            None => {
                out.push_str(&resto[i..]);
                resto = "";
            }
        }
    }
    out.push_str(resto);
    *s = out;
}

/// Troca `${nome}` dentro de um valor: um texto que é só `${nome}` vira o próprio valor do
/// parâmetro (número, booleano, vetor...); os demais textos recebem a substituição.
fn substituir_valor(v: &mut Value, prefixo: &str, params: &ValueMap) {
    v.visit_texts_mut(&mut |t: &str| {
        if !t.contains("${") {
            return None;
        }
        if let Some(nome) = t.strip_prefix("${").and_then(|r| r.strip_suffix('}'))
            && !nome.contains('}')
            && let Some(p) = params.get(nome)
        {
            return Some(p.clone());
        }
        let mut x = t.to_string();
        substituir(&mut x, prefixo, params);
        Some(Value::Text(x))
    });
}

fn substituir_mapa(m: &mut ValueMap, prefixo: &str, params: &ValueMap) {
    *m = std::mem::take(m)
        .into_iter()
        .map(|(mut k, mut v)| {
            substituir(&mut k, prefixo, params);
            substituir_valor(&mut v, prefixo, params);
            (k, v)
        })
        .collect();
}

/// Renomeia ids citados numa condição (literais de parâmetros que nomeiam algo local).
fn reescrever_condicao(s: &mut String, f: &mut dyn FnMut(RefKind, &mut String)) {
    if let Ok(mut e) = cond::parse(s) {
        e.visit_names_mut(&mut |p, nome| f(RefKind::de_param(p), nome));
        *s = e.to_string();
    }
}

/// Instancia a seção de um prefab ou região (sem parâmetros: só `${id}`).
pub(crate) fn instantiate(r: &GameRules, prefixo: &str, t: &Transform) -> GameRules {
    instantiate_params(r, prefixo, t, &ValueMap::new())
}

/// Instancia a seção com os parâmetros resolvidos da instância: `${param}` é trocado em todos
/// os textos (ids, referências, condições, falas, nomes de variável e evento, chaves de mapas)
/// e nos valores (um valor que é só `${param}` vira o valor tipado do parâmetro); depois os ids
/// locais ganham o prefixo e volumes e pontos passam pela transformação.
pub(crate) fn instantiate_params(
    r: &GameRules,
    prefixo: &str,
    t: &Transform,
    params: &ValueMap,
) -> GameRules {
    let mut out = r.clone();
    out.visit_refs(&mut |_, kind, s| {
        substituir(s, prefixo, params);
        match kind {
            RefKind::Condicao => reescrever_condicao(s, &mut |k, nome| {
                if k.eh_local() {
                    prefixar(nome, prefixo);
                }
            }),
            k if k.eh_local() => prefixar(s, prefixo),
            _ => {}
        }
    });
    substituir_mapa(&mut out.variaveis, prefixo, params);
    out.inventarios = std::mem::take(&mut out.inventarios)
        .into_iter()
        .map(|(mut k, v)| {
            substituir(&mut k, prefixo, params);
            prefixar(&mut k, prefixo);
            (k, v)
        })
        .collect::<BTreeMap<_, _>>();
    for s in out.spawns.iter_mut() {
        if let Modelo::Prefab { params: p, .. } = &mut s.modelo {
            substituir_mapa(p, prefixo, params);
        }
    }
    for ro in out.roteiros.iter_mut() {
        for fx in ro.faixas.iter_mut() {
            for ch in fx.chaves.iter_mut() {
                match &mut ch.acao {
                    AcaoRoteiro::Variavel { valor, .. } => substituir_valor(valor, prefixo, params),
                    AcaoRoteiro::Evento { dados, .. } => substituir_mapa(dados, prefixo, params),
                    _ => {}
                }
            }
        }
    }
    visitar_efeitos_mut(&mut out, &mut |e| match e {
        Effect::DefinirVar { valor, .. } => substituir_valor(valor, prefixo, params),
        Effect::Evento { dados, .. } | Effect::MostrarTela { dados, .. } => {
            substituir_mapa(dados, prefixo, params)
        }
        Effect::Criar {
            modelo: Modelo::Prefab { params: p, .. },
            ..
        } => substituir_mapa(p, prefixo, params),
        _ => {}
    });
    let so_giro = Transform {
        translation: glam::Vec3::ZERO,
        rotation: t.rotation,
        scale: t.scale,
    };
    for g in out.gatilhos.iter_mut() {
        g.volume = if g.seguir.is_some() {
            g.volume.transformed(&so_giro)
        } else {
            g.volume.transformed(t)
        };
    }
    for c in out.checkpoints.iter_mut() {
        c.volume = c.volume.transformed(t);
    }
    for x in out.sensores.iter_mut() {
        x.volume = x.volume.transformed(t);
    }
    for x in out.corridas.iter_mut() {
        for p in x.pontos.iter_mut() {
            *p = p.transformed(t);
        }
    }
    for x in out.inimigos.iter_mut() {
        for p in x.patrulha.iter_mut() {
            *p = t.apply(*p);
        }
    }
    for x in out.construcoes.iter_mut() {
        if let Modelo::Prefab { params: p, .. } = &mut x.modelo {
            substituir_mapa(p, prefixo, params);
        }
    }
    let (guinada, _, _) = t.rotation.to_euler(EulerRot::YXZ);
    for s in out.spawns.iter_mut() {
        s.ponto = t.apply(s.ponto);
        s.guinada_graus += guinada.to_degrees();
        let escala = t.scale.abs();
        s.espalhar *= escala.x.max(escala.z);
    }
    visitar_efeitos_mut(&mut out, &mut |e| match e {
        Effect::Mover { ponto, .. }
        | Effect::Criar { ponto, .. }
        | Effect::Deslizar { ponto, .. }
        | Effect::TocarSom {
            ponto: Some(ponto), ..
        } => *ponto = t.apply(*ponto),
        Effect::EmitirParticulas {
            ponto, velocidade, ..
        } => {
            *ponto = t.apply(*ponto);
            *velocidade = t.rotation * *velocidade;
        }
        Effect::Empurrar { velocidade, .. } => *velocidade = t.rotation * *velocidade,
        Effect::Explodir {
            entidade, ponto, ..
        } => {
            *ponto = if entidade.is_empty() {
                t.apply(*ponto)
            } else {
                t.rotation * *ponto
            }
        }
        _ => {}
    });
    out
}

fn com_local(base: &str, lista: &[Effect], out: &mut Vec<(String, Effect)>) {
    for (i, e) in lista.iter().enumerate() {
        let local = format!("{base}[{i}]");
        out.push((local.clone(), e.clone()));
        match e {
            Effect::Se { entao, senao, .. } => {
                com_local(&format!("{local}.entao"), entao, out);
                com_local(&format!("{local}.senao"), senao, out);
            }
            Effect::Vencer { saida, .. } | Effect::Perder { saida, .. } => {
                com_local(&format!("{local}.saida.efeitos"), &saida.efeitos, out);
            }
            _ => {}
        }
    }
}

/// Todos os efeitos (inclusive aninhados) com o local de cada um.
pub(crate) fn efeitos_com_local(r: &GameRules) -> Vec<(String, Effect)> {
    let mut out = Vec::new();
    let o = &mut out;
    for (i, g) in r.gatilhos.iter().enumerate() {
        let b = format!("gatilhos[{i}] '{}'", g.id);
        com_local(&format!("{b}.ao_entrar"), &g.ao_entrar, o);
        com_local(&format!("{b}.ao_sair"), &g.ao_sair, o);
        com_local(&format!("{b}.ao_condicao"), &g.ao_condicao, o);
        if let Some(p) = &g.ao_permanecer {
            com_local(&format!("{b}.ao_permanecer.efeitos"), &p.efeitos, o);
        }
    }
    for (i, s) in r.spawns.iter().enumerate() {
        com_local(
            &format!("spawns[{i}] '{}'.ao_spawnar", s.id),
            &s.ao_spawnar,
            o,
        );
    }
    for (i, c) in r.checkpoints.iter().enumerate() {
        com_local(
            &format!("checkpoints[{i}] '{}'.efeitos", c.id),
            &c.efeitos,
            o,
        );
    }
    for (i, ob) in r.objetivos.iter().enumerate() {
        let b = format!("objetivos[{i}] '{}'", ob.id);
        com_local(&format!("{b}.ao_ativar"), &ob.ao_ativar, o);
        com_local(&format!("{b}.ao_concluir"), &ob.ao_concluir, o);
        com_local(&format!("{b}.ao_falhar"), &ob.ao_falhar, o);
    }
    for (campo, lista) in [("vitoria", &r.vitoria), ("derrota", &r.derrota)] {
        for (i, f) in lista.iter().enumerate() {
            com_local(
                &format!("{campo}[{i}] '{}'.saida.efeitos", f.id),
                &f.saida.efeitos,
                o,
            );
        }
    }
    for (i, ro) in r.roteiros.iter().enumerate() {
        let b = format!("roteiros[{i}] '{}'", ro.id);
        for (fi, fx) in ro.faixas.iter().enumerate() {
            for (ci, ch) in fx.chaves.iter().enumerate() {
                if let AcaoRoteiro::Efeitos { efeitos } = &ch.acao {
                    com_local(
                        &format!("{b}.faixas[{fi}].chaves[{ci}].efeitos"),
                        efeitos,
                        o,
                    );
                }
            }
        }
        com_local(&format!("{b}.ao_terminar"), &ro.ao_terminar, o);
    }
    for (i, m) in r.maquinas.iter().enumerate() {
        for (ei, e) in m.estados.iter().enumerate() {
            let b = format!("maquinas[{i}] '{}'.estados[{ei}] '{}'", m.id, e.id);
            com_local(&format!("{b}.ao_entrar"), &e.ao_entrar, o);
            com_local(&format!("{b}.ao_sair"), &e.ao_sair, o);
            for (ti, t) in e.transicoes.iter().enumerate() {
                com_local(&format!("{b}.transicoes[{ti}].efeitos"), &t.efeitos, o);
            }
        }
    }
    for (i, it) in r.interacoes.iter().enumerate() {
        com_local(
            &format!("interacoes[{i}] '{}'.efeitos", it.id),
            &it.efeitos,
            o,
        );
    }
    for (i, d) in r.dialogos.iter().enumerate() {
        let b = format!("dialogos[{i}] '{}'", d.id);
        for (ni, n) in d.nos.iter().enumerate() {
            com_local(&format!("{b}.nos[{ni}] '{}'.efeitos", n.id), &n.efeitos, o);
            for (oi, op) in n.opcoes.iter().enumerate() {
                com_local(
                    &format!("{b}.nos[{ni}] '{}'.opcoes[{oi}].efeitos", n.id),
                    &op.efeitos,
                    o,
                );
            }
        }
        com_local(&format!("{b}.ao_terminar"), &d.ao_terminar, o);
    }
    for (i, rg) in r.regras.iter().enumerate() {
        com_local(&format!("regras[{i}] '{}'.efeitos", rg.id), &rg.efeitos, o);
    }
    for (local, l) in listas_mut(&mut r.clone()) {
        com_local(&local, l, o);
    }
    out
}
