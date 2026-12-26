//! Geração de arquivos: escolhe o modelo, estima, gera e traz o resultado.

use super::tarefas::{Tarefa, Tipo};
use super::{Grpc, proto, recorte};
use crate::assets::{
    ArquivoGerado, Estimativa, Lado, PedidoAperfeicoar3d, PedidoAsset, PedidoFala, PedidoImagem,
    PedidoModelo3d, PedidoTranscricao, Qualidade3d, Transcricao, TrechoTranscrito,
};
use crate::conversa::Imagem;
use crate::erro::ErroMotor;
use crate::tipos::{Contexto, Custo, Funcao, Licenca, ModeloInfo, Origem, Progresso, Situacao};
use crate::wav;

/// Caracteres por fala (limite do contrato).
const FALA_MAX: usize = 600;
/// Segundos por trecho de transcrição (o contrato aceita até 29).
const TRECHO_S: u32 = 28;

/// Andamento de um laço sem bpm pedido.
const BPM_DO_LACO: u32 = 100;

/// `provedor:modelo`, ou um modelo deste computador.
fn separar(modelo: &str) -> (String, String) {
    match modelo.split_once(':') {
        Some((p, m)) => (p.into(), m.into()),
        None => ("local".into(), modelo.into()),
    }
}

/// O andamento escrito na descrição, como "120 bpm".
fn andamento(descricao: &str) -> Option<u32> {
    let d = descricao.to_lowercase();
    let antes = d[..d.find("bpm")?].trim_end();
    let inicio = antes
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_ascii_digit())
        .last()?
        .0;
    antes[inicio..]
        .parse()
        .ok()
        .filter(|b| (20..=300).contains(b))
}

fn semente(s: Option<u64>) -> Option<u32> {
    // O contrato usa 32 bits: o excesso é dobrado para dentro, sempre igual.
    s.map(|s| (s ^ (s >> 32)) as u32)
}

fn local(modelo: impl Into<String>) -> Origem {
    Origem {
        modelo: modelo.into(),
        provedor: None,
        online: Some(false),
        dispositivo: None,
    }
}

fn arquivo(dados: Vec<u8>, mime: &str, extensao: &str, t: Tarefa) -> ArquivoGerado {
    ArquivoGerado {
        dados,
        mime: mime.into(),
        extensao: extensao.into(),
        origem: local(t.modelo),
        custo: Custo::Dolares(0.0),
        licenca: None,
        semente: t.semente,
        ms: (t.fim_ms - t.inicio_ms).max(0) as f64,
        tarefa: Some(t.id),
        pode_aperfeicoar: t.pode_aperfeicoar,
    }
}

fn bytes(i: &Imagem) -> Vec<u8> {
    i.dados.as_ref().clone()
}

impl Grpc {
    /// O modelo que vai atender: o escolhido, o padrão da função no motor ou um local pronto.
    async fn modelo_em_uso(
        &self,
        funcao: Funcao,
        escolhido: Option<&str>,
    ) -> Result<Option<ModeloInfo>, ErroMotor> {
        let modelos = self.listar_modelos(Some(funcao)).await?;
        Ok(match escolhido {
            Some(id) => {
                Some(
                    modelos
                        .into_iter()
                        .find(|m| m.id == id)
                        .ok_or_else(|| ErroMotor::Motor {
                            codigo: crate::CodigoMotor::ModeloInexistente,
                            mensagem: format!("o motor não tem o modelo `{id}` para {funcao}"),
                        })?,
                )
            }
            // Sem padrão definido no motor, serve o primeiro deste computador já baixado.
            None => {
                let i = modelos
                    .iter()
                    .position(|m| m.padrao_em.contains(&funcao))
                    .or_else(|| {
                        modelos.iter().position(|m| {
                            m.online == Some(false) && m.situacao != Situacao::Ausente
                        })
                    });
                i.and_then(|i| modelos.into_iter().nth(i))
            }
        })
    }

