//! Modelos por função, padrões, consentimento online, downloads e reserva de memória.

use super::{Grpc, ler_modelo, proto};
use crate::erro::{CodigoMotor, ErroMotor};
use crate::tipos::{
    AceitePessoa, Baixaveis, Baixavel, Cabe, ConsentimentoOnline, Contexto, EstadoBaixa,
    EstadoReserva, Funcao, Licenca, ModeloInfo, PedidoReserva, Progresso, ProvedorOnline, Recurso,
    Reserva, Situacao, UsoComercial,
};
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;

/// Espera entre tentativas de refazer uma reserva com o motor fechado.
const REFAZER_RESERVA: Duration = Duration::from_secs(10);

/// Nome da função no contrato.
fn nome(f: Funcao) -> &'static str {
    match f {
        Funcao::Conversa => "texto",
        Funcao::Imagem => "imagem",
        Funcao::Modelo3d => "3d",
        Funcao::Voz => "voz",
        Funcao::Transcricao => "transcricao",
        Funcao::Musica => "musica",
        Funcao::Efeitos => "efeito",
    }
}

fn opcional(s: String) -> Option<String> {
    (!s.is_empty()).then_some(s)
}

/// Ficha de um modelo de geração; `pronto` = baixado, ou com chave no provedor.
fn ficha(f: Funcao, id: String, nome: String, pronto: bool, online: bool) -> ModeloInfo {
    ModeloInfo {
        provedor: online
            .then(|| id.split_once(':').map(|(p, _)| p.to_string()))
            .flatten(),
        id,
        nome,
        funcoes: BTreeSet::from([f]),
        situacao: match (pronto, online) {
            (true, true) => Situacao::Online,
            (true, false) => Situacao::NoDisco,
            _ => Situacao::Ausente,
        },
        online: Some(online),
        ..Default::default()
    }
}

fn com_uso(mut m: ModeloInfo, uso: Option<proto::UsoLocal>) -> ModeloInfo {
    if let Some(u) = uso {
        m.bytes_vram = u.bytes_vram;
        m.bytes_ram = u.bytes_ram;
        m.cabe = match u.cabe.as_str() {
            "agora" => Cabe::Agora,
            "se_liberar" => Cabe::SeLiberar,
            "nao" => Cabe::Nao,
            _ => Cabe::NaoSei,
        };
    }
    m
}

fn com_licenca(mut m: ModeloInfo, licenca: String) -> ModeloInfo {
    m.licenca = opcional(licenca).map(|nome| Licenca {
        nome,
        ..Default::default()
    });
    m
}

