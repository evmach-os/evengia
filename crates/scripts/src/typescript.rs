//! TypeScript e JavaScript sem Node: o oxc tira os tipos dos `.ts`, os `.js` vão como estão, e o QuickJS-ng (rquickjs)
//! roda. `import` só alcança `scripts/`; não há disco,
//! rede nem temporizadores. As linhas dos erros voltam ao `.ts` pelo mapa de fontes.

use crate::dinamico::funcoes;
use crate::relogio::Relogio;
use crate::roteiro::{Fontes, Gancho, Interprete, Momento, Script, a_cada, nome_do_arquivo};
use api::ScriptDiagnostic;
use api::scripts::Chamadas;
use oxc_allocator::Allocator;
use oxc_codegen::{Codegen, CodegenOptions};
use oxc_parser::Parser;
use oxc_semantic::SemanticBuilder;
use oxc_span::SourceType;
use oxc_transformer::{TransformOptions, Transformer};
use rquickjs::loader::{ImportAttributes, Loader, Resolver};
use rquickjs::module::Declared;
use rquickjs::{Context, Ctx, Exception, Function, Module, Persistent, Runtime};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use world::project::linguagem::Linguagem;

/// Memória dos scripts.
const MEMORIA: usize = 256 << 20;
/// Pilha dos scripts; a da thread da simulação tem 2 MB.
const PILHA: usize = 512 << 10;

/// Linha do JavaScript (a partir de 0) → linha e coluna no `.ts` (a partir de 1), por posição da coluna.
type Mapa = BTreeMap<u32, Vec<(u32, u32, u32)>>;

/// Função do JavaScript guardada entre chamadas.
#[derive(Clone)]
struct Guardada(Persistent<Function<'static>>);

// SAFETY: só é usada dentro de `Context::with`, que tranca o motor, e é solta antes dele; `Runtime` e `Context` já são
// `Send` (feature `parallel`).
unsafe impl Send for Guardada {}

pub struct InterpreteTs {
    // antes do contexto: quem guarda valor do JavaScript é solto primeiro
    chamar: Option<Guardada>,
    mapas: BTreeMap<String, Mapa>,
    relogio: Arc<Relogio>,
    contexto: Context,
    _runtime: Runtime,
}

fn erro(arquivo: &str, linha: u32, coluna: u32, mensagem: String) -> ScriptDiagnostic {
    ScriptDiagnostic {
        arquivo: arquivo.into(),
        linha,
        coluna,
        severidade: "error".into(),
        codigo: "EVS0030".into(),
        mensagem,
    }
}

/// Linha e coluna (a partir de 1) de uma posição do texto.
fn posicao(texto: &str, byte: usize) -> (u32, u32) {
    let antes = texto.get(..byte.min(texto.len())).unwrap_or(texto);
    let linha = antes.matches('\n').count() as u32 + 1;
    let coluna = antes.rsplit('\n').next().map_or(0, |l| l.chars().count()) as u32 + 1;
    (linha, coluna)
}

/// JavaScript e mapa de linhas de um arquivo. `.js` não muda, e o mapa vazio diz que as linhas são as dele.
fn converter(arquivo: &str, texto: &str) -> Result<(String, Mapa), Vec<ScriptDiagnostic>> {
    if arquivo.ends_with(".js") {
        return Ok((texto.to_string(), Mapa::new()));
    }
    let caminho = Path::new(arquivo);
    let alocador = Allocator::default();
    let diagnosticos = |ds: &[(String, usize)]| {
        ds.iter()
            .map(|(m, byte)| {
                let (l, c) = posicao(texto, *byte);
                erro(arquivo, l, c, m.clone())
            })
            .collect::<Vec<_>>()
    };
    macro_rules! conferir {
        ($d:expr) => {{
            let v: Vec<(String, usize)> = $d
                .iter()
                .map(|e| {
                    let byte = e.labels.iter().next().map_or(0, |l| l.offset() as usize);
                    (e.message.to_string(), byte)
                })
                .collect();
            if !v.is_empty() {
                return Err(diagnosticos(&v));
            }
        }};
    }
    let lido = Parser::new(&alocador, texto, SourceType::ts()).parse();
    conferir!(lido.diagnostics);
    let mut programa = lido.program;
    let semantica = SemanticBuilder::new().with_enum_eval(true).build(&programa);
    conferir!(semantica.diagnostics);
    let escopos = semantica.semantic.into_scoping();
    let convertido = Transformer::new(&alocador, caminho, &TransformOptions::default())
        .build_with_scoping(escopos, &mut programa);
    conferir!(convertido.diagnostics);
    let saida = Codegen::new()
        .with_options(CodegenOptions {
            source_map_path: Some(caminho.to_path_buf()),
            ..Default::default()
        })
        .build(&programa);
    let mut mapa = Mapa::new();
    if let Some(m) = &saida.map {
        for t in m.get_tokens() {
            mapa.entry(t.get_dst_line()).or_default().push((
                t.get_dst_col(),
                t.get_src_line() + 1,
                t.get_src_col() + 1,
            ));
        }
    }
    Ok((saida.code, mapa))
}

struct Pasta(Arc<BTreeMap<String, String>>);

impl Resolver for Pasta {
    fn resolve<'js>(
        &mut self,
        _ctx: &Ctx<'js>,
        base: &str,
        nome: &str,
        _atributos: Option<ImportAttributes<'js>>,
    ) -> rquickjs::Result<String> {
        let mut partes: Vec<&str> = if nome.starts_with('.') {
            base.split('/').rev().skip(1).collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        partes.reverse();
        for p in nome.split('/') {
            match p {
                "." | "" => {}
                ".." => {
                    partes.pop();
                }
                p => partes.push(p),
            }
        }
        let junto = partes.join("/");
        let sem_js = junto.strip_suffix(".js").unwrap_or(&junto);
        [
            junto.clone(),
            format!("{sem_js}.ts"),
            format!("{sem_js}.js"),
        ]
        .into_iter()
        .find(|c| self.0.contains_key(c))
        .ok_or_else(|| rquickjs::Error::new_resolving_message(base, nome, "não existe em scripts/"))
    }
}

impl Loader for Pasta {
    fn load<'js>(
        &mut self,
        ctx: &Ctx<'js>,
        nome: &str,
        _atributos: Option<ImportAttributes<'js>>,
    ) -> rquickjs::Result<Module<'js, Declared>> {
        let codigo = self
            .0
            .get(nome)
            .ok_or_else(|| rquickjs::Error::new_loading(nome))?;
        Module::declare(ctx.clone(), nome, codigo.as_str())
    }
}