    pub(super) async fn estimar_asset(
        &self,
        modelo: Option<String>,
        pedido: &PedidoAsset,
    ) -> Result<Estimativa, ErroMotor> {
        let funcao = pedido.funcao();
        // Recorte e aperfeiçoamento por tarefa usam sempre um modelo local próprio.
        let fixo_local = match pedido {
            PedidoAsset::Recorte(_) => true,
            PedidoAsset::Aperfeicoar3d(p) => p.tarefa.is_some(),
            _ => false,
        };
        if fixo_local {
            return Ok(Estimativa {
                origem: local(""),
                custo: Custo::Dolares(0.0),
                ..Default::default()
            });
        }
        let info = self.modelo_em_uso(funcao, modelo.as_deref()).await?;
        let mut e = match &info {
            Some(m) => Estimativa {
                origem: Origem {
                    modelo: m.id.clone(),
                    provedor: m.provedor.clone(),
                    online: m.online,
                    dispositivo: None,
                },
                custo: match (m.online, m.preco) {
                    (Some(false), _) => Custo::Dolares(0.0),
                    (_, Some(p)) => Custo::Dolares(p.por_geracao),
                    _ => Custo::Desconhecido,
                },
                licenca: m.licenca.clone(),
                bytes_vram: m.bytes_vram,
                segundos: None,
            },
            None => {
                return Err(ErroMotor::Motor {
                    codigo: crate::CodigoMotor::ModeloAusente,
                    mensagem: format!(
                        "nenhum modelo de {funcao} disponível: baixe ou escolha um na página Modelos do Estúdio"
                    ),
                });
            }
        };
        let req = match pedido {
            PedidoAsset::Modelo3d(p) => Some(self.pedido_3d(info.as_ref(), p)?),
            PedidoAsset::Aperfeicoar3d(p) => Some(self.pedido_textura(info.as_ref(), p)?),
            _ => None,
        };
        if let Some(mut req) = req {
            // O contrato ignora o conteúdo na estimativa: não há por que mandá-lo.
            req.prompt.clear();
            req.imagem.clear();
            req.malha.clear();
            req.vistas.clear();
            let mut c = self.cliente().await?;
            let custo = match c.estimar3d(req).await {
                Ok(r) => r.into_inner(),
                Err(s) => return Err(self.falhou(s).await),
            };
            e.custo = match custo.usd {
                Some(v) => Custo::Dolares(v),
                None if e.origem.online == Some(false) => Custo::Dolares(0.0),
                None => Custo::Desconhecido,
            };
        }
        Ok(e)
    }

    /// Gera e anota a licença do modelo que atendeu: ela vai para a procedência do arquivo.
    pub(super) async fn gerar_asset(
        &self,
        modelo: Option<String>,
        pedido: PedidoAsset,
        ctx: Contexto,
    ) -> Result<ArquivoGerado, ErroMotor> {
        let funcao = pedido.funcao();
        let mut g = self.gerar_sem_licenca(modelo, pedido, ctx).await?;
        // Numa fala vêm o crédito e as restrições das gravações da voz: somam-se à licença do modelo.
        let propria = g.licenca.take();
        if let Ok(l) = self.listar_modelos(Some(funcao)).await {
            g.licenca = l
                .into_iter()
                .find(|m| m.id == g.origem.modelo)
                .and_then(|m| m.licenca);
        }
        if let Some(p) = propria {
            let l = g.licenca.get_or_insert_default();
            l.nome = juntar([l.nome.as_str(), p.nome.as_str()]);
            let r = juntar([
                l.restricao.as_deref().unwrap_or_default(),
                p.restricao.as_deref().unwrap_or_default(),
            ]);
            l.restricao = (!r.is_empty()).then_some(r);
        }
        Ok(g)
    }

