//! Fluxo das telas e das cenas: começar, trocar de fase, salvar, carregar e pausar. Trocas de
//! cena rodam em outra thread, com a janela viva mostrando "Carregando…".

use super::cobertura::{Aconteceu, Cobertura, Falta};
use super::{Adiado, App};
use crate::carregamento;
use crate::dados::Vitrines;
use crate::etapas::Etapas;
use crate::leitura::{Comandos, DadosFase, Publicado, Retorno};
use crate::saves::{Aberto, Pedido};
use crate::sobreposicao::{Nivel, Sobreposicao};
use crossbeam_channel::{Receiver, TryRecvError};
use std::collections::BTreeMap;
use std::panic::AssertUnwindSafe;

/// Para onde vai uma troca de cena.
#[derive(Clone, Debug)]
enum Destino {
    /// Partida nesta cena.
    Jogo(String),
    /// Jogo salvo.
    Save(String),
    /// Menu principal, com esta cena ao fundo.
    Menu(String),
}

/// Troca de cena em andamento.
#[derive(Debug)]
pub(super) struct Troca {
    destino: Destino,
    rx: Receiver<Result<DadosFase, String>>,
}

/// A simulação fica parada? Um aviso que espera resposta tira a entrada do jogo: o personagem não pode ficar
/// indefeso com o mundo andando atrás dele.
fn deve_pausar(jogo_parado: bool, pausa_da_tela: bool, sobre: &Sobreposicao) -> bool {
    jogo_parado || pausa_da_tela || sobre.erro().is_some()
}

/// Para ou solta a simulação. No passo fixo quem anda é o próprio quadro, então soltar não a põe a tocar.
fn aplicar_pausa(comandos: &mut Comandos, pausar: bool, passo_fixo: bool) {
    if pausar {
        comandos.pedir(|e| {
            e.pause();
            Retorno::default()
        });
    } else if !passo_fixo {
        comandos.pedir(|e| {
            e.play();
            Retorno::default()
        });
    }
}

/// Volta ao checkpoint que passa disto ganha a tela de carregamento, s. A volta comum leva 0,1 s para chegar à tela,
/// e não pode piscar.
const VOLTA_DEMORA: f32 = 0.25;
/// Volta que não chega em tanto tempo não vem mais: a tela não pode ficar fechada à espera dela, s.
const VOLTA_DESISTE: f32 = 10.0;
/// Quadros depois da volta ao checkpoint em que a imagem dela pode ainda não ter chegado à tela.
pub(super) const QUADROS_DA_VOLTA: u8 = 4;

/// Passos que a fase dá por baixo da tela de carregamento. São os mesmos que daria depois, na mesma ordem.
const PRIMEIROS_PASSOS: u32 = 6;

/// Quantas vezes o jogador já tinha voltado a um checkpoint neste quadro.
fn voltas(q: &world::QuadroMundo) -> u32 {
    api::QuadroJogo::de(q).map_or(0, |j| j.voltas)
}

impl App {
    /// O mundo está sendo trocado, ou vai ser.
    fn trocando(&self) -> bool {
        self.adiado.is_some() || self.troca.is_some()
    }

    /// Uma fase está sendo carregada, ou a imagem dela ainda não está completa.
    pub(super) fn carregando(&self) -> bool {
        self.trocando() || self.cobertura.as_ref().is_some_and(Cobertura::segura)
    }

    /// O que falta para a imagem do mundo ficar completa.
    fn pendencias(&self) -> render::Pendencias {
        self.extrator.pendencias().juntar(self.visao.pendencias())
    }

