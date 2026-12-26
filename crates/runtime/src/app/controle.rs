//! O jogo visto pelo canal de controle ([`JogoControlado`]).

use super::interface::tela_interativa;
use super::{App, tamanho_px};
use crate::atendimento::{DestinoDeQuadros, EntradaQuadro, JogoControlado, PrintEmCurso};
use crate::dados::DadosUi;
use game::Outcome;
use game::input::normalizar;
use runtime::controle::{
    AcaoMenu, DesempenhoJogo, ElementoInterface, EstadoInterface, EstadoJogo, MedidaForaDaTela,
    MundoJogo, ValorAvaliado,
};
use ui::{Acao, Caixa, ComandoJogo, Comportamento, Conteudo, LayoutTela, UiLayout};

/// Tipo e texto de um elemento; `None` = só enfeite.
fn descrever(c: &Conteudo) -> Option<(&'static str, String)> {
    Some(match c {
        Conteudo::Fundo { .. } => return None,
        Conteudo::Texto { texto, .. } => ("texto", texto.clone()),
        Conteudo::Botao { texto, .. } => ("botao", texto.clone()),
        Conteudo::Barra { texto, fracao, .. } if texto.is_empty() => {
            ("barra", format!("{:.0}%", fracao * 100.0))
        }
        Conteudo::Barra { texto, .. } => ("barra", texto.clone()),
        Conteudo::Imagem { caminho, .. } => ("imagem", caminho.clone()),
        Conteudo::Slider {
            rotulo,
            texto_valor,
            ..
        } => ("slider", format!("{rotulo}: {texto_valor}")),
        Conteudo::Alternador { rotulo, texto, .. } => ("alternador", format!("{rotulo}: {texto}")),
        Conteudo::Seletor { rotulo, valor } => ("seletor", format!("{rotulo}: {valor}")),
        Conteudo::Controle {
            rotulo, binding, ..
        } => ("controle", format!("{rotulo}: {binding}")),
        Conteudo::Item {
            nome, quantidade, ..
        } => ("item", format!("{nome} ×{quantidade}")),
        Conteudo::Linha {
            titulo,
            detalhe,
            direita,
            ..
        } => {
            let partes = [titulo, detalhe, direita].map(String::as_str);
            let cheias: Vec<&str> = partes.into_iter().filter(|p| !p.is_empty()).collect();
            ("linha", cheias.join(" | "))
        }
        Conteudo::Minimapa { marcas, .. } => ("minimapa", format!("{} marca(s)", marcas.len())),
        Conteudo::Icone {
            nome, quantidade, ..
        } => match quantidade {
            Some(n) => ("icone", format!("{nome} ×{n}")),
            None => ("icone", nome.clone()),
        },
        Conteudo::Mira { .. } => return None,
    })
}

/// Lê o mundo. A engine vem emprestada só para leitura: nada aqui muda o jogo nem entra no replay.
/// Leitura do mundo que espera a vez dela em outra thread. Tentar uma vez por quadro não basta: com a simulação
/// atrasada, a trava está sempre com o passo na hora da tentativa.
pub(super) struct LeituraNaFila {
    expressoes: Vec<String>,
    inventario_de: Option<String>,
    pronta: std::sync::mpsc::Receiver<MundoJogo>,
    /// Último quadro que perguntou por ela.
    quadro: u64,
}

impl LeituraNaFila {
    fn pedir(
        h: &api::EngineHandle,
        expressoes: &[String],
        inventario_de: Option<&str>,
        quadro: u64,
    ) -> Self {
        let (tx, pronta) = std::sync::mpsc::channel();
        let (x, de) = (expressoes.to_vec(), inventario_de.map(str::to_string));
        let h = h.clone();
        let (nx, nde) = (x.clone(), de.clone());
        std::thread::spawn(move || {
            // quem pediu pode ter desistido
            let _ = tx.send(h.with(|e| ler_mundo_do_jogo(e, &x, de.as_deref())));
        });
        Self {
            expressoes: nx,
            inventario_de: nde,
            pronta,
            quadro,
        }
    }
}