    async fn gerar_sem_licenca(
        &self,
        modelo: Option<String>,
        pedido: PedidoAsset,
        ctx: Contexto,
    ) -> Result<ArquivoGerado, ErroMotor> {
        let funcao = pedido.funcao();
        // Vai no pedido o mesmo modelo que foi estimado e autorizado.
        let modelo = match (&modelo, &pedido) {
            (None, PedidoAsset::Imagem(_) | PedidoAsset::Musica(_) | PedidoAsset::Efeito(_)) => {
                self.modelo_em_uso(funcao, None).await?.map(|m| m.id)
            }
            _ => modelo,
        };
        match pedido {
            PedidoAsset::Imagem(p) => self.imagem(modelo, p, &ctx).await,
            PedidoAsset::Recorte(i) => self.recorte(bytes(&i), &ctx).await,
            PedidoAsset::Modelo3d(p) => {
                let info = self.modelo_em_uso(funcao, modelo.as_deref()).await?;
                let mut req = self.pedido_3d(info.as_ref(), &p)?;
                if info.as_ref().is_some_and(|m| m.online == Some(false)) {
                    self.sem_fundo(&mut req.imagem, &ctx).await?;
                    for v in &mut req.vistas {
                        self.sem_fundo(&mut v.imagem, &ctx).await?;
                    }
                }
                self.tresd(req, &ctx).await
            }
            PedidoAsset::Aperfeicoar3d(p) => match p.tarefa {
                Some(id) => {
                    let mut c = self.cliente().await?;
                    let f = match c.aperfeicoar3d(proto::PedidoTarefas3d { id }).await {
                        Ok(r) => r.into_inner(),
                        Err(s) => return Err(self.falhou(s).await),
                    };
                    let t = self.acompanhar(c, Tipo::Tresd, f, &ctx).await?;
                    self.trazer_3d(t).await
                }
                None => {
                    let info = self.modelo_em_uso(funcao, modelo.as_deref()).await?;
                    let req = self.pedido_textura(info.as_ref(), &p)?;
                    self.tresd(req, &ctx).await
                }
            },
            PedidoAsset::Fala(p) => {
                // O padrão da voz pode ter uma reserva online: vai o modelo que foi autorizado.
                let fixo = self.modelo_em_uso(funcao, modelo.as_deref()).await?;
                self.fala(fixo.map(|m| m.id).or(modelo), p, &ctx).await
            }
            PedidoAsset::Musica(p) => {
                let bpm = andamento(&p.descricao).unwrap_or(if p.laco { BPM_DO_LACO } else { 0 });
                self.som(
                    proto::PedidoSom {
                        modelo: modelo.unwrap_or_default(),
                        tipo: "musica".into(),
                        prompt: p.descricao,
                        letra: p.letra.unwrap_or_default(),
                        segundos: p.duracao_s,
                        repetir: p.laco,
                        bpm,
                        semente: semente(p.semente),
                        quantidade: 1,
                        ..Default::default()
                    },
                    &ctx,
                )
                .await
            }
            PedidoAsset::Efeito(p) => {
                self.som(
                    proto::PedidoSom {
                        modelo: modelo.unwrap_or_default(),
                        tipo: "efeito".into(),
                        prompt: p.descricao,
                        segundos: p.duracao_s,
                        semente: semente(p.semente),
                        quantidade: 1,
                        ..Default::default()
                    },
                    &ctx,
                )
                .await
            }
        }
    }

    async fn pedir_imagem(
        &self,
        req: proto::PedidoImagem,
        ctx: &Contexto,
    ) -> Result<ArquivoGerado, ErroMotor> {
        let mut c = self.cliente().await?;
        let f = match c.gerar_imagem(req).await {
            Ok(r) => r.into_inner(),
            Err(s) => return Err(self.falhou(s).await),
        };
        let t = self.acompanhar(c.clone(), Tipo::Imagem, f, ctx).await?;
        let nome = primeiro(&t, ".png")?;
        let dados = self.arquivo(c, Tipo::Imagem, &t.id, &nome).await?;
        Ok(arquivo(dados, "image/png", "png", t))
    }

    async fn imagem(
        &self,
        modelo: Option<String>,
        p: PedidoImagem,
        ctx: &Contexto,
    ) -> Result<ArquivoGerado, ErroMotor> {
        let mut lados = p.tamanho;
        // O objeto ocupa só parte da imagem: neste computador, gera maior para o recorte ficar nítido.
        if p.transparente
            && self
                .modelo_em_uso(Funcao::Imagem, modelo.as_deref())
                .await?
                .is_some_and(|m| m.online == Some(false))
        {
            let menor = lados[0].min(lados[1]).max(1);
            let maior = lados[0].max(lados[1]).max(1);
            let vezes = 1024u32.div_ceil(menor).min((2048 / maior).max(1));
            lados = lados.map(|l| l * vezes);
        }
        let r = self
            .pedir_imagem(
                proto::PedidoImagem {
                    modelo: modelo.unwrap_or_default(),
                    modo: if p.referencias.is_empty() {
                        "texto"
                    } else {
                        "referencia"
                    }
                    .into(),
                    positivo: p.descricao,
                    negativo: p.evitar.unwrap_or_default(),
                    imagens: p.referencias.iter().map(bytes).collect(),
                    largura: lados[0],
                    altura: lados[1],
                    semente: semente(p.semente),
                    quantidade: 1,
                    ..Default::default()
                },
                ctx,
            )
            .await?;
        if !p.transparente {
            return Ok(r);
        }
        ctx.informar(Progresso {
            etapa: "recortando o fundo".into(),
            ..Default::default()
        });
        let sem_fundo = self.recorte(r.dados.clone(), ctx).await?;
        Ok(ArquivoGerado {
            dados: recorte::enquadrar(&sem_fundo.dados, p.tamanho)?,
            ms: r.ms + sem_fundo.ms,
            ..r
        })
    }

