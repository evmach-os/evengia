//! Critério de pronto do jogo, medido pela engine:
//!
//! 1. compila e os arquivos são válidos;
//! 2. **regras**: todas as `testes/*.partida.ron`, sem janela, terminam no fim esperado, com ao menos
//!    uma vitória e uma derrota;
//! 3. **jogo de verdade**: `testes/real.roteiro.json` (menu, começar, mover, agir, pausa) sem erro de C#
//!    nem da engine, com a pausa e o HUD conferidos. Sem o arquivo, ele é feito dos controles;
//! 4. **desempenho**: 99% dos quadros em até 16,7 ms, em 1080p, em cada fase que tem partida vencida.

use crate::citacoes;
use crate::ferramentas::{Ferramentas, Saida};
use crate::partidas;
use crate::teclas;
use agents::playtest::roteiro;
use motor::{Cancelamento, Imagem};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;

/// Roteiro curto do jogo de verdade, relativo ao projeto.
pub(crate) const ROTEIRO_REAL: &str = "testes/real.roteiro.json";
/// Regra do aceite: 99% dos quadros até este tempo (60 quadros por segundo), ms.
const QUADRO_MAX_MS: f64 = 16.7;
/// Janela em que se mede.
const JANELA: [u64; 2] = [1920, 1080];
/// Cada medida, s. Todas precisam passar.
const MEDIDA_S: u64 = 5;
/// Medidas em cada fase.
const MEDIDAS_MAX: u32 = 4;
/// Quadros mínimos para uma medida valer.
const QUADROS_MINIMOS: u64 = 60;
/// Espera pelo carregamento, em consultas de meio segundo.
const CARREGAR_MAX: u32 = 240;

/// Um critério medido.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Criterio {
    /// Id estável.
    pub id: String,
    /// Nome para a tela.
    pub titulo: String,
    /// Passou.
    pub ok: bool,
    /// O que foi medido ou o que falhou.
    pub detalhe: String,
}

/// Resultado de uma verificação.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Relatorio {
    /// Critérios, na ordem.
    pub criterios: Vec<Criterio>,
    /// Quadros por segundo da pior medida.
    pub fps: Option<f64>,
    /// 99% dos quadros ficam abaixo, na pior medida, ms.
    pub p99_ms: Option<f64>,
    /// Parou no meio (cancelada ou recusada pelo usuário).
    pub interrompida: bool,
}

impl Relatorio {
    /// Todos os critérios passaram.
    pub fn aprovado(&self) -> bool {
        !self.interrompida && !self.criterios.is_empty() && self.criterios.iter().all(|c| c.ok)
    }

    /// Quantos passaram.
    pub fn passaram(&self) -> usize {
        self.criterios.iter().filter(|c| c.ok).count()
    }

    /// Texto para o agente.
    pub fn texto(&self) -> String {
        let mut t = String::from(if self.aprovado() {
            "Verificação: APROVADO"
        } else if self.interrompida {
            "Verificação: interrompida"
        } else {
            "Verificação: REPROVADO"
        });
        for c in &self.criterios {
            t.push_str(&format!(
                "\n[{}] {}: {}",
                if c.ok { "ok" } else { "falhou" },
                c.titulo,
                c.detalhe
            ));
        }
        t
    }

    fn por(&mut self, id: &str, titulo: &str, r: Result<String, String>) {
        let (ok, detalhe) = match r {
            Ok(d) => (true, d),
            Err(d) => (false, d),
        };
        self.criterios.push(Criterio {
            id: id.into(),
            titulo: titulo.into(),
            ok,
            detalhe,
        });
    }
}

/// Confere o que o roteiro real precisa ter e devolve os passos.
fn passos_do_roteiro(texto: &str, tem_menu: bool) -> Result<Vec<Value>, String> {
    let v: Value = serde_json::from_str(texto).map_err(|e| format!("`{ROTEIRO_REAL}`: {e}"))?;
    let passos = v["passos"].as_array().cloned().unwrap_or_default();
    let quantos = |k: &str| passos.iter().filter(|p| p.get(k).is_some()).count();
    let mut falta = Vec::new();
    if tem_menu && quantos("menu") == 0 {
        falta.push("começar pelo menu");
    }
    if passos.iter().filter(|p| aperta(p)).count() < 2 {
        falta.push("mover e usar a ação principal");
    }
    if quantos("print") == 0 {
        falta.push("tirar print do jogo");
    }
    if falta.is_empty() {
        Ok(passos)
    } else {
        Err(format!("`{ROTEIRO_REAL}` precisa {}", falta.join(", ")))
    }
}