impl Grpc {
    /// Modelos de uma função (ou de todas que este motor tem), com o padrão marcado e a licença
    /// completa quando o motor a informa.
    pub(super) async fn listar_modelos(
        &self,
        funcao: Option<Funcao>,
    ) -> Result<Vec<ModeloInfo>, ErroMotor> {
        if self.protocolo_atual() == 0 {
            self.cliente().await?;
        }
        let recursos = Recurso::do_protocolo(self.protocolo_atual());
        let quer = |f: Funcao| funcao.is_none_or(|x| x == f) && recursos.contains(&f.recurso());
        let prazo = self.opcoes.prazo_conexao.max(Duration::from_secs(10));
        let mut v = Vec::new();
        if quer(Funcao::Conversa) {
            let l = self
                .ler(
                    prazo,
                    |mut c| async move { c.modelos(proto::Vazio {}).await },
                )
                .await?;
            v.extend(l.modelos.into_iter().map(ler_modelo));
        }
        if quer(Funcao::Imagem) {
            let l = self
                .ler(prazo, |mut c| async move {
                    c.modelos_imagem(proto::Vazio {}).await
                })
                .await?;
            v.extend(l.modelos.into_iter().map(|m| {
                let f = ficha(Funcao::Imagem, m.id, m.nome, m.pronto, false);
                com_licenca(com_uso(f, m.uso), m.licenca)
            }));
        }
        if quer(Funcao::Modelo3d) {
            let l = self
                .ler(
                    prazo,
                    |mut c| async move { c.modelos3d(proto::Vazio {}).await },
                )
                .await?;
            for p in l.provedores {
                let online = p.id != "local";
                for m in p.modelos {
                    let id = if online {
                        format!("{}:{}", p.id, m.id)
                    } else {
                        m.id
                    };
                    let mut f = ficha(Funcao::Modelo3d, id, m.descricao, p.pronto, online);
                    f.capacidades.imagem = m.imagem;
                    v.push(f);
                }
            }
        }
        if quer(Funcao::Voz) {
            let l = self
                .ler(prazo, |mut c| async move { c.voz(proto::Vazio {}).await })
                .await?;
            v.extend(l.modelos.into_iter().map(|m| {
                let mut f = ficha(Funcao::Voz, m.nome.clone(), m.nome, m.pronto, m.online);
                f.erro = opcional(m.motivo);
                com_uso(f, m.uso)
            }));
        }
        if quer(Funcao::Transcricao) {
            let l = self
                .ler(prazo, |mut c| async move { c.fala(proto::Vazio {}).await })
                .await?;
            v.extend(l.modelos.into_iter().map(|m| {
                let mut f = ficha(
                    Funcao::Transcricao,
                    m.nome.clone(),
                    m.nome,
                    m.baixado,
                    false,
                );
                f.bytes_disco = m.bytes;
                com_uso(f, m.uso)
            }));
        }
        if quer(Funcao::Musica) || quer(Funcao::Efeitos) {
            let l = self
                .ler(prazo, |mut c| async move {
                    c.modelos_som(proto::Vazio {}).await
                })
                .await?;
            v.extend(l.modelos.into_iter().map(|m| {
                let mut f = ficha(Funcao::Musica, m.id, m.nome, m.pronto, false);
                f.funcoes = [(Funcao::Musica, m.musica), (Funcao::Efeitos, m.efeito)]
                    .into_iter()
                    .filter_map(|(f, tem)| tem.then_some(f))
                    .collect();
                com_licenca(com_uso(f, m.uso), m.licenca)
            }));
        }
        // O motor lista música e efeitos juntos: quem pediu uma função só recebe quem a faz.
        if let Some(f) = funcao {
            v.retain(|m| m.funcoes.contains(&f));
        }
        self.marcar_padroes(&mut v).await?;
        self.completar_licencas(&mut v, funcao).await;
        Ok(v)
    }

    /// Marca o padrão que vale agora em cada função (o principal ou a reserva).
    async fn marcar_padroes(&self, v: &mut [ModeloInfo]) -> Result<(), ErroMotor> {
        if self.protocolo_atual() < 6 || v.is_empty() {
            return Ok(());
        }
        let l = self
            .ler(self.opcoes.prazo_conexao, |mut c| async move {
                c.padroes(proto::Vazio {}).await
            })
            .await?;
        for f in Funcao::TODAS {
            let Some(p) = l.padroes.iter().find(|p| p.funcao == nome(f)) else {
                continue;
            };
            for m in v.iter_mut().filter(|m| m.funcoes.contains(&f)) {
                // O 3D local pode vir com o prefixo do provedor.
                let igual =
                    m.id == p.em_uso || p.em_uso.strip_prefix("local:") == Some(m.id.as_str());
                if igual && !p.em_uso.is_empty() {
                    m.padrao_em.insert(f);
                } else {
                    m.padrao_em.remove(&f);
                }
            }
        }
        Ok(())
    }

    /// A lista de downloads diz as restrições de uso; sem ela, fica só o nome da licença.
    async fn completar_licencas(&self, v: &mut [ModeloInfo], funcao: Option<Funcao>) {
        if self.protocolo_atual() < Recurso::Baixar.protocolo_minimo() {
            return;
        }
        let Ok(l) = self.listar_baixaveis(funcao).await else {
            return;
        };
        for b in l.modelos {
            for m in v
                .iter_mut()
                .filter(|m| m.id == b.id && m.funcoes.contains(&b.funcao))
            {
                m.licenca = Some(Licenca {
                    // O aceite é do download; quem já tem o modelo já aceitou.
                    exige_aceite: false,
                    ..b.licenca.clone()
                });
            }
        }
    }