    /// Anda a tela de carregamento, depois de o quadro ser desenhado por baixo dela. `sem_mundo` = uma tela do
    /// jogo tapa o mundo, e não há imagem dele a esperar.
    pub(super) fn andar_cobertura(&mut self, dt: f32, sem_mundo: bool) {
        // o aviso da volta só vem no passo seguinte; o quadro já é o de lá
        let voltas = voltas(&self.publicado.par.atual);
        if voltas != std::mem::replace(&mut self.voltas_na_tela, voltas) {
            self.voltando = None;
            self.conferir_volta = QUADROS_DA_VOLTA;
            if let Some(c) = &mut self.cobertura {
                c.tapar_ja();
            }
        }
        let com_tela = !self.automatico && !self.passo_fixo;
        if let Some(t) = &mut self.voltando {
            *t += dt;
            if *t > VOLTA_DEMORA && com_tela {
                self.cobertura.get_or_insert_with(Cobertura::nova);
            }
            if *t > VOLTA_DESISTE {
                tracing::warn!("a volta ao checkpoint não chegou à tela em {t:.0} s");
                self.voltando = None;
            }
        }
        let falta = if self.trocando() || self.voltando.is_some() {
            Falta::Mundo
        } else if sem_mundo {
            Falta::Imagem(0, 0)
        } else if self.visao.vazia() {
            Falta::Imagem(1, 1)
        } else {
            let p = self.pendencias();
            // já coberta, espera o quadro da volta chegar
            let volta = u32::from(self.conferir_volta > 0 && self.cobertura.is_some());
            Falta::Imagem(p.faltam + volta, p.total + volta)
        };
        let no_zero = self.jogo_iniciado
            && !sem_mundo
            && self.publicado.par.atual.passo < u64::from(PRIMEIROS_PASSOS);
        if self.conferir_volta > 0 {
            self.conferir_volta -= 1;
            // o checkpoint pode estar longe, com muito por montar; de perto a imagem já vem completa
            if self.cobertura.is_none() && com_tela && matches!(falta, Falta::Imagem(1.., _)) {
                self.cobertura = Some(Cobertura::ja_tapada());
            }
        }
        let Some(c) = &mut self.cobertura else {
            return;
        };
        match c.andar(dt, falta, no_zero) {
            Aconteceu::Nada => {}
            Aconteceu::PrimeirosPassos => self.comandos.pedir(|e| {
                e.step(PRIMEIROS_PASSOS);
                Retorno::default()
            }),
            Aconteceu::Demora => {
                tracing::warn!("a fase ainda não montou depois de {:.0} s", c.segundos());
            }
            Aconteceu::Abriu(venceu) => {
                let s = c.segundos();
                if venceu {
                    tracing::warn!(
                        "a fase apareceu incompleta depois de {s:.1} s: {:?}",
                        self.extrator.pendencias().juntar(self.visao.pendencias())
                    );
                } else {
                    let (mundo, imagem) = c.partes();
                    tracing::info!(
                        "fase na tela em {s:.1} s (mundo {mundo:.1}, imagem {imagem:.1})"
                    );
                }
            }
            Aconteceu::Acabou => self.cobertura = None,
        }
    }

    /// Desenha a tela de carregamento por cima de tudo.
    pub(super) fn desenhar_cobertura(&self, ctx: &egui::Context) {
        let Some(c) = &self.cobertura else {
            return;
        };
        let camada = egui::LayerId::new(egui::Order::Debug, egui::Id::unique("carregamento"));
        let nome = match &self.nome_da_fase {
            n if n.is_empty() => &self.nome_projeto,
            n => n,
        };
        let etapa = if self.trocando() {
            "Montando a fase"
        } else if !self.jogo_iniciado {
            "Abrindo o menu"
        } else {
            carregamento::etapa(self.pendencias().o_que)
        };
        carregamento::desenhar(
            &ctx.layer_painter(camada),
            &self.arte,
            &carregamento::Andamento {
                nome,
                fracao: c.fracao(),
                etapa,
                segundos: c.segundos(),
                opacidade: c.opacidade(),
                texto: c.com_texto(),
            },
        );
    }