    /// Recorta o fundo de uma foto para o 3D: com ele, a sombra vira parte da peça.
    async fn sem_fundo(&self, imagem: &mut Vec<u8>, ctx: &Contexto) -> Result<(), ErroMotor> {
        if imagem.is_empty() || !recorte::tem_fundo(imagem)? {
            return Ok(());
        }
        ctx.informar(Progresso {
            etapa: "recortando o fundo".into(),
            ..Default::default()
        });
        let tamanho = recorte::tamanho(imagem)?;
        let r = self.recorte(imagem.clone(), ctx).await?;
        *imagem = recorte::enquadrar(&r.dados, tamanho)?;
        Ok(())
    }

    async fn recorte(&self, imagem: Vec<u8>, ctx: &Contexto) -> Result<ArquivoGerado, ErroMotor> {
        self.pedir_imagem(
            proto::PedidoImagem {
                modo: "recorte".into(),
                imagens: vec![imagem],
                ..Default::default()
            },
            ctx,
        )
        .await
    }

    fn pedido_3d(
        &self,
        modelo: Option<&ModeloInfo>,
        p: &PedidoModelo3d,
    ) -> Result<proto::Pedido3d, ErroMotor> {
        let id = modelo.ok_or_else(sem_modelo_3d)?;
        if p.imagens.is_empty() && id.online == Some(false) {
            return Err(ErroMotor::PedidoInvalido(
                "o gerador 3D deste computador parte de imagem: gere uma imagem do objeto (fundo liso, objeto inteiro) e mande-a".into(),
            ));
        }
        let (provedor, modelo) = separar(&id.id);
        let com_vistas = p.imagens.len() > 1 || !p.lados.is_empty();
        if com_vistas && self.protocolo_atual() < 8 {
            return Err(ErroMotor::PedidoInvalido(
                "várias fotos no 3D precisam do protocolo 8 do motor-llm; mande só uma, sem lado"
                    .into(),
            ));
        }
        Ok(proto::Pedido3d {
            tipo: if p.imagens.is_empty() {
                proto::Tipo3d::Texto
            } else {
                proto::Tipo3d::Imagem
            } as i32,
            provedor,
            modelo,
            prompt: p.descricao.clone(),
            imagem: p.imagens.first().map(bytes).unwrap_or_default(),
            textura: true,
            pbr: true,
            alta: p.qualidade == Qualidade3d::Final,
            faces: p.triangulos_max,
            semente: semente(p.semente),
            vistas: if com_vistas {
                p.imagens
                    .iter()
                    .enumerate()
                    .map(|(i, img)| proto::Vista3d {
                        imagem: bytes(img),
                        lado: match p.lados.get(i).copied().unwrap_or_default() {
                            Lado::Livre => "",
                            Lado::Frente => "frente",
                            Lado::Costas => "costas",
                            Lado::Esquerda => "esquerda",
                            Lado::Direita => "direita",
                        }
                        .into(),
                    })
                    .collect()
            } else {
                Vec::new()
            },
            ..Default::default()
        })
    }