impl InterpreteTs {
    /// `(arquivo, linha, coluna)` do primeiro quadro da pilha que está num script.
    fn onde(&self, pilha: &str) -> Option<(String, u32, u32)> {
        pilha.lines().find_map(|l| {
            let (arquivo, mapa) = self
                .mapas
                .iter()
                .filter(|(a, _)| l.contains(&format!("{a}:")))
                .max_by_key(|(a, _)| a.len())?;
            let resto = l.rsplit_once(&format!("{arquivo}:"))?.1;
            let mut n = resto
                .split(|c: char| !c.is_ascii_digit())
                .map_while(|x| x.parse::<u32>().ok());
            let (linha, coluna) = (n.next()?, n.next().unwrap_or(1));
            if mapa.is_empty() {
                return Some((arquivo.clone(), linha, coluna));
            }
            // o trecho sem posição própria herda a da linha anterior
            let (_, trechos) = mapa.range(..=linha.saturating_sub(1)).next_back()?;
            let t = trechos
                .iter()
                .rev()
                .find(|t| t.0 < coluna)
                .or(trechos.first())?;
            Some((arquivo.clone(), t.1, t.2))
        })
    }

    /// A exceção pendente, com o lugar no `.ts`.
    fn pendente(&self, ctx: &Ctx, e: &rquickjs::Error) -> ScriptDiagnostic {
        if !e.is_exception() {
            return erro("", 0, 0, e.to_string());
        }
        let v = ctx.catch();
        let (mensagem, pilha) = match v.as_exception() {
            Some(x) => (
                x.message().unwrap_or_default(),
                x.stack().unwrap_or_default(),
            ),
            None => (
                ctx.json_stringify(v)
                    .ok()
                    .flatten()
                    .and_then(|s| s.to_string().ok())
                    .unwrap_or_else(|| "exceção".into()),
                String::new(),
            ),
        };
        let mensagem = if self.relogio.estourou() {
            "passou do tempo máximo e foi interrompido (laço infinito?)".into()
        } else {
            mensagem
        };
        match self.onde(&pilha) {
            Some((a, l, c)) => erro(&a, l, c, mensagem),
            None => erro("", 0, 0, mensagem),
        }
    }

    fn preparar(&self, ctx: &Ctx, chamadas: &Chamadas) -> rquickjs::Result<()> {
        let g = ctx.globals();
        let (c, r) = (chamadas.clone(), self.relogio.clone());
        g.set(
            "__api",
            Function::new(
                ctx.clone(),
                move |ctx: Ctx<'_>, i: usize, pedido: String| {
                    chamar_api(&c, &r, i, &pedido).map_err(|m| Exception::throw_message(&ctx, &m))
                },
            )?,
        )?;
        let lista: Vec<serde_json::Value> = funcoes()
            .iter()
            .map(|f| serde_json::json!([f.servico, f.nome]))
            .collect();
        g.set(
            "__funcoes",
            ctx.json_parse(serde_json::Value::from(lista).to_string())?,
        )?;
        ctx.eval::<(), _>(include_str!("preambulo.js"))
    }
}

fn chamar_api(c: &Chamadas, r: &Relogio, i: usize, pedido: &str) -> Result<String, String> {
    let f = funcoes().get(i).ok_or("função desconhecida")?;
    let json = serde_json::from_str(pedido).map_err(|e| e.to_string())?;
    let bytes = f.codificar(&json)?;
    let t = Instant::now();
    let resposta = c.chamar(f.numero, &bytes, Duration::from_secs(30));
    r.descontar(t.elapsed());
    let resposta = resposta.map_err(|e| format!("{}.{}: {e}", f.servico, f.nome))?;
    Ok(f.decodificar(&resposta)?.to_string())
}