    pub(super) fn adiar(&mut self, a: Adiado) {
        if self.trocando() {
            return;
        }
        // todo pedido de carregar passa por aqui: botão, tecla, evento da interface e canal
        let a = match a {
            // com save a caminho do disco, a lista está velha: quem escolhe é a troca, depois de esperar
            Adiado::CarregarSave(nome) if self.saves.gravando() => Adiado::CarregarSave(nome),
            Adiado::CarregarSave(nome) => {
                let salvos = self.salvos.get_or_insert_with(|| self.saves.listar());
                match crate::saves::escolher(salvos, &nome) {
                    Ok(nome) => Adiado::CarregarSave(nome),
                    Err(e) => return self.sobre.mostrar_erro(e),
                }
            }
            a => a,
        };
        self.voltando = None;
        self.adiado = Some(a);
        self.adiado_desde = self.quadro;
        if !self.automatico && !self.passo_fixo {
            self.cobertura
                .get_or_insert_with(Cobertura::nova)
                .cobrir_de_novo();
        }
    }

    /// Cena real de um `IniciarJogo`: vazio ou a do manifesto = a cena inicial do jogo.
    fn resolver_cena(&self, c: &str) -> String {
        let c = c.trim().replace('\\', "/");
        if c.is_empty() || c == self.cena_manifesto || (self.cena_pedida && self.do_novo_jogo(&c)) {
            return self.cena_inicial.clone();
        }
        // o "Jogar" das telas padrão aponta para `cenas/inicial.scene.ron`; num projeto sem
        // essa cena (e sem `ui/` própria), começa na cena inicial do projeto
        if self.projeto.resolve(&c).is_ok_and(|p| p.is_file()) {
            return c;
        }
        tracing::info!(
            "a cena '{c}' não existe no projeto: começando na cena inicial ({})",
            self.cena_inicial
        );
        self.cena_inicial.clone()
    }

    /// A cena é a que o "Novo jogo" do projeto abre (`tema.cena_inicial`, que uma variável pode mudar).
    fn do_novo_jogo(&self, cena: &str) -> bool {
        self.fase_do_novo_jogo().is_some_and(|t| t == cena)
    }

    /// A cena pedida é só o fundo do menu: a do manifesto, com o "Novo jogo" abrindo outra.
    pub(super) fn cena_e_fundo_do_menu(&self) -> bool {
        self.telas.menu.is_some()
            && self.cena_inicial.replace('\\', "/") == self.cena_manifesto
            && self.fase_do_novo_jogo().is_some_and(|t| {
                t != self.cena_manifesto && self.projeto.resolve(&t).is_ok_and(|p| p.is_file())
            })
    }

    fn fase_do_novo_jogo(&self) -> Option<String> {
        let var = |v: &BTreeMap<String, world::Value>| match v.get("ui_cena_inicial") {
            Some(world::Value::Text(t)) => Some(t.clone()),
            _ => None,
        };
        var(&self.jogo.vars)
            .or_else(|| var(&self.opcoes.preferencias))
            .or_else(|| self.ui.tema().texto("cena_inicial").map(str::to_string))
            .map(|t| t.trim().replace('\\', "/"))
            .filter(|t| !t.is_empty())
    }