    fn pedido_textura(
        &self,
        modelo: Option<&ModeloInfo>,
        p: &PedidoAperfeicoar3d,
    ) -> Result<proto::Pedido3d, ErroMotor> {
        let id = modelo.ok_or_else(sem_modelo_3d)?;
        if p.imagens.is_empty() && id.online == Some(false) {
            return Err(ErroMotor::PedidoInvalido(
                "neste computador, refazer a textura parte de uma imagem do objeto".into(),
            ));
        }
        let (provedor, modelo) = separar(&id.id);
        Ok(proto::Pedido3d {
            tipo: proto::Tipo3d::Textura as i32,
            provedor,
            modelo,
            prompt: p.instrucao.clone(),
            imagem: p.imagens.first().map(bytes).unwrap_or_default(),
            malha: p.glb.clone(),
            textura: true,
            pbr: true,
            alta: p.qualidade == Qualidade3d::Final,
            ..Default::default()
        })
    }

    async fn tresd(
        &self,
        req: proto::Pedido3d,
        ctx: &Contexto,
    ) -> Result<ArquivoGerado, ErroMotor> {
        let mut c = self.cliente().await?;
        let f = match c.gerar3d(req).await {
            Ok(r) => r.into_inner(),
            Err(s) => return Err(self.falhou(s).await),
        };
        let t = self.acompanhar(c, Tipo::Tresd, f, ctx).await?;
        self.trazer_3d(t).await
    }

    async fn trazer_3d(&self, t: Tarefa) -> Result<ArquivoGerado, ErroMotor> {
        let nome = primeiro(&t, ".glb")?;
        let c = self.cliente().await?;
        let dados = self.arquivo(c, Tipo::Tresd, &t.id, &nome).await?;
        let online = !matches!(t.provedor.as_str(), "local" | "");
        let (provedor, custo) = (t.provedor.clone(), t.custo_usd);
        let mut r = arquivo(dados, "model/gltf-binary", "glb", t);
        if online {
            r.origem.provedor = Some(provedor);
            r.origem.online = Some(true);
            r.custo = custo.map_or(Custo::Desconhecido, Custo::Dolares);
        }
        Ok(r)
    }

    async fn som(&self, req: proto::PedidoSom, ctx: &Contexto) -> Result<ArquivoGerado, ErroMotor> {
        let mut c = self.cliente().await?;
        let f = match c.gerar_som(req).await {
            Ok(r) => r.into_inner(),
            Err(s) => return Err(self.falhou(s).await),
        };
        let t = self.acompanhar(c.clone(), Tipo::Som, f, ctx).await?;
        let nome = primeiro(&t, ".wav")?;
        let dados = self.arquivo(c, Tipo::Som, &t.id, &nome).await?;
        Ok(arquivo(dados, "audio/wav", "wav", t))
    }