fn ler_mundo_do_jogo(
    e: &api::Engine,
    expressoes: &[String],
    inventario_de: Option<&str>,
) -> MundoJogo {
    let json = |v: &dyn Fn() -> serde_json::Result<serde_json::Value>| v().unwrap_or_default();
    let (objetivos, resultado) = e.objectives();
    MundoJogo {
        passo: e.world().sim.step_index,
        variaveis: json(&|| serde_json::to_value(e.vars())),
        objetivos: objetivos
            .iter()
            .map(|o| {
                serde_json::json!({
                    "id": o.id,
                    "titulo": o.titulo,
                    // os nomes de `objective(id)` na linguagem de condições
                    "situacao": format!("{:?}", o.status).to_lowercase(),
                    "opcional": o.opcional,
                    "depende_de": o.depende_de,
                })
            })
            .collect(),
        resultado: json(&|| serde_json::to_value(&resultado)),
        dialogo: json(&|| serde_json::to_value(e.dialog())),
        musica: e.music_state(),
        inventario: json(&|| serde_json::to_value(inventario_de.map(|q| e.inventory(q)))),
        valores: expressoes
            .iter()
            .map(|x| match e.evaluate(x) {
                Ok(v) => ValorAvaliado {
                    verdadeiro: v.truthy(),
                    valor: json(&|| serde_json::to_value(&v)),
                    erro: String::new(),
                },
                Err(erro) => ValorAvaliado {
                    erro,
                    ..ValorAvaliado::default()
                },
            })
            .collect(),
    }
}

/// Confirmar faz algo (um slider só anda para os lados).
fn acionavel(c: &Caixa) -> bool {
    !matches!(c.comportamento, None | Some(Comportamento::Slider { .. }))
}

fn interface_de(lay: &UiLayout, foco: Option<&str>) -> EstadoInterface {
    let topo = tela_interativa(lay).map(|t| t.id.as_str());
    let (w, h) = (lay.tamanho.0.max(1) as f32, lay.tamanho.1.max(1) as f32);
    let elementos = lay
        .telas
        .iter()
        .flat_map(|t| {
            t.caixas
                .iter()
                .map(move |c| (Some(t.id.as_str()) == topo, c))
        })
        .filter_map(|(no_topo, c)| {
            let (tipo, texto) = descrever(&c.conteudo)?;
            let r = c.rect;
            Some(ElementoInterface {
                id: c.chave.clone(),
                tipo: tipo.into(),
                texto,
                area: (r.x / w, r.y / h, r.w / w, r.h / h),
                acionavel: no_topo && acionavel(c),
                foco: no_topo && foco == Some(c.chave.as_str()),
            })
        })
        .collect();
    EstadoInterface {
        telas: lay.telas.iter().map(|t| t.id.clone()).collect(),
        elementos,
    }
}

/// Chave do elemento com este id ou este texto na tela interativa.
fn achar(tela: Option<&LayoutTela>, alvo: &str) -> Result<String, String> {
    let tela = tela.ok_or("nenhuma tela com botões está aberta")?;
    let caixas: Vec<&Caixa> = tela
        .focaveis
        .iter()
        .filter_map(|&i| tela.caixas.get(i))
        .collect();
    let rotulo = |c: &Caixa| descrever(&c.conteudo).map(|(_, t)| t).unwrap_or_default();
    let n = normalizar(alvo);
    let achada = caixas
        .iter()
        .find(|c| c.chave == alvo)
        .or_else(|| caixas.iter().find(|c| normalizar(&rotulo(c)) == n))
        // `Qualidade` acha "Qualidade: alta"
        .or_else(|| {
            caixas.iter().find(|c| {
                rotulo(c)
                    .split_once(": ")
                    .is_some_and(|(r, _)| normalizar(r) == n)
                    || matches!(&c.conteudo, Conteudo::Linha { titulo, .. } if normalizar(titulo) == n)
            })
        });
    match achada {
        Some(c) if acionavel(c) => Ok(c.chave.clone()),
        Some(c) => Err(format!(
            "'{}' não se aciona: ponha o foco nele e use esquerda ou direita",
            c.chave
        )),
        None => {
            let ha: Vec<String> = caixas
                .iter()
                .map(|c| format!("{} (\"{}\")", c.chave, rotulo(c)))
                .collect();
            Err(format!(
                "'{alvo}' não está na tela '{}'; há: {}",
                tela.id,
                ha.join(", ")
            ))
        }
    }
}

impl App {
    fn layout(&self) -> UiLayout {
        let t = tamanho_px(&self.ctx);
        self.ui.layout(t, &dados_ui!(self, t))
    }

