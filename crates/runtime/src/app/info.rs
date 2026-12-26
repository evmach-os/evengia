//! Painel de desempenho, legendas e o resumo do encerramento.

use super::{App, EstadoTelas};
use crate::prints::Prints;
use crate::sobreposicao::{InfoQuadro, Rosto, boca_pelo_texto};
use runtime::stats::Situacao;
use std::time::Instant;

/// Prazo para o host de scripts C# sair sozinho ao fechar (depois é morto).
const PRAZO_HOST: std::time::Duration = std::time::Duration::from_millis(800);

/// Texto curto do ritmo da simulação.
fn texto_ritmo(r: api::engine::Ritmo) -> String {
    match r {
        api::engine::Ritmo::Adaptativo => "adaptativo".into(),
        api::engine::Ritmo::Fixo(dt) if dt > 0.0 => format!("fixo {:.1} ms", dt * 1000.0),
        api::engine::Ritmo::Fixo(_) => "fixo (passo da cena)".into(),
    }
}

impl App {
    pub(super) fn info_quadro(&self, telas: EstadoTelas) -> InfoQuadro {
        let mut info = InfoQuadro {
            erros_ui: if self.exportado {
                Vec::new()
            } else {
                self.erros_ui.clone()
            },
            erros_materiais: if self.exportado {
                Vec::new()
            } else {
                self.problemas_materiais
                    .iter()
                    .map(|d| format!("{}({},{}): {}", d.arquivo, d.linha, d.coluna, d.mensagem))
                    .collect()
            },
            ..InfoQuadro::default()
        };
        if self.scripts.has_errors() && !self.exportado {
            info.erros_scripts = self
                .scripts
                .diagnosticos
                .iter()
                .filter(|d| d.severidade == "error")
                .map(|d| format!("{}({},{}): {}", d.arquivo, d.linha, d.coluna, d.mensagem))
                .collect();
        }
        if self.cobertura.is_some() {
            // a tela de carregamento diz isso
        } else if let Some(a) = &self.adiado {
            info.carregando = Some(a.texto().to_string());
        } else if self.troca.is_some() {
            info.carregando = Some("Carregando…".into());
        }
        // legenda e retrato ficam escondidos atrás de menus (pausa, opções, inventário)
        let menu_por_cima = telas.interativa && !telas.topo_jogo;
        if let Some(f) = self.fala.as_ref().filter(|_| !menu_por_cima) {
            let t = self.jogo.tempo_s;
            let falando_voz = self.som.falando(&f.falante);
            let no_tempo = t >= f.inicio - 0.05 && t <= f.inicio + f.duracao;
            let fracao = ((t - f.inicio) / f.duracao.max(0.1)) as f32;
            if self.jogo_iniciado && (no_tempo || falando_voz) {
                let no_dialogo = self
                    .jogo
                    .dialogo
                    .as_ref()
                    .is_some_and(|d| d.texto == f.texto);
                if !no_dialogo && self.opcoes.bool("legendas", true) {
                    info.legenda = Some((f.nome.clone(), f.texto.clone(), fracao));
                }
                let mut rosto = match &self.jogo.rosto {
                    Some((pesos, _)) => Rosto::dos_pesos(&f.nome, pesos),
                    None => Rosto {
                        nome: f.nome.clone(),
                        ..Rosto::default()
                    },
                };
                // a boca segue a amplitude da voz (ou o ritmo das sílabas, sem áudio), somada aos
                // visemas do rosto do corpo quando houver
                let pela_fala = if falando_voz {
                    (self.som.amplitude_fala(&f.falante) * 3.0).clamp(0.0, 1.0)
                } else if no_tempo {
                    boca_pelo_texto(&f.texto, fracao)
                } else {
                    0.0
                };
                rosto.boca = rosto.boca.max(pela_fala);
                info.rosto = Some(rosto);
            }
        }
        info
    }