    async fn fala(
        &self,
        modelo: Option<String>,
        p: PedidoFala,
        ctx: &Contexto,
    ) -> Result<ArquivoGerado, ErroMotor> {
        let inicio = std::time::Instant::now();
        let mut c = self.cliente().await?;
        let estado = match c.voz(proto::Vazio {}).await {
            Ok(r) => r.into_inner(),
            Err(s) => return Err(self.falhou(s).await),
        };
        let voz = match (p.voz, p.idioma) {
            (Some(v), _) => v,
            (None, Some(idioma)) => {
                let base = |s: &str| s.split('-').next().unwrap_or_default().to_lowercase();
                let mut vozes: Vec<_> = estado
                    .vozes
                    .iter()
                    .filter(|v| base(&v.idioma) == base(&idioma))
                    .collect();
                vozes.sort_by_key(|v| (!v.idioma.eq_ignore_ascii_case(&idioma), !v.padrao));
                vozes
                    .first()
                    .map(|v| v.id.clone())
                    .ok_or_else(|| ErroMotor::Motor {
                        codigo: crate::CodigoMotor::ModeloAusente,
                        mensagem: format!(
                            "não há voz salva em `{idioma}`; crie uma na tela Voz do motor-llm"
                        ),
                    })?
            }
            (None, None) => String::new(),
        };
        let partes = wav::dividir_texto(&p.texto, FALA_MAX);
        let (mut pcm, mut taxa, mut usado) = (Vec::new(), 0, String::new());
        for (i, texto) in partes.iter().enumerate() {
            ctx.informar(Progresso {
                etapa: "falando".into(),
                fracao: Some(i as f32 / partes.len() as f32),
                posicao_fila: None,
                ..Default::default()
            });
            let trabalho = async {
                let mut f = c
                    .falar(proto::PedidoFalar {
                        texto: texto.clone(),
                        voz: voz.clone(),
                        emocao: p.instrucao.clone().unwrap_or_default(),
                        intensidade: 0.0,
                        modelo: modelo.clone().unwrap_or_default(),
                    })
                    .await?
                    .into_inner();
                let mut fim = false;
                while let Some(x) = f.message().await? {
                    if x.taxa_hz > 0 {
                        if taxa != 0 && taxa != x.taxa_hz {
                            return Err(tonic::Status::internal(
                                "as partes da fala vieram com taxas diferentes",
                            ));
                        }
                        taxa = x.taxa_hz;
                        usado = x.modelo;
                    }
                    pcm.extend(x.pcm);
                    fim |= x.fim;
                }
                if fim {
                    Ok(())
                } else {
                    Err(tonic::Status::unavailable("a fala veio cortada"))
                }
            };
            // Na fala, soltar o fluxo cancela.
            let r = tokio::select! {
                r = trabalho => r,
                _ = ctx.cancelar.esperar() => return Err(ErroMotor::Cancelado),
            };
            if let Err(s) = r {
                return Err(self.falhou(s).await);
            }
        }
        // Quem falou de fato pode ser a reserva, e não o modelo pedido.
        let online = estado
            .modelos
            .iter()
            .find(|m| m.nome == usado)
            .map(|m| m.online);
        let falou = estado
            .vozes
            .iter()
            .find(|v| {
                if voz.is_empty() {
                    v.padrao
                } else {
                    v.id == voz
                }
            })
            .filter(|_| online != Some(true));
        Ok(ArquivoGerado {
            licenca: falou.map(licenca_da_voz),
            dados: wav::escrever(&pcm, taxa, 1),
            mime: "audio/wav".into(),
            extensao: "wav".into(),
            origem: Origem {
                provedor: (online == Some(true)).then(|| separar(&usado).0),
                modelo: usado,
                online,
                dispositivo: None,
            },
            custo: if online == Some(false) {
                Custo::Dolares(0.0)
            } else {
                Custo::Desconhecido
            },
            ms: inicio.elapsed().as_secs_f64() * 1000.0,
            ..Default::default()
        })
    }