    /// Onde há algo do HUD do jogo, em pontos. Os recipientes grandes não contam: são só arrumação.
    pub(super) fn ocupado_pelo_hud(&self, ctx: &egui::Context) -> Vec<egui::Rect> {
        let lay = self.layout();
        let ppp = ctx.pixels_per_point();
        let base = ctx.content_rect().min;
        let tela = (lay.tamanho.0 * lay.tamanho.1) as f32;
        lay.telas
            .iter()
            .filter(|t| self.telas.jogo.contains(&t.id))
            .flat_map(|t| &t.caixas)
            .filter(|c| !c.oculta && c.rect.w * c.rect.h < 0.2 * tela)
            .filter(|c| c.rect.w > 1.0 && c.rect.h > 1.0)
            .map(|c| {
                egui::Rect::from_min_size(
                    base + egui::vec2(c.rect.x, c.rect.y) / ppp,
                    egui::vec2(c.rect.w, c.rect.h) / ppp,
                )
            })
            .collect()
    }

    /// Recusa acionar um save de outra versão (na janela, o mesmo clique mostra o erro na tela).
    fn conferir_save(&self, chave: &str) -> Result<(), String> {
        let lay = self.layout();
        let caixa = tela_interativa(&lay).and_then(|t| t.caixa(chave));
        if let Some(Comportamento::Acao(Acao::Jogo(ComandoJogo::Carregar(id)))) =
            caixa.and_then(|c| c.comportamento.as_ref())
        {
            crate::saves::escolher(self.salvos.as_deref().unwrap_or_default(), id)?;
        }
        Ok(())
    }
}

impl JogoControlado for App {
    fn agora(&self) -> f64 {
        self.inicio.elapsed().as_secs_f64()
    }

    fn quadro(&self) -> u64 {
        self.quadro
    }

    fn pronto(&self) -> Result<(), String> {
        Ok(())
    }

    fn estado(&self) -> EstadoJogo {
        EstadoJogo {
            quadro: self.quadro,
            passo: self.jogo.passo,
            tempo: self.jogo.tempo_s,
            cena: self.jogo.cena.clone(),
            telas: self.ui.pilha(),
            pausado: self.pausa_aplicada,
            carregando: self.carregando(),
            // a troca de cena não tem etapas: só começo e fim
            carga: match &self.cobertura {
                Some(c) if c.segura() => c.fracao(),
                _ if self.carregando() => 0.0,
                _ => 1.0,
            },
            erro: self.sobre.erro().unwrap_or_default().to_string(),
            resultado: match self.jogo.outcome {
                Outcome::Jogando => "",
                Outcome::Venceu(_) => "vitoria",
                Outcome::Perdeu(_) => "derrota",
            }
            .into(),
            janela: tamanho_px(&self.ctx),
            placa: self.placa.em_uso.clone(),
            qualidade: self.visao.qualidade().nome().into(),
            interacao: self
                .jogo
                .interacao
                .as_ref()
                .map(|i| i.id.clone())
                .unwrap_or_default(),
            interacoes_feitas: self.interacoes_feitas,
            apertos_interagir: self.apertos_interagir,
            camera: self.camera_na_tela(),
        }
    }

    fn interface(&self) -> EstadoInterface {
        interface_de(&self.layout(), self.ui.foco().as_deref())
    }

    fn apertar(&mut self, e: EntradaQuadro) {
        self.comando.entrada = Some(e);
    }

    fn menu(&mut self, a: &AcaoMenu) -> Result<(), String> {
        if self.carregando() {
            return Err("uma fase está carregando".into());
        }
        if let Some(e) = self.sobre.erro()
            && !matches!(a, AcaoMenu::Confirmar | AcaoMenu::Voltar)
        {
            return Err(format!("há um erro na tela (confirme para fechar): {e}"));
        }
        if let AcaoMenu::Acionar(alvo) = a {
            let chave = achar(tela_interativa(&self.layout()), alvo)?;
            self.conferir_save(&chave)?;
            self.ui.definir_foco(&chave);
        }
        self.comando.menu = Some(a.clone());
        Ok(())
    }

    fn pedir_print(&mut self) -> PrintEmCurso {
        self.limpo_ate = self.quadro + 1;
        crate::prints::pedir_para_controle(&self.ctx, self.quadro)
    }

    fn pedir_quadro(&mut self, destino: DestinoDeQuadros) {
        self.limpo_ate = self.quadro + 1;
        crate::prints::pedir_quadro(&self.ctx, self.quadro, destino);
    }