    /// Começa a troca pedida no quadro anterior (que já mostrou "Carregando…").
    pub(super) fn executar_adiado(&mut self) {
        if self.troca.is_some() || self.quadro <= self.adiado_desde + 1 {
            return;
        }
        let Some(a) = self.adiado.take() else {
            return;
        };
        // a próxima fase e reiniciar a fase continuam a mesma partida
        let nova_partida = matches!(a, Adiado::IniciarJogo(_));
        let destino = match a {
            Adiado::IniciarJogo(c) => Destino::Jogo(self.resolver_cena(&c)),
            Adiado::ProximaFase(c) => Destino::Jogo(c),
            Adiado::ReiniciarFase => Destino::Jogo(self.jogo.cena.clone()),
            Adiado::CarregarSave(n) => Destino::Save(n),
            Adiado::MenuPrincipal => {
                self.jogo_iniciado = false;
                self.som.parar_falas();
                self.som.musica("silencio", Some(1.5));
                Destino::Menu(self.cena_inicial.clone())
            }
        };
        let (tx, rx) = crossbeam_channel::bounded(1);
        let (handle, saves, mut d) = (self.handle.clone(), self.saves.clone(), destino.clone());
        let mut etapas = Etapas::agora();
        let mut trocar = move || {
            etapas.fim("começar");
            let r = std::panic::catch_unwind(AssertUnwindSafe(|| {
                if let Destino::Save(n) = &mut d {
                    saves.esperar_gravacoes();
                    etapas.fim("esperar os saves");
                    *n = crate::saves::escolher(&saves.listar(), n)?;
                    etapas.fim("escolher o save");
                }
                handle.with_mut(|e| {
                    etapas.fim("esperar o mundo");
                    let mut aberto = Aberto::default();
                    match &d {
                        Destino::Save(n) => {
                            aberto = saves.carregar(e, n).map_err(|x| format!("{x:#}"))?;
                        }
                        Destino::Jogo(c)
                            if e.scene_path() == c && e.world().sim.step_index == 0 => {}
                        Destino::Jogo(c) | Destino::Menu(c) => {
                            crate::versoes::conferir_cena(e.project(), c)?;
                            e.load_scene(c).map_err(|x| x.to_string())?;
                        }
                    }
                    if nova_partida {
                        saves.nova_partida();
                    }
                    etapas.fim("trocar o mundo");
                    let fase = DadosFase {
                        aberto,
                        ..DadosFase::ler(e)
                    };
                    etapas.fim("ler a fase");
                    Ok(fase)
                })
            }))
            .unwrap_or_else(|p| Err(crate::abertura::texto_do_panico(&*p)));
            etapas.fim("soltar o mundo");
            etapas.avisar("trocar de cena ou de save");
            let _ = tx.send(r);
        };
        if self.passo_fixo {
            // execução automática: o número do quadro em que o jogo começa não pode variar
            trocar();
        } else if let Err(e) = std::thread::Builder::new()
            .name("evengia-troca-de-cena".into())
            .spawn(trocar)
        {
            tracing::error!("thread de troca de cena: {e}");
        }
        self.troca = Some(Troca { destino, rx });
        self.andar_troca();
    }