impl Interprete for InterpreteTs {
    const LINGUAGEM: Linguagem = Linguagem::TypeScript;

    fn carregar(
        fontes: &Fontes,
        chamadas: &Chamadas,
        relogio: &Arc<Relogio>,
    ) -> Result<(Self, Vec<Script>), Vec<ScriptDiagnostic>> {
        let (mut codigos, mut mapas, mut erros) = (BTreeMap::new(), BTreeMap::new(), Vec::new());
        for (arquivo, texto) in fontes {
            match converter(arquivo, texto) {
                Ok((codigo, mapa)) => {
                    codigos.insert(arquivo.clone(), codigo);
                    mapas.insert(arquivo.clone(), mapa);
                }
                Err(e) => erros.extend(e),
            }
        }
        if !erros.is_empty() {
            return Err(erros);
        }
        let geral = |e: rquickjs::Error| vec![erro("", 0, 0, e.to_string())];
        let runtime = Runtime::new().map_err(geral)?;
        runtime.set_memory_limit(MEMORIA);
        runtime.set_max_stack_size(PILHA);
        let codigos = Arc::new(codigos);
        runtime.set_loader(Pasta(codigos.clone()), Pasta(codigos.clone()));
        let r = relogio.clone();
        runtime.set_interrupt_handler(Some(Box::new(move || r.conferir())));
        let contexto = Context::full(&runtime).map_err(geral)?;
        let mut eu = Self {
            chamar: None,
            mapas,
            relogio: relogio.clone(),
            contexto: contexto.clone(),
            _runtime: runtime,
        };
        let r = contexto.with(|ctx| {
            relogio.comecar(Duration::from_secs(5));
            eu.preparar(&ctx, chamadas)
                .map_err(|e| vec![eu.pendente(&ctx, &e)])?;
            let (mut scripts, mut erros) = (Vec::new(), Vec::new());
            for arquivo in codigos.keys() {
                relogio.comecar(Duration::from_secs(5));
                match abrir(&ctx, arquivo) {
                    Ok(s) => scripts.extend(s),
                    Err(e) => erros.push(eu.pendente(&ctx, &e)),
                }
            }
            if !erros.is_empty() {
                return Err(erros);
            }
            let chamar: Function = ctx
                .globals()
                .get("__chamar")
                .map_err(|e| vec![eu.pendente(&ctx, &e)])?;
            for nome in ["__api", "__funcoes", "__abrir", "__chamar"] {
                let _ = ctx.globals().remove(nome);
            }
            Ok((Guardada(Persistent::save(&ctx, chamar)), scripts))
        });
        let (chamar, scripts) = r?;
        eu.chamar = Some(chamar);
        Ok((eu, scripts))
    }

    fn chamar(&mut self, script: &Script, g: Gancho, m: Momento) -> Result<(), String> {
        let Some(chamar) = self.chamar.clone() else {
            return Ok(());
        };
        let argumento = match g {
            Gancho::Tique(dt) => dt.to_string(),
            Gancho::Evento(e) => crate::evento_json(e).to_string(),
            _ => "null".into(),
        };
        self.contexto.with(|ctx| {
            let r = chamar
                .0
                .restore(&ctx)
                .and_then(|f| {
                    f.call::<_, ()>((
                        script.numero,
                        g.nome(),
                        script.nome.as_str(),
                        m.passo as f64,
                        m.tempo_s,
                        m.perdido_s,
                        argumento,
                    ))
                })
                .map_err(|e| self.pendente(&ctx, &e));
            // continuações de `async`: rodam no mesmo ponto fixo
            while ctx.drain_jobs().is_err() {}
            r.map_err(|d| match d.arquivo.is_empty() {
                true => d.mensagem,
                false => format!("{}:{}: {}", d.arquivo, d.linha, d.mensagem),
            })
        })
    }
}

fn abrir(ctx: &Ctx, arquivo: &str) -> rquickjs::Result<Option<Script>> {
    let promessa = Module::import(ctx, arquivo)?;
    let modulo: rquickjs::Object = promessa.finish()?;
    let f: Function = ctx.globals().get("__abrir")?;
    let achado: Option<String> = f.call((modulo,))?;
    let Some(achado) = achado else {
        return Ok(None);
    };
    let j: serde_json::Value = serde_json::from_str(&achado).unwrap_or_default();
    Ok(Some(Script {
        nome: j["name"]
            .as_str()
            .map_or_else(|| nome_do_arquivo(arquivo), str::to_string),
        ordem: j["order"].as_f64().unwrap_or(0.0) as i64,
        critico: j["priority"] == "critical",
        cada: a_cada(j["every"].as_f64(), j["priority"] == "critical"),
        numero: j["numero"].as_u64().unwrap_or(0) as usize,
    }))
}