    pub(super) async fn listar_baixaveis(
        &self,
        funcao: Option<Funcao>,
    ) -> Result<Baixaveis, ErroMotor> {
        let f = funcao.map(nome).unwrap_or_default().to_string();
        let prazo = self.opcoes.prazo_conexao.max(Duration::from_secs(10));
        let l = self
            .ler(prazo, |mut c| {
                let funcao = f.clone();
                async move { c.baixaveis(proto::PedidoBaixaveis { funcao }).await }
            })
            .await?;
        Ok(Baixaveis {
            modelos: l.modelos.into_iter().filter_map(ler_baixavel).collect(),
            disco_livre: l.disco_livre,
        })
    }

    pub(super) async fn baixar_modelo(
        &self,
        funcao: Funcao,
        id: String,
        aceite: Option<AceitePessoa>,
        ctx: Contexto,
    ) -> Result<(), ErroMotor> {
        let mut c = self.cliente().await?;
        let chave = proto::PedidoBaixavel {
            funcao: nome(funcao).into(),
            id: id.clone(),
        };
        let req = proto::PedidoBaixar {
            funcao: chave.funcao.clone(),
            id,
            licenca_aceita: aceite.map(|a| a.versao().to_string()).unwrap_or_default(),
            origem: "evengia-editor".into(),
        };
        let mut fluxo = match c.baixar(req).await {
            Ok(r) => r.into_inner(),
            Err(s) => return Err(self.falhou(s).await),
        };
        loop {
            let m = tokio::select! {
                m = fluxo.message() => m,
                _ = ctx.cancelar.esperar() => {
                    // Aqui sim o download para; o que veio fica para continuar depois.
                    if let Err(s) = c.cancelar_baixar(chave).await {
                        tracing::warn!("o motor não parou o download: {}", s.message());
                    }
                    return Err(ErroMotor::Cancelado);
                }
            };
            let b = match m {
                Ok(Some(b)) => b,
                Ok(None) => {
                    return Err(ErroMotor::MotorIndisponivel(
                        "o motor parou de informar o download; ele pode ter continuado".into(),
                    ));
                }
                Err(s) => return Err(self.falhou(s).await),
            };
            match ler_estado(&b.estado) {
                EstadoBaixa::Pronto => return Ok(()),
                EstadoBaixa::Cancelado => return Err(ErroMotor::Cancelado),
                EstadoBaixa::Erro => {
                    return Err(ErroMotor::Motor {
                        codigo: super::tarefas::codigo_do_motivo(&b.motivo)
                            .unwrap_or(CodigoMotor::Interno),
                        mensagem: b.erro,
                    });
                }
                _ => ctx.informar(Progresso {
                    etapa: b.estado,
                    fracao: (b.bytes > 0)
                        .then(|| (b.bytes_baixados as f64 / b.bytes as f64) as f32),
                    posicao_fila: None,
                    ..Default::default()
                }),
            }
        }
    }

    pub(super) async fn ler_consentimento(&self) -> Result<ConsentimentoOnline, ErroMotor> {
        let e = self
            .ler(self.opcoes.prazo_conexao, |mut c| async move {
                c.online(proto::Vazio {}).await
            })
            .await?;
        Ok(consentimento(e))
    }

    pub(super) async fn gravar_consentimento(
        &self,
        aceite: Option<AceitePessoa>,
    ) -> Result<ConsentimentoOnline, ErroMotor> {
        let versao = match &aceite {
            Some(a) => a.versao().parse().map_err(|_| {
                ErroMotor::PedidoInvalido("versão do texto de consentimento inválida".into())
            })?,
            None => 0,
        };
        let mut c = self.cliente().await?;
        let r = c
            .decidir_consentimento(proto::PedidoConsentimento {
                aceitar: aceite.is_some(),
                versao_texto: versao,
                origem: "evengia-editor".into(),
            })
            .await;
        match r {
            Ok(r) => Ok(consentimento(r.into_inner())),
            Err(s) => Err(self.falhou(s).await),
        }
    }