/// O passo aperta alguma entrada de jogo (a pausa não conta).
fn aperta(p: &Value) -> bool {
    let e = &p["entrada"];
    let algum = |k: &str| e[k].as_array().is_some_and(|l| !l.is_empty());
    let acoes = e["acoes"].as_object().is_some_and(|o| !o.is_empty());
    let pausa = e["acoes"].get("pausa").is_some()
        || e["teclas"]
            .as_array()
            .is_some_and(|l| l.contains(&json!("esc")));
    !pausa
        && (acoes
            || ["teclas", "mouse_botoes", "botoes"]
                .iter()
                .any(|k| algum(k)))
}

/// Interrompeu: cancelado, ou o usuário recusou uma ferramenta.
struct Parou;

struct Medidor<'a> {
    ferramentas: &'a dyn Ferramentas,
    cancelar: &'a Cancelamento,
    etapa: &'a (dyn Fn(&str) + Send + Sync),
    imagens: Vec<Imagem>,
}

impl Medidor<'_> {
    async fn chamar(&self, nome: &str, args: Value) -> Result<Saida, Parou> {
        let ignorar = |_| {};
        tokio::select! {
            r = self.ferramentas.chamar(nome, args, &ignorar) => {
                if r.recusada { Err(Parou) } else { Ok(r) }
            }
            _ = self.cancelar.esperar() => Err(Parou),
        }
    }

    async fn compila(&self, r: &mut Relatorio) -> Result<bool, Parou> {
        (self.etapa)("compilando os scripts");
        let s = self.chamar("scripts_validar", json!({})).await?;
        let ok = !s.erro && s.dados["ok"] == true;
        r.por("compila", "Compila", se(ok, primeira(&s.texto), s.texto));
        (self.etapa)("validando os arquivos");
        let s = self.chamar("projeto_validar", json!({})).await?;
        let valido = !s.erro && s.dados["ok"] == true;
        r.por(
            "arquivos",
            "Arquivos válidos",
            se(valido, primeira(&s.texto), s.texto),
        );
        Ok(ok && valido)
    }

    /// Lê o roteiro real; se faltar, faz um dos controles e grava no projeto (com desfazer).
    async fn roteiro_real(&self, projeto: &Path) -> Result<Result<Vec<Value>, String>, Parou> {
        let tem_menu = roteiro::botao_de_comecar(projeto).is_some();
        let texto = match std::fs::read_to_string(projeto.join(ROTEIRO_REAL)) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let v = match roteiro::dos_controles(projeto) {
                    Ok(v) => v,
                    Err(e) => return Ok(Err(format!("não fiz `{ROTEIRO_REAL}`: {e}"))),
                };
                let t = serde_json::to_string_pretty(&v).unwrap_or_default();
                let args = json!({ "caminho": ROTEIRO_REAL, "conteudo": t });
                let s = self.chamar("arquivo_escrever", args).await?;
                if s.erro {
                    return Ok(Err(format!("não gravei `{ROTEIRO_REAL}`: {}", s.texto)));
                }
                t
            }
            Err(e) => return Ok(Err(format!("não li `{ROTEIRO_REAL}`: {e}"))),
        };
        Ok(passos_do_roteiro(&texto, tem_menu))
    }

    /// Joga o roteiro curto no jogo de verdade e confere a pausa e o HUD.
    async fn jogo_real(
        &mut self,
        passos: &[Value],
        erros: &mut Vec<String>,
    ) -> Result<Result<String, String>, Parou> {
        let a = self.chamar("jogo_abrir", json!({})).await?;
        if a.erro {
            return Ok(Err(format!("o jogo não abriu: {}", a.texto)));
        }
        // Num jogo com regra de vitória, o runtime não encerra o roteiro no último passo. Uma espera
        // que nunca vale encerra: chegar nela é ter feito todos.
        let mut todos = passos.to_vec();
        todos.push(json!({ "esperar": { "condicao": "false", "limite_s": 0.5 } }));
        let args = json!({ "passos": todos, "falhar_com_erros": true, "limite_s": 300.0 });
        let s = self.chamar("jogo_roteiro", args).await?;
        self.erros(erros).await?;
        self.imagens.extend(s.imagens);
        let feitos = s.dados["passo"].as_u64().unwrap_or(0) as usize;
        let com_erro = s.dados["erros"].as_array().is_some_and(|e| !e.is_empty());
        if feitos < passos.len() || com_erro {
            return Ok(Err(format!(
                "o roteiro parou no passo {} de {}. {}",
                feitos + 1,
                passos.len(),
                s.texto
            )));
        }
        let e = self
            .chamar("jogo_entrada", json!({ "acao": "pausa" }))
            .await?;
        if e.erro || e.dados["pausado"] != true {
            return Ok(Err(format!(
                "a ação `pausa` não pausou o jogo: {}",
                e.texto
            )));
        }
        self.chamar("jogo_entrada", json!({ "menu": "voltar" }))
            .await?;
        let mut j = self.chamar("jogo_estado", json!({})).await?;
        if j.dados["jogo_aberto"].take()["pausado"] != false {
            return Ok(Err("a pausa abriu, mas `voltar` não fecha".into()));
        }
        let h = self
            .chamar("jogo_entrada", json!({ "menu": "ver" }))
            .await?;
        let visiveis = h.dados["elementos"].as_array().map_or(0, Vec::len);
        if h.erro || visiveis == 0 {
            return Ok(Err("nenhum elemento de HUD na tela durante o jogo".into()));
        }
        if let Ok(p) = self.chamar("jogo_print", json!({})).await {
            self.imagens.extend(p.imagens);
        }
        Ok(Ok(format!(
            "{} passos, pausa abre e fecha, {visiveis} elemento(s) de HUD; confira os prints",
            passos.len()
        )))
    }

    /// Aperta interagir no jogo de verdade, ao lado de uma interação: um efeito por aperto, e o mesmo que
    /// tem nas regras. Só na primeira fase com interação.
    async fn teclas(
        &self,
        projeto: &Path,
        cenas: &[Option<String>],
        erros: &mut Vec<String>,
    ) -> Result<Result<String, String>, Parou> {
        const APERTOS: u64 = 1;
        let mut prova = None;
        for c in cenas.iter().flatten() {
            let (raiz, cena) = (projeto.to_path_buf(), c.clone());
            let r = tokio::task::spawn_blocking(move || teclas::preparar(&raiz, &cena)).await;
            match r {
                Ok(Ok(None)) => {}
                Ok(Ok(Some(p))) => {
                    prova = Some(p);
                    break;
                }
                Ok(Err(e)) => return Ok(Err(e)),
                Err(e) => return Ok(Err(e.to_string())),
            }
        }
        let Some(p) = prova else {
            return Ok(Ok("não se aplica: nenhuma fase tem interação".into()));
        };
        let a = self
            .chamar(
                "jogo_abrir",
                json!({ "cena": p.cena, "salvar_cena": false }),
            )
            .await?;
        if a.erro {
            return Ok(Err(format!("o jogo não abriu: {}", a.texto)));
        }
        if self.carregado().await?.is_none() {
            return Ok(Err("a fase não terminou de carregar".into()));
        }
        let e = self
            .chamar("jogo_entrada", json!({ "acao": "interagir" }))
            .await?;
        if e.erro {
            return Ok(Err(format!("a ação `interagir` falhou: {}", e.texto)));
        }
        self.chamar("jogo_entrada", json!({ "passos": [{ "quadros": 45 }] }))
            .await?;
        let mut s = self.chamar("jogo_estado", json!({})).await?;
        let jogo = s.dados["jogo_aberto"].take();
        let apertos = jogo["apertos_interagir"].as_u64().unwrap_or(0);
        let feitas = jogo["interacoes_feitas"].as_u64().unwrap_or(0);
        self.erros(erros).await?;
        if apertos != APERTOS || feitas != apertos {
            return Ok(Err(format!(
                "`{}`: {APERTOS} aperto, {apertos} contado(s) pelo jogo e {feitas} interação(ões) feita(s); tem de ser uma por aperto",
                p.interacao
            )));
        }
        if !p.depois.is_empty() {
            let passos: Vec<Value> = p
                .depois
                .iter()
                .map(|c| json!({ "conferir": { "condicao": c } }))
                .chain([json!({ "esperar": { "condicao": "false", "limite_s": 0.5 } })])
                .collect();
            let n = passos.len() - 1;
            let args = json!({ "passos": passos, "limite_s": 30.0, "falhar_com_erros": false });
            let s = self.chamar("jogo_roteiro", args).await?;
            let feitos = s.dados["passo"].as_u64().unwrap_or(0) as usize;
            if feitos < n {
                return Ok(Err(format!(
                    "`{}` pela tecla não deu o mesmo que nas regras: `{}` não vale no jogo",
                    p.interacao, p.depois[feitos]
                )));
            }
        }
        Ok(Ok(format!(
            "`{}`: um aperto, um efeito, igual ao das regras ({} conferência(s))",
            p.interacao,
            p.depois.len()
        )))
    }

    async fn erros(&self, erros: &mut Vec<String>) -> Result<(), Parou> {
        let s = self.chamar("jogo_erros", json!({})).await?;
        if s.erro {
            erros.push(format!("não consegui ler os erros do jogo: {}", s.texto));
            return Ok(());
        }
        let textos = s.dados["erros"].as_array().cloned().unwrap_or_default();
        let detalhes = s.dados["detalhes"].as_array().cloned().unwrap_or_default();
        for (i, t) in textos.iter().enumerate() {
            // Aviso não reprova.
            let aviso = detalhes
                .get(i)
                .is_some_and(|d| d["severidade"] == "warning");
            if let Some(t) = t.as_str().filter(|_| !aviso)
                && !erros.iter().any(|e| e == t)
            {
                erros.push(t.into());
            }
        }
        Ok(())
    }

    /// Espera a fase carregar e devolve a situação do jogo.
    async fn carregado(&self) -> Result<Option<Value>, Parou> {
        let mut prontas = 0;
        for _ in 0..CARREGAR_MAX {
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_millis(500)) => {}
                _ = self.cancelar.esperar() => return Err(Parou),
            }
            let mut s = self.chamar("jogo_estado", json!({})).await?;
            let jogo = s.dados["jogo_aberto"].take();
            // Duas seguidas: entre o menu e a fase há um instante sem carga.
            prontas = if jogo["carregando"] == false {
                prontas + 1
            } else {
                0
            };
            if prontas == 2 {
                return Ok(Some(jogo));
            }
        }
        Ok(None)
    }

    /// Mede uma fase em movimento, em tempo real, sem vsync, em 1080p e depois de carregar. A
    /// qualidade é a que o jogo escolhe para a placa.
    async fn desempenho(
        &self,
        cena: Option<&str>,
        passos: &[Value],
        r: &mut Relatorio,
    ) -> Result<Result<String, String>, Parou> {
        let movimento: Vec<&Value> = passos.iter().filter(|p| aperta(p)).collect();
        let [largura, altura] = JANELA;
        let mut abrir = json!({ "janela": format!("{largura}x{altura}"), "sem_vsync": true });
        if let Some(c) = cena {
            abrir["cena"] = json!(c);
        }
        let a = self.chamar("jogo_abrir", abrir).await?;
        if a.erro {
            return Ok(Err(format!("não medido: o jogo não abriu: {}", a.texto)));
        }
        // Repete as entradas do roteiro até cobrir todas as medidas.
        let repetido: Vec<&Value> = movimento.into_iter().cycle().take(400).collect();
        let args = json!({ "passos": repetido, "esperar": false, "limite_s": 180.0 });
        let s = self.chamar("jogo_roteiro", args).await?;
        let Some(tarefa) = s.dados["tarefa"].as_str().map(str::to_string) else {
            return Ok(Err(format!(
                "não medido: o roteiro não começou: {}",
                s.texto
            )));
        };
        let medido = self.medir(&tarefa, r).await;
        self.ferramentas.cancelar_tarefa(&tarefa);
        medido
    }

    async fn medir(
        &self,
        tarefa: &str,
        r: &mut Relatorio,
    ) -> Result<Result<String, String>, Parou> {
        let Some(jogo) = self.carregado().await? else {
            return Ok(Err("não medido: a fase não terminou de carregar".into()));
        };
        if jogo["janela"] != json!(JANELA) {
            return Ok(Err(format!(
                "não medido: a janela ficou em {}, e a medida é em 1920×1080",
                jogo["janela"]
            )));
        }
        let mut medidas = 0;
        let mut pior: Option<(f64, f64)> = None;
        for _ in 0..MEDIDAS_MAX {
            let s = self
                .chamar("jogo_desempenho", json!({ "segundos": MEDIDA_S }))
                .await?;
            let jogando = self
                .ferramentas
                .tarefa(tarefa)
                .is_some_and(|t| !t.fase.terminou());
            if !jogando {
                // A tela de fim é leve: essa medida não vale.
                break;
            }
            let numero = |k: &str| s.dados[k].as_f64().filter(|v| *v > 0.0);
            let quadros = s.dados["quadros"].as_u64().unwrap_or(0);
            let ocultos = s.dados["quadros_ocultos"].as_u64().unwrap_or(0);
            let (Some(fps), Some(p99)) = (numero("fps_medio"), numero("ms_p99")) else {
                return Ok(Err(format!("não medido: {}", s.texto)));
            };
            if quadros < QUADROS_MINIMOS || ocultos > 0 {
                return Ok(Err(format!(
                    "medida inválida: {quadros} quadros, {ocultos} com a janela escondida"
                )));
            }
            medidas += 1;
            pior = Some(pior.map_or((fps, p99), |(f, p)| (f.min(fps), p.max(p99))));
        }
        let Some((fps, p99)) = pior else {
            return Ok(Err(format!(
                "não medido: a partida acabou antes de {MEDIDA_S} s de jogo"
            )));
        };
        r.fps = Some(r.fps.map_or(fps, |v| v.min(fps)));
        r.p99_ms = Some(r.p99_ms.map_or(p99, |v| v.max(p99)));
        let texto = |k: &str| jogo[k].as_str().unwrap_or("não informada").to_string();
        let t = format!(
            "99% dos quadros em até {p99:.1} ms (o limite é {QUADRO_MAX_MS}), {fps:.0} quadros por segundo na pior de {medidas} medida(s) de {MEDIDA_S} s; 1920×1080 sem vsync, qualidade {}, {}",
            texto("qualidade"),
            texto("placa")
        );
        Ok(if p99 <= QUADRO_MAX_MS {
            Ok(t)
        } else {
            Err(format!(
                "{t}. Otimize e meça de novo: menos partículas ativas, qualidade menor, menor distância de desenho"
            ))
        })
    }

    async fn tudo(&mut self, projeto: &Path, r: &mut Relatorio) -> Result<(), Parou> {
        let compila = self.compila(r).await?;
        r.por(
            "textos",
            "Textos citam o que existe",
            citacoes::conferir(projeto),
        );
        if !compila {
            // Jogo que não compila não abre: não há o que medir.
            for (id, titulo) in [
                ("partidas", "Partidas gravadas"),
                ("vence", "Vence"),
                ("perde", "Perde"),
                ("real", "Jogo de verdade"),
                ("teclas", "Teclas"),
                ("sem_erros", "Roda sem erro"),
                ("desempenho", "Desempenho"),
            ] {
                r.por(
                    id,
                    titulo,
                    Err("não medido: corrija a compilação antes".into()),
                );
            }
            return Ok(());
        }
        (self.etapa)("jogando as partidas gravadas");
        let s = self.chamar(partidas::JOGAR, json!({})).await?;
        let (criterios, mut cenas) = partidas::avaliar(&s);
        for (id, titulo, c) in criterios {
            r.por(id, titulo, c);
        }
        if cenas.is_empty() {
            cenas.push(None);
        }

        let passos = match self.roteiro_real(projeto).await? {
            Ok(p) => p,
            Err(e) => {
                r.por("real", "Jogo de verdade", Err(e));
                for (id, titulo) in [
                    ("teclas", "Teclas"),
                    ("sem_erros", "Roda sem erro"),
                    ("desempenho", "Desempenho"),
                ] {
                    r.por(
                        id,
                        titulo,
                        Err("não medido: falta o roteiro do jogo de verdade".into()),
                    );
                }
                return Ok(());
            }
        };
        let mut erros = Vec::new();
        (self.etapa)("jogando no jogo de verdade");
        let real = self.jogo_real(&passos, &mut erros).await?;
        let mut abriu = real.is_ok();
        r.por("real", "Jogo de verdade", real);
        (self.etapa)("apertando a tecla de interagir");
        let t = self.teclas(projeto, &cenas, &mut erros).await?;
        r.por("teclas", "Teclas", t);

        let (mut medidas, mut passou) = (Vec::new(), true);
        for c in &cenas {
            let nome = c.as_deref().unwrap_or("cena inicial");
            (self.etapa)(&format!("medindo o desempenho: {nome}"));
            let d = self.desempenho(c.as_deref(), &passos, r).await?;
            self.erros(&mut erros).await?;
            passou &= d.is_ok();
            medidas.push(format!("{nome}: {}", d.unwrap_or_else(|e| e)));
        }
        abriu |= r.fps.is_some();
        r.por(
            "sem_erros",
            "Roda sem erro",
            if erros.is_empty() && abriu {
                Ok("nenhum erro de C# nem da engine no jogo de verdade".into())
            } else if erros.is_empty() {
                Err("o jogo não chegou a rodar".into())
            } else {
                Err(erros.join("\n"))
            },
        );
        let medidas = medidas.join("\n");
        r.por(
            "desempenho",
            "Desempenho",
            se(passou, medidas.clone(), medidas),
        );
        Ok(())
    }
}