    /// Recebe a cena trocada, quando pronta.
    pub(super) fn andar_troca(&mut self) {
        let Some(t) = &self.troca else {
            return;
        };
        // a cena nova só entra com a antiga já escondida
        if self.cobertura.as_ref().is_some_and(|c| !c.tapa()) {
            return;
        }
        let r = match t.rx.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("a troca de cena foi interrompida".into()),
        };
        let Some(Troca { destino, .. }) = self.troca.take() else {
            return;
        };
        match (r, destino) {
            (Ok(mut fase), destino) => {
                let aviso = fase.aberto.aviso.take();
                self.depois_de_trocar_mundo(fase);
                match destino {
                    Destino::Menu(cena) => self.mostrar_menu(cena),
                    Destino::Jogo(cena) => {
                        self.comecar_partida();
                        tracing::info!("jogo iniciado na cena {cena}");
                    }
                    Destino::Save(nome) => {
                        self.comecar_partida();
                        let cena = self.jogo.cena.clone();
                        self.sobre
                            .avisar(Nivel::Sucesso, format!("Jogo carregado ({nome}, {cena})"));
                        if let Some(a) = aviso {
                            // fica até o jogador fechar: é sobre o progresso dele
                            self.sobre.mostrar_erro(a);
                        }
                    }
                }
            }
            (Err(e), Destino::Menu(cena)) => {
                self.sobre
                    .mostrar_erro(format!("Não foi possível reabrir a cena inicial.\n{e}"));
                self.mostrar_menu(cena);
            }
            (Err(e), Destino::Jogo(cena)) => self
                .sobre
                .mostrar_erro(format!("Não foi possível abrir a fase '{cena}'.\n{e}")),
            (Err(e), Destino::Save(nome)) => self
                .sobre
                .mostrar_erro(format!("Não foi possível carregar '{nome}'.\n{e}")),
        }
    }

    fn comecar_partida(&mut self) {
        self.jogo_iniciado = true;
        self.mostrar_telas_jogo();
        let estado = self.jogo.musica.clone();
        self.som.musica(&estado, None);
    }

    /// Menu principal; sem ele, o jogo começa direto.
    pub(super) fn mostrar_menu(&mut self, cena: String) {
        match self.telas.menu.clone() {
            Some(m) => {
                if let Err(e) = self.ui.substituir_pilha(&[m.as_str()]) {
                    tracing::warn!("menu principal: {e}");
                }
                // sem faixa para o menu, não muda nada
                self.som.musica("menu", Some(1.5));
            }
            None => self.adiar(Adiado::IniciarJogo(cena)),
        }
    }

    fn depois_de_trocar_mundo(&mut self, fase: DadosFase) {
        self.visao.reiniciar();
        self.extrator.reiniciar();
        self.vitrines = Vitrines::default();
        self.loja = None;
        self.som.reiniciar_mundo();
        self.fala = None;
        self.proxima_fase = None;
        self.inventarios_extras.clear();
        self.ocultas.clear();
        self.eventos.drain();
        self.usar_fase(fase);
    }

    /// Ações extras, passo e regras da cena aberta, e o estado publicado dela.
    pub(super) fn usar_fase(&mut self, fase: DadosFase) {
        self.dt_sim = fase.dt;
        self.fixos = fase.fixos;
        self.nome_da_fase = fase.nome;
        self.som.usar_regras(&self.fixos);
        self.extrator.usar_regras(fase.visuais);
        if let Some(b) = fase.aberto.blocos.get(crate::combate::BLOCO_MARCAS) {
            self.extrator.por_marcas(b, fase.aberto.tempo_s);
        }
        for a in self.controles.definir_fase(&fase.acoes_extras) {
            tracing::warn!("ações da fase: {a}");
        }
        self.ponte.configurar(&self.controles, self.ui.telas());
        self.estado_input.reset();
        self.enviados.clear();
        self.interacoes_feitas = 0;
        self.apertos_interagir = 0;
        self.mira = None;
        self.mira_enviada = None;
        self.mundo_na_tela = (self.saves.partida(), fase.cena);
        self.cameras_do_save(&fase.aberto);
        self.publicado = Publicado::agora(&self.handle);
        self.numero_lido = None;
        self.ler_jogo();
    }

    pub(super) fn mostrar_telas_jogo(&mut self) {
        let ids: Vec<&str> = self.telas.jogo.iter().map(String::as_str).collect();
        if let Err(e) = self.ui.substituir_pilha(&ids) {
            tracing::warn!("telas do jogo: {e}");
        }
    }

    pub(super) fn salvar_jogo(&mut self, nome: &str) {
        if !self.jogo_iniciado {
            self.sobre
                .avisar(Nivel::Alerta, "Comece o jogo antes de salvar.");
            return;
        }
        let tela = self.na_tela();
        let mut pedido = self.saves.pedir(nome).map(|p| p.com_tela(tela));
        self.comandos.pedir(move |e| {
            if let Ok(p) = &mut pedido {
                p.capturar(e);
            }
            Retorno::depois(move || match pedido.and_then(Pedido::gravar) {
                Ok(None) => Retorno::default(),
                Ok(Some(i)) => Retorno {
                    som: Some("confirmar"),
                    aviso: Some((
                        Nivel::Sucesso,
                        format!("Jogo salvo ({}, {:.0} s de jogo)", i.nome, i.tempo_s),
                    )),
                    salvou: true,
                    ..Retorno::default()
                },
                Err(x) => Retorno {
                    aviso: Some((Nivel::Erro, format!("Falha ao salvar: {x}"))),
                    ..Retorno::default()
                },
            })
        });
    }

    pub(super) fn tentar_de_novo(&mut self) {
        if self.jogo.ultimo_checkpoint.is_some() {
            self.voltando = Some(0.0);
            self.comandos.pedir(|e| Retorno {
                respawn: Some(e.respawn().map_err(|x| x.to_string())),
                ..Retorno::default()
            });
        } else {
            self.adiar(Adiado::ReiniciarFase);
        }
    }

    pub(super) fn sincronizar_pausa(&mut self) {
        // a volta ao checkpoint é feita por um passo: até ela chegar, a simulação anda por baixo da tela
        let parado = !self.jogo_iniciado || self.carregando() && self.voltando.is_none();
        let deve = deve_pausar(parado, self.ui.pausa_jogo(), &self.sobre);
        if deve == self.pausa_aplicada {
            return;
        }
        self.pausa_aplicada = deve;
        aplicar_pausa(&mut self.comandos, deve, self.passo_fixo);
        if deve {
            self.som.pausar();
        } else {
            self.som.retomar(self.jogo.tempo_s);
        }
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn o_tempo_do_jogo_para_com_o_aviso_aberto_e_volta_ao_fechar() {
        let raiz = std::env::temp_dir().join(format!("evengia-aviso-pausa-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&raiz);
        world::Project::create(&raiz, "teste").expect("projeto");
        let cfg = api::EngineConfig::new(&raiz, api::EngineMode::Headless);
        let h = api::EngineHandle::spawn(api::Engine::open(cfg).expect("engine"));
        let mut comandos = Comandos::new(h.clone(), false);
        let mut sobre = Sobreposicao::default();
        let estado = || h.with_mut(|e| e.state());
        let esperar = |que: &str, pronto: &dyn Fn() -> bool| {
            let t = Instant::now();
            while !pronto() {
                assert!(t.elapsed() < Duration::from_secs(20), "esperando: {que}");
                std::thread::sleep(Duration::from_millis(5));
            }
        };

        // partida em andamento, sem tela de pausa
        aplicar_pausa(&mut comandos, deve_pausar(false, false, &sobre), false);
        esperar("o jogo andar", &|| estado().tempo_s > 0.0);

        sobre.mostrar_erro("falta o host de scripts");
        aplicar_pausa(&mut comandos, deve_pausar(false, false, &sobre), false);
        esperar("o jogo parar", &|| !estado().tocando);
        let parado = estado().tempo_s;
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(estado().tempo_s, parado, "o tempo andou com o aviso aberto");

        sobre.fechar_erro();
        aplicar_pausa(&mut comandos, deve_pausar(false, false, &sobre), false);
        esperar("o jogo voltar", &|| estado().tempo_s > parado);

        // fechar o aviso não solta quem já estava pausado por outro motivo
        assert!(deve_pausar(true, false, &sobre) && deve_pausar(false, true, &sobre));
        comandos.encerrar();
        h.shutdown();
        let _ = std::fs::remove_dir_all(raiz);
    }

    /// A tela de carregamento entra no quadro em que o mundo voltou. O passo e a sessão dele não mudam, e o evento
    /// só sai no passo seguinte, quando o lugar novo já teria aparecido.
    #[test]
    fn o_quadro_da_volta_ao_checkpoint_diz_que_voltou() {
        let raiz = std::env::temp_dir().join(format!("evengia-volta-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&raiz);
        world::Project::create(&raiz, "teste").expect("projeto");
        let cfg = api::EngineConfig::new(&raiz, api::EngineMode::Headless);
        let h = api::EngineHandle::spawn(api::Engine::open(cfg).expect("engine"));
        let agora = || voltas(&h.quadro().atual);
        h.with_mut(|e| {
            e.pause();
            e.step(2);
            e.game_input(game::comandos::checkpoint("aqui"))
                .expect("checkpoint");
            e.step(30);
        });
        assert_eq!(agora(), 0);
        let passo = h.quadro().atual.passo;
        h.with_mut(|e| e.respawn().map(|_| ())).expect("volta");
        assert_eq!(agora(), 0, "o pedido ainda não é a volta");
        h.with_mut(|e| {
            e.step(1);
        });
        assert_eq!((agora(), h.quadro().atual.passo), (1, passo + 1));
        h.shutdown();
        let _ = std::fs::remove_dir_all(raiz);
    }
}