    /// O que o painel de desempenho mostra além dos quadros.
    pub(super) fn situacao_stats(&self) -> Situacao {
        let (metricas, ritmo) = (
            &self.publicado.painel.metricas,
            &self.publicado.painel.ritmo,
        );
        let (vm, nv) = (&self.visao.medidas, self.som.niveis());
        let atras = self
            .relogio
            .mostrado_s()
            .map(|s| (self.handle.quadro().atual.tempo_s - s).max(0.0) * 1000.0);
        Situacao {
            passos_por_s: ritmo.passos_por_s,
            dt_ms: f64::from(ritmo.dt_ms),
            passo_p50_ms: ritmo.custo_p50_ms,
            passo_p99_ms: ritmo.custo_p99_ms,
            carga: ritmo.carga,
            fila_e_passo_ms: Some(ritmo.latencia_entrada_ms).filter(|v| *v > 0.0),
            atras_ms: atras,
            paradas: runtime::stats::paradas_recentes(
                &self.handle,
                self.jogo.passo,
                ritmo.passos_por_s,
            ),
            scripts_pesados: self.scripts.pesados.clone(),
            monitor_ms: self.cadencia.monitor().map(|d| d.as_secs_f64() * 1000.0),
            depuracao: vec![
                format!(
                    "{}×{} | {} partículas | qualidade {} | visual {} (Shift+F4)",
                    vm.tamanho[0],
                    vm.tamanho[1],
                    vm.particulas,
                    self.visao.qualidade().nome(),
                    match self.visao.modo_visual() {
                        render::VisualMode::Malhas => "malhas",
                        render::VisualMode::Particulas => "partículas",
                    }
                ),
                format!(
                    "malhas: {} corpo(s), {} peça(s), {} rocha(s), {} galho(s) | {:.2} ms",
                    vm.malhas.bodies,
                    vm.malhas.pieces,
                    vm.malhas.rocks,
                    vm.malhas.tree_segments,
                    vm.malhas.total_ms
                ),
                format!(
                    "ritmo {} | {} subpasso(s) | trocas {} | alpha {:.2} | tempo parado, não recuperado: {} passo(s)",
                    texto_ritmo(ritmo.modo),
                    ritmo.subpassos,
                    ritmo.trocas,
                    vm.alpha,
                    metricas.passos_descartados
                ),
                format!(
                    "áudio: música {:.2} efeitos {:.2} vozes {:.2} | vozes ativas {}",
                    nv.musica.pico, nv.efeitos.pico, nv.vozes.pico, nv.vozes_ativas
                ),
                format!(
                    "telas {:?} | dispositivo {:?} | t = {:.1} s",
                    self.ui.pilha(),
                    self.entrada.dispositivo(),
                    self.jogo.tempo_s
                ),
            ],
        }
    }