fn primeira(t: &str) -> String {
    t.lines().next().unwrap_or_default().to_string()
}

fn se(ok: bool, sim: String, nao: String) -> Result<String, String> {
    if ok { Ok(sim) } else { Err(nao) }
}

/// Mede o jogo do projeto. Devolve também os prints do jogo de verdade. As ferramentas passam
/// pelas permissões normais: recusada, a verificação para e diz.
pub async fn verificar(
    ferramentas: &dyn Ferramentas,
    projeto: &Path,
    cancelar: &Cancelamento,
    etapa: &(dyn Fn(&str) + Send + Sync),
) -> (Relatorio, Vec<Imagem>) {
    let mut m = Medidor {
        ferramentas,
        cancelar,
        etapa,
        imagens: Vec::new(),
    };
    let mut r = Relatorio::default();
    if m.tudo(projeto, &mut r).await.is_err() {
        r.interrompida = true;
    }
    let ignorar = |_| {};
    ferramentas.chamar("jogo_fechar", json!({}), &ignorar).await;
    (r, m.imagens)
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn roteiro_real_precisa_de_menu_acao_e_print() {
        let bom = r#"{"passos":[{"menu":{"acionar":"jogar"}},{"entrada":{"teclas":["w"]}},
            {"entrada":{"acoes":{"atacar":1}}},{"print":"jogo"}]}"#;
        assert_eq!(passos_do_roteiro(bom, true).map(|p| p.len()), Ok(4));
        // A pausa e a espera vazia não contam como jogar.
        let vazio = r#"{"passos":[{"entrada":{"quadros":60}},{"entrada":{"acoes":{"pausa":1}}}]}"#;
        let e = passos_do_roteiro(vazio, true).unwrap_err();
        assert!(
            e.contains("menu") && e.contains("mover") && e.contains("print"),
            "{e}"
        );
        assert!(
            !passos_do_roteiro(vazio, false)
                .unwrap_err()
                .contains("menu")
        );
        assert!(passos_do_roteiro("{", false).is_err());
    }
}