    fn fora_da_tela(&mut self, quadros: u32) -> Result<MedidaForaDaTela, String> {
        use std::time::Instant;
        const DT: f32 = 1.0 / 60.0;
        let mut total = Vec::with_capacity(quadros as usize);
        let mut cpu = 0.0;
        // o que a janela já mandou não pode entrar no primeiro quadro
        self.visao.esperar_placa()?;
        for _ in 0..quadros {
            let t = Instant::now();
            self.publicado = super::Publicado::agora(&self.handle);
            self.ler_mundo(DT, super::ControleCamera::default());
            self.visao.redesenhar()?;
            cpu += t.elapsed().as_secs_f64() * 1000.0;
            self.visao.esperar_placa()?;
            total.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        let n = f64::from(quadros);
        let interface = self
            .janela
            .resumo()
            .etapas
            .into_iter()
            .find(|e| e.nome == "interface")
            .map_or(0.0, |e| e.cpu_ms);
        let media = total.iter().sum::<f64>() / n;
        let mut p = |q| crate::medidas::percentil(&mut total, q) as f32;
        let (p50, p99, pior) = (p(0.5), p(0.99), p(1.0));
        // o tempo parado aqui não é um quadro do jogo
        self.ultimo = Instant::now();
        let [l, a] = self.visao.medidas.tamanho;
        Ok(MedidaForaDaTela {
            quadros,
            tamanho: (l, a),
            media_ms: media as f32,
            p50_ms: p50,
            p99_ms: p99,
            pior_ms: pior,
            cpu_ms: (cpu / n) as f32,
            interface_ms: interface,
        })
    }

    fn desempenho(&mut self, reiniciar: bool) -> DesempenhoJogo {
        let ritmo = &self.publicado.painel.ritmo;
        let d = DesempenhoJogo {
            desenvolvimento: cfg!(debug_assertions),
            passo_p50_ms: ritmo.custo_p50_ms as f32,
            passo_p99_ms: ritmo.custo_p99_ms as f32,
            dt_ms: ritmo.dt_ms,
            particulas: self.publicado.par.atual.particulas.vivas().count() as u64,
            tela_hz: self.vigia_tela.ultima().map_or(0.0, |m| m.1),
            ..self.janela.resumo()
        };
        if reiniciar {
            self.janela.reiniciar();
        }
        d
    }

    fn scripts(&self) -> api::ScriptStatus {
        self.publicado.painel.scripts.clone()
    }

    fn linhas_log(&self) -> Vec<api::LogLine> {
        self.handle.logs().lines(usize::MAX, api::LogLevel::Trace)
    }

    fn leitura(&self) -> u64 {
        self.avaliacoes
    }

    fn condicao(&self, texto: &str) -> Option<Result<bool, String>> {
        self.condicoes.get(texto).cloned()
    }

    fn mundo(
        &self,
        expressoes: &[String],
        inventario_de: Option<&str>,
    ) -> Option<Result<MundoJogo, String>> {
        use std::sync::mpsc::TryRecvError;
        let mut fila = self.leituras_na_fila.borrow_mut();
        if self.carregando() {
            fila.clear();
            return Some(Err("uma fase está carregando".into()));
        }
        // a que ninguém perguntou no quadro passado é de um pedido que desistiu: o valor dela seria velho
        let quadro = self.quadro();
        fila.retain(|l| l.quadro + 1 >= quadro);
        let minha = fila.iter().position(|l| {
            l.expressoes == expressoes && l.inventario_de.as_deref() == inventario_de
        });
        if let Some(k) = minha {
            fila[k].quadro = quadro;
            let r = fila[k].pronta.try_recv();
            if !matches!(r, Err(TryRecvError::Empty)) {
                fila.swap_remove(k);
            }
            return r.ok().map(Ok);
        }
        let ja = self
            .handle
            .try_with(|e| ler_mundo_do_jogo(e, expressoes, inventario_de));
        if ja.is_none() {
            fila.push(LeituraNaFila::pedir(
                &self.handle,
                expressoes,
                inventario_de,
                quadro,
            ));
        }
        ja.map(Ok)
    }

    fn tem_regra_de_vitoria(&self) -> bool {
        self.jogo.tem_vitoria
    }

    fn conferir_acao(&self, nome: &str) -> Result<(), String> {
        crate::entrada::conferir_acao(&self.controles.mapa, nome)
    }

    fn fechar(&mut self) {
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use ui::{UiDadosMemoria, UiRuntime};

    /// Passo que custa mais que o tempo que ele simula: a simulação deve passos o tempo todo.
    struct PassoLento;

    impl world::WorldExtension<game::GameRules> for PassoLento {
        fn name(&self) -> &str {
            "passo_lento"
        }

        fn before_step(&mut self, _: &mut world::World<game::GameRules>) {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }

    /// Com a simulação atrasada, a trava só fica livre na troca de um passo para o outro, e a tentativa de cada
    /// quadro quase nunca acerta o vão. Quem atrasa é a thread de simulação da engine, que solta a trava para quem
    /// espera; um laço de `with` no lugar dela pega a trava de volta e deixa a leitura esperando pela sorte.
    #[test]
    fn leitura_na_fila_tem_a_vez_com_a_simulacao_atrasada() {
        use std::time::{Duration, Instant};
        let raiz = std::env::temp_dir().join(format!("evengia-leitura-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&raiz);
        world::Project::create(&raiz, "leitura").expect("projeto");
        let mut c = api::EngineConfig::new(&raiz, api::EngineMode::Editor)
            .with_extension(Box::new(PassoLento));
        c.scripts = api::ScriptHostMode::Off;
        let h = api::EngineHandle::open(c).expect("engine");
        // oito vezes mais rápido que o tempo real: ela nem abrandando o relógio alcança o que deve
        h.with_mut(|e| e.set_speed(8.0).map(|_| e.play()))
            .expect("velocidade");
        let t = Instant::now();
        while h.quadro().atual.passo < 3 {
            assert!(
                t.elapsed() < Duration::from_secs(20),
                "a simulação não andou"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        let t = Instant::now();
        let mut passos = Vec::new();
        for _ in 0..5 {
            let l = LeituraNaFila::pedir(&h, &["1 + 1".into()], None, 0);
            let r = l.pronta.recv_timeout(Duration::from_secs(20));
            let r = r.expect("a leitura não teve vez");
            assert_eq!(r.valores.len(), 1);
            passos.push(r.passo);
            let c = crate::leitura::CondicoesNaFila::pedir(&h, &["1 + 1 == 2".into()]);
            let r = c.pronta.recv_timeout(Duration::from_secs(20));
            assert_eq!(r.expect("a condição não teve vez")["1 + 1 == 2"], Ok(true));
        }
        println!("5 leituras em {:?}, nos passos {passos:?}", t.elapsed());
        // sem isto, uma simulação parada deixaria a trava livre e o teste não provaria nada
        assert!(passos[4] > passos[0], "a simulação parou: {passos:?}");
        drop(h);
        let _ = std::fs::remove_dir_all(&raiz);
    }

    const MENU: &str = r##"(
        version: 1,
        telas: [(
            id: "menu",
            tipo: Menu,
            raiz: Coluna((filhos: [
                Texto((texto: "Meu jogo")),
                Botao((id: "jogar", texto: "Jogar", acao: Sair)),
                Slider((id: "vol", rotulo: "Música", ligacao: Volume(Musica))),
                Seletor((id: "q", rotulo: "Qualidade", ligacao: Qualidade)),
            ])),
        )],
    )"##;

    fn layout() -> UiLayout {
        let mut rt = UiRuntime::new();
        rt.carregar_texto("menu.ui.ron", MENU).unwrap();
        rt.abrir("menu").unwrap();
        rt.layout((1280, 720), &UiDadosMemoria::new())
    }

    #[test]
    fn lista_os_elementos_com_foco_e_area() {
        let e = interface_de(&layout(), Some("jogar"));
        assert_eq!(e.telas, ["menu"]);
        let b = e.elementos.iter().find(|x| x.id == "jogar").unwrap();
        assert!(b.acionavel && b.foco && b.tipo == "botao" && b.texto == "Jogar");
        assert!(b.area.0 >= 0.0 && b.area.0 + b.area.2 <= 1.0);
        let v = e.elementos.iter().find(|x| x.id == "vol").unwrap();
        assert!(!v.acionavel && !v.foco);
    }

    #[test]
    fn acha_por_id_texto_e_rotulo() {
        let l = layout();
        let t = tela_interativa(&l);
        assert_eq!(achar(t, "jogar").unwrap(), "jogar");
        assert_eq!(achar(t, "JOGAR").unwrap(), "jogar");
        assert_eq!(achar(t, "qualidade").unwrap(), "q");
        assert!(achar(t, "vol").unwrap_err().contains("esquerda"));
        assert!(achar(t, "Sair").unwrap_err().contains("jogar"));
        assert!(achar(None, "jogar").is_err());
    }
}