    /// Salva o que falta, encerra as threads, o host e a engine e mostra o resumo.
    pub fn finalizar(&mut self) {
        if self.finalizado {
            return;
        }
        self.finalizado = true;
        self.comandos.encerrar();
        self.handle.definir_ponte(None);
        self.handle.definir_audio(None);
        self.salvar_opcoes(true);
        if !self.controles.mapa.player_choices().is_empty()
            && let Err(e) = self.controles.salvar()
        {
            tracing::warn!("controles: {e}");
        }
        let audio = self.som.finalizar();
        let prints = self.prints.as_mut().map_or(0, Prints::finalizar);
        let painel = self.handle.painel();
        let (metricas, ritmo, scripts) = (&painel.metricas, &painel.ritmo, &painel.scripts);
        // Encerramento curto: o host C# separado (só em depuração) recebe `sair` e tem até PRAZO_HOST para
        // terminar (senão é morto) antes do gRPC parar; com ele fora, as conexões do gRPC caem
        // na hora e a engine fecha sem esperar ninguém.
        let t_fim = Instant::now();
        if let Some(mut h) = self.handle.with_mut(api::Engine::take_script_host) {
            let t = Instant::now();
            h.stop(PRAZO_HOST);
            tracing::info!(
                "host de scripts parado em {:.0} ms",
                t.elapsed().as_secs_f64() * 1000.0
            );
        }
        if let Some(mut m) = self.modbridge.take() {
            m.stop();
        }
        if let Some(mut s) = self.servidor.take() {
            s.stop();
        }
        self.handle.shutdown();
        let encerramento_ms = t_fim.elapsed().as_secs_f64() * 1000.0;
        if self.exportado {
            tracing::info!("encerramento: {encerramento_ms:.0} ms");
            return;
        }
        let m = &self.medidas;
        let n = m.quadros.max(1) as f64;
        let total = self.inicio.elapsed().as_secs_f64();
        println!("--- evengia-runtime: resumo ---");
        println!(
            "quadros: {} em {:.1} s | FPS médio {:.1} | quadro médio {:.2} ms (máx {:.1} ms) | CPU {:.2} ms",
            m.quadros,
            total,
            m.quadros as f64 / total.max(1e-6),
            m.soma_dt / n * 1000.0,
            m.max_dt * 1000.0,
            m.soma_cpu / n
        );
        println!(
            "render: extração {:.2} ms | desenho {:.2} ms (médias) | qualidade {}",
            m.soma_extracao / n,
            m.soma_desenho / n,
            self.visao.qualidade().nome()
        );
        if m.jogo_quadros > 0 {
            let j = m.jogo_quadros as f64;
            println!(
                "em jogo ({} quadros com o mundo na tela): {:.1} FPS | quadro {:.2} ms (máx {:.1}) | CPU {:.2} ms | extração {:.2} ms | desenho {:.2} ms",
                m.jogo_quadros,
                j / m.jogo_soma_dt.max(1e-9),
                m.jogo_soma_dt / j * 1000.0,
                m.jogo_max_dt * 1000.0,
                m.jogo_soma_cpu / j,
                m.jogo_soma_extracao / j,
                m.jogo_soma_desenho / j
            );
            println!(
                "malhas em jogo: até {} peça(s) de construção | peças/árvores/rochas {:.2} ms | malhas {:.2} ms (médias por quadro)",
                m.jogo_max_pecas,
                m.jogo_soma_pecas_ms / j,
                m.jogo_soma_malhas_ms / j
            );
        }
        println!(
            "simulação: passo médio {:.2} ms | tempo parado, não recuperado: {} passo(s) | tempo de jogo {:.1} s",
            metricas.passo_ms_medio, metricas.passos_descartados, self.jogo.tempo_s
        );
        println!(
            "ritmo: {} | passo {:.1} ms | custo p50 {:.2} ms p99 {:.2} ms | {} troca(s) | latência das entradas {:.1} ms (máx {:.1})",
            texto_ritmo(ritmo.modo),
            ritmo.dt_ms,
            ritmo.custo_p50_ms,
            ritmo.custo_p99_ms,
            ritmo.trocas,
            ritmo.latencia_entrada_ms,
            ritmo.latencia_entrada_max_ms
        );
        if m.tocando_quadros > 0 {
            println!(
                "interpolação visual: {} de {} quadros em tempo real desenharam entre dois passos (alpha médio {:.2})",
                m.interpolados,
                m.tocando_quadros,
                m.soma_alpha / m.tocando_quadros as f64
            );
        }
        if !scripts.host.is_empty() {
            println!(
                "scripts C#: host {} | {} script(s) | {} recarga(s) (última {} ms) | estado {} | {} diagnóstico(s)",
                scripts.host,
                scripts.scripts.len(),
                scripts.recargas,
                scripts.ultima_recarga_ms,
                scripts.estado,
                scripts.diagnosticos.len()
            );
        }
        println!("encerramento (scripts, gRPC e engine): {encerramento_ms:.0} ms");
        println!(
            "áudio: {} evento(s), {} fala(s), {} troca(s) de música | picos música {:.3} efeitos {:.3} vozes {:.3} interface {:.3}",
            audio.eventos,
            audio.falas,
            audio.trocas_musica,
            audio.picos_canais[0],
            audio.picos_canais[1],
            audio.picos_canais[2],
            audio.picos_canais[3]
        );
        if let Some(a) = &audio.arquivo {
            println!(
                "WAV: {} | {:.1} s | pico {:.4} ({:.1} dBFS) | RMS {:.4}",
                a.display(),
                audio.duracao_s,
                audio.pico,
                20.0 * audio.pico.max(1e-9).log10(),
                audio.rms
            );
        }
        if let Some(p) = &self.prints {
            println!(
                "prints: {prints} gravado(s) de {} pedido(s) em {}",
                p.pedidos(),
                p.pasta().display()
            );
        }
        if let Some(a) = self.controles.arquivo() {
            println!("controles do jogador: {}", a.display());
        }
        if let Some(a) = &self.arquivo_opcoes {
            println!("opções do jogador: {}", a.display());
        }
        println!("saves: {}", self.saves.pasta().display());
    }
}