    pub(super) async fn transcrever_audio(
        &self,
        modelo: Option<String>,
        p: PedidoTranscricao,
        ctx: Contexto,
    ) -> Result<Transcricao, ErroMotor> {
        let trechos = wav::dividir(&p.wav, TRECHO_S).unwrap_or_else(|| vec![(0.0, p.wav.clone())]);
        let mut r = Transcricao {
            custo: Custo::Dolares(0.0),
            ..Default::default()
        };
        let mut c = self.cliente().await?;
        let total = trechos.len();
        for (i, (inicio_s, wav)) in trechos.into_iter().enumerate() {
            ctx.informar(Progresso {
                etapa: "transcrevendo".into(),
                fracao: Some(i as f32 / total as f32),
                posicao_fila: None,
                ..Default::default()
            });
            let req = proto::PedidoTranscrever {
                audio: Some(proto::Audio {
                    dados: Some(proto::audio::Dados::Wav(wav)),
                }),
                modelo: modelo.clone().unwrap_or_default(),
                idioma: p
                    .idioma
                    .as_deref()
                    .map_or("auto", |i| i.split('-').next().unwrap_or(i))
                    .to_lowercase(),
                vocabulario: p.vocabulario.clone().unwrap_or_default(),
            };
            let t = tokio::select! {
                t = c.transcrever(req) => t,
                _ = ctx.cancelar.esperar() => return Err(ErroMotor::Cancelado),
            };
            let t = match t {
                Ok(t) => t.into_inner(),
                Err(s) => return Err(self.falhou(s).await),
            };
            r.origem = local(t.modelo);
            // Trecho sem fala ou inventado pelo modelo não entra no texto.
            if t.descartada.is_empty() && !t.texto.trim().is_empty() {
                r.trechos.push(TrechoTranscrito {
                    inicio_s,
                    fim_s: inicio_s + f64::from(t.duracao_ms) / 1000.0,
                    texto: t.texto.trim().into(),
                });
            }
        }
        r.texto = r
            .trechos
            .iter()
            .map(|t| t.texto.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        Ok(r)
    }
}

fn sem_modelo_3d() -> ErroMotor {
    ErroMotor::Motor {
        codigo: crate::CodigoMotor::ModeloAusente,
        mensagem: "nenhum modelo 3D disponível no motor; baixe ou escolha um".into(),
    }
}

/// Textos não vazios, um por linha.
fn juntar<const N: usize>(partes: [&str; N]) -> String {
    let v: Vec<&str> = partes.into_iter().filter(|p| !p.is_empty()).collect();
    v.join("\n")
}

/// Crédito das gravações da voz, uma origem ou licença por linha, e o que impede de distribuir a fala.
fn licenca_da_voz(v: &proto::VozSalva) -> Licenca {
    let linhas = |rotulo: &str, t: &str| {
        t.lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(|l| format!("{rotulo}: {l}"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let sem_autorizacao = if v.autorizada {
        String::new()
    } else {
        format!("voz `{}` sem autorização declarada", v.nome)
    };
    let real = match v.sintetica {
        Some(true) => String::new(),
        Some(false) => format!(
            "voz `{}` imita uma pessoa real: confira se a autorização dela cobre este uso",
            v.nome
        ),
        None => format!("não se sabe se a voz `{}` é de uma pessoa real", v.nome),
    };
    let restricao = juntar([&sem_autorizacao, &real]);
    Licenca {
        nome: juntar([
            &linhas("gravação da voz", &v.origem),
            &linhas("licença da gravação", &v.licenca),
        ]),
        restricao: (!restricao.is_empty()).then_some(restricao),
        ..Default::default()
    }
}

/// O arquivo gerado. O motor lista junto o que foi mandado (`entrada.glb`, `entrada-costas.png`...).
fn primeiro(t: &Tarefa, extensao: &str) -> Result<String, ErroMotor> {
    t.arquivos
        .iter()
        .find(|a| a.ends_with(extensao) && !a.starts_with("entrada"))
        .cloned()
        .ok_or_else(|| ErroMotor::Motor {
            codigo: crate::CodigoMotor::Interno,
            mensagem: format!("a tarefa {} terminou sem arquivo {extensao}", t.id),
        })
}

#[cfg(test)]
mod testes {
    use super::{Tarefa, andamento, licenca_da_voz, primeiro, proto};

    #[test]
    fn fala_leva_credito_e_aviso_da_voz() {
        let mut v = proto::VozSalva {
            nome: "Tomé".into(),
            origem: "Ana\nBeto".into(),
            licenca: "CC BY 4.0".into(),
            autorizada: true,
            sintetica: Some(true),
            ..Default::default()
        };
        let l = licenca_da_voz(&v);
        assert_eq!(
            l.nome,
            "gravação da voz: Ana\ngravação da voz: Beto\nlicença da gravação: CC BY 4.0"
        );
        assert_eq!(l.restricao, None);
        // De alguém real, sem se saber ou sem autorização: avisa.
        v.sintetica = Some(false);
        assert!(licenca_da_voz(&v).restricao.is_some());
        v.sintetica = None;
        assert!(licenca_da_voz(&v).restricao.is_some());
        (v.sintetica, v.autorizada) = (Some(true), false);
        let r = licenca_da_voz(&v).restricao.unwrap();
        assert!(r.contains("sem autorização"), "{r}");
    }

    /// A lista é a de um refino de verdade: o original vem antes do refeito.
    #[test]
    fn a_entrada_nao_e_o_resultado() {
        let t = Tarefa {
            arquivos: ["entrada.png", "entrada.glb", "modelo.glb", "previa.png"]
                .map(String::from)
                .to_vec(),
            ..Default::default()
        };
        assert_eq!(primeiro(&t, ".glb").unwrap(), "modelo.glb");
        let so_entrada = Tarefa {
            arquivos: vec!["entrada.glb".into()],
            ..Default::default()
        };
        assert!(primeiro(&so_entrada, ".glb").is_err());
    }

    #[test]
    fn andamento_sai_da_descricao() {
        assert_eq!(andamento("Rock tenso, 140 BPM, guitarra"), Some(140));
        assert_eq!(andamento("calmo 90bpm"), Some(90));
        for t in ["calmo", "bpm livre", "9999 bpm", "é bpm"] {
            assert_eq!(andamento(t), None, "{t}");
        }
    }
}