    /// Abre a reserva e a mantém numa tarefa; se o motor cair, refaz quando ele voltar.
    pub(super) async fn manter_reserva(
        self: Arc<Self>,
        pedido: PedidoReserva,
    ) -> Result<Reserva, ErroMotor> {
        let req = proto::PedidoReserva {
            cliente: pedido.cliente,
            placa: pedido.placa,
            bytes_vram: pedido.bytes_vram,
            bytes_ram: pedido.bytes_ram,
        };
        let mut c = self.cliente().await?;
        let mut fluxo = match c.reservar(req.clone()).await {
            Ok(r) => Some(r.into_inner()),
            Err(s) => return Err(self.falhou(s).await),
        };
        let (tx, rx) = watch::channel(EstadoReserva::default());
        let tarefa = tokio::spawn(async move {
            loop {
                if let Some(f) = fluxo.as_mut()
                    && let Ok(Some(e)) = f.message().await
                {
                    tx.send_replace(EstadoReserva {
                        ativa: true,
                        atendida: e.atendida,
                        vram_livre: e.vram_livre,
                        ram_livre: e.ram_livre,
                        esperando: e.esperando,
                    });
                    continue;
                }
                fluxo = None;
                tx.send_replace(EstadoReserva::default());
                tokio::time::sleep(REFAZER_RESERVA).await;
                if let Ok(mut c) = self.cliente().await {
                    match c.reservar(req.clone()).await {
                        Ok(r) => fluxo = Some(r.into_inner()),
                        Err(s) => {
                            let e = self.falhou(s).await;
                            tracing::debug!("reserva de memória não refeita: {e}");
                        }
                    }
                }
            }
        });
        Ok(Reserva::nova(rx, tarefa.abort_handle()))
    }
}

fn consentimento(e: proto::EstadoOnline) -> ConsentimentoOnline {
    let c = e.consentimento.unwrap_or_default();
    ConsentimentoOnline {
        aceito: c.aceito,
        versao: c.versao_texto.to_string(),
        titulo: c.titulo,
        texto: c.texto,
        provedores: e
            .provedores
            .into_iter()
            .map(|p| ProvedorOnline {
                id: p.id,
                nome: p.nome,
                chave_configurada: p.chave_configurada,
            })
            .collect(),
    }
}

fn ler_estado(s: &str) -> EstadoBaixa {
    match s {
        "na_fila" => EstadoBaixa::NaFila,
        "baixando" => EstadoBaixa::Baixando,
        "conferindo" => EstadoBaixa::Conferindo,
        "pronto" => EstadoBaixa::Pronto,
        "erro" => EstadoBaixa::Erro,
        "cancelado" => EstadoBaixa::Cancelado,
        _ => EstadoBaixa::Ausente,
    }
}

/// Função que este crate não conhece fica de fora.
fn ler_baixavel(b: proto::Baixavel) -> Option<Baixavel> {
    let funcao = Funcao::TODAS.into_iter().find(|f| nome(*f) == b.funcao)?;
    let uso_comercial = match b.uso_comercial.as_str() {
        "livre" => UsoComercial::Livre,
        "com_limite" => UsoComercial::ComLimite,
        "proibido" => UsoComercial::Proibido,
        _ => UsoComercial::Desconhecido,
    };
    let restricao = opcional(b.restricao).or(match uso_comercial {
        UsoComercial::Proibido => Some("uso comercial proibido".into()),
        UsoComercial::ComLimite => Some("uso comercial com limite".into()),
        _ => None,
    });
    Some(Baixavel {
        funcao,
        id: b.id,
        nome: b.nome,
        descricao: b.descricao,
        bytes: b.bytes,
        bytes_baixados: b.bytes_baixados,
        estado: ler_estado(&b.estado),
        erro: opcional(b.erro),
        licenca: Licenca {
            nome: b.licenca,
            url: opcional(b.licenca_url),
            restricao,
            exige_aceite: !b.versao_licenca.is_empty() && !b.licenca_ja_aceita,
        },
        versao_licenca: b.versao_licenca,
        uso_comercial,
        bytes_vram: b.uso.map(|u| u.bytes_vram).unwrap_or_default(),
        recomendado: b.recomendado,
    })
}
