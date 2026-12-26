//! Bancada dos testes do agente: motor, ferramentas e desfazer simulados, com o livro de gastos de
//! verdade numa pasta temporária.

#![allow(dead_code)]

use estudio::*;
use mcp::consentimento::Teto;
use mcp::{
    BoxFuture, Consentimento, DescricaoFerramenta, EstadoTarefa, FaseTarefa, ProgressoChamada,
    ToolGroup,
};
use motor::simulado::{MotorSimulado, Passo};
use motor::{Capacidades, Funcao, Mensagem, ModeloInfo, Motor, Parte, Preco};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

/// Pasta própria de cada teste, apagada no fim.
pub struct Pasta(PathBuf);

impl Pasta {
    fn nova(nome: &str) -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let p = std::env::temp_dir().join(format!(
            "evengia-estudio-{nome}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(p.join("projeto")).unwrap();
        Self(p)
    }

    pub fn projeto(&self) -> PathBuf {
        self.0.join("projeto")
    }
}

impl Drop for Pasta {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

type Resposta = Box<dyn Fn(&str, &Value) -> Saida + Send + Sync>;

/// Ferramentas que respondem por uma função. `demorada` nunca termina.
pub struct Falsas {
    responder: Resposta,
    chamadas: Mutex<Vec<String>>,
    pub tarefas: Mutex<Vec<EstadoTarefa>>,
    pub autonomo: bool,
}

impl Falsas {
    pub fn novas(responder: impl Fn(&str, &Value) -> Saida + Send + Sync + 'static) -> Self {
        Self {
            responder: Box::new(responder),
            chamadas: Mutex::default(),
            tarefas: Mutex::default(),
            autonomo: false,
        }
    }

    /// O que ela responderia, sem anotar a chamada.
    pub fn responder(&self, nome: &str, args: &Value) -> Saida {
        (self.responder)(nome, args)
    }

    /// Nomes chamados, em ordem.
    pub fn nomes(&self) -> Vec<String> {
        self.chamadas.lock().unwrap().clone()
    }
}

pub fn eco() -> Falsas {
    Falsas::novas(|nome, _| Saida::ok(format!("{nome} feito")))
}

impl Ferramentas for Falsas {
    fn catalogo(&self) -> Vec<DescricaoFerramenta> {
        [
            ("arquivo_ler", true),
            ("arquivo_escrever", false),
            ("asset_imagem", false),
            ("demorada", false),
        ]
        .iter()
        .map(|(nome, leitura)| DescricaoFerramenta {
            nome: (*nome).into(),
            titulo: String::new(),
            descricao: "teste".into(),
            esquema: json!({ "type": "object" }),
            grupo: ToolGroup::Codigo,
            somente_leitura: *leitura,
        })
        .collect()
    }

    fn chamar<'a>(
        &'a self,
        nome: &'a str,
        argumentos: Value,
        _: &'a (dyn Fn(ProgressoChamada) + Send + Sync),
    ) -> BoxFuture<'a, Saida> {
        Box::pin(async move {
            self.chamadas.lock().unwrap().push(nome.into());
            if nome == "demorada" {
                std::future::pending::<()>().await;
            }
            (self.responder)(nome, &argumentos)
        })
    }

    fn tarefa(&self, id: &str) -> Option<EstadoTarefa> {
        // O roteiro da medida de desempenho está sempre jogando.
        if id == "roteiro" {
            return Some(EstadoTarefa {
                id: id.into(),
                tipo: "jogo_roteiro".into(),
                titulo: String::new(),
                fase: FaseTarefa::Rodando,
                progresso: 0.0,
                mensagem: String::new(),
                segundos: 0.0,
            });
        }
        let t = self.tarefas.lock().unwrap();
        t.iter().find(|t| t.id == id).cloned()
    }

    fn resultado(&self, id: &str) -> Option<Saida> {
        self.tarefa(id)
            .filter(|t| t.fase == FaseTarefa::Concluida)
            .map(|_| Saida::ok(format!("arquivo de {id} pronto")))
    }

    fn cancelar_tarefa(&self, id: &str) {
        for t in self.tarefas.lock().unwrap().iter_mut() {
            if t.id == id {
                t.fase = FaseTarefa::Cancelada;
            }
        }
    }

    fn autonomo(&self) -> bool {
        self.autonomo
    }
}

/// Desfazer que só anota o que foi pedido.
#[derive(Default)]
pub struct DesfazerFalso(pub Mutex<Vec<Marca>>);

impl Desfazivel for DesfazerFalso {
    fn marca(&self) -> Marca {
        Marca {
            cena: Some(7),
            arquivos: None,
        }
    }

    fn desfazer_ate(&self, marca: Marca) -> Result<usize, String> {
        self.0.lock().unwrap().push(marca);
        Ok(2)
    }
}

pub fn modelo_local() -> ModeloInfo {
    ModeloInfo {
        id: "local".into(),
        funcoes: [Funcao::Conversa].into(),
        padrao_em: [Funcao::Conversa].into(),
        online: Some(false),
        contexto_max: 100_000,
        capacidades: Capacidades {
            ferramentas: true,
            imagem: true,
            ..Default::default()
        },
        ..Default::default()
    }
}

/// Modelo online; `preco` por milhão de tokens de entrada e de saída.
pub fn modelo_online(preco: Option<(f64, f64)>) -> ModeloInfo {
    ModeloInfo {
        id: "nuvem".into(),
        online: Some(true),
        preco: preco.map(|(entrada_por_milhao, saida_por_milhao)| Preco {
            entrada_por_milhao,
            saida_por_milhao,
            por_geracao: 0.0,
        }),
        ..modelo_local()
    }
}

pub struct Bancada {
    pub motor: MotorSimulado,
    pub ferramentas: Arc<Falsas>,
    pub desfazer: Arc<DesfazerFalso>,
    pub gastos: Consentimento,
    pub tela: Tela,
    pub controle: ControleTurno,
    pub config: Config,
    pub pasta: Pasta,
}

impl Bancada {
    /// Com o modelo local.
    pub fn nova(nome: &str, roteiro: Vec<Passo>, ferramentas: Falsas) -> Self {
        Self::com_modelo(nome, roteiro, ferramentas, modelo_local())
    }

    pub fn com_modelo(
        nome: &str,
        roteiro: Vec<Passo>,
        ferramentas: Falsas,
        modelo: ModeloInfo,
    ) -> Self {
        let pasta = Pasta::nova(nome);
        Self {
            motor: MotorSimulado::novo(roteiro).com_modelos(vec![modelo]),
            ferramentas: Arc::new(ferramentas),
            desfazer: Arc::default(),
            gastos: Consentimento::em(&pasta.0.join("usuario"), &pasta.projeto()),
            tela: Tela::nova(Arc::new(|| {})),
            controle: ControleTurno::default(),
            // O laço do agente é o que a bancada prova; o modo guiado tem testes próprios.
            config: Config {
                modo: Modo::Livre,
                ..Default::default()
            },
            pasta,
        }
    }

    pub fn partes(&self) -> Partes {
        let motor = Motor::com_transporte(Arc::new(self.motor.clone()));
        motor.definir_fiscal(Some(fiscal_do_projeto(self.gastos.clone())));
        Partes {
            projeto: self.pasta.projeto(),
            motor,
            ferramentas: self.ferramentas.clone(),
            desfazer: self.desfazer.clone(),
            gastos: self.gastos.clone(),
            tela: self.tela.clone(),
            controle: self.controle.clone(),
            config: self.config.clone(),
        }
    }

    pub fn agente(&self) -> Agente {
        Agente::novo(self.partes()).unwrap()
    }

    pub fn teto(&self, usd: f64, tokens: Option<u64>) {
        self.gastos.definir_teto(Teto { usd, tokens }).unwrap();
    }

    /// Avisos mostrados ao usuário.
    pub fn avisos(&self) -> String {
        let v = self.tela.ver();
        v.itens
            .iter()
            .filter_map(|i| match &i.tipo {
                TipoItem::Aviso { texto, .. } => Some(texto.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Resultados de ferramenta que o motor recebeu.
    pub fn resultados(&self) -> Vec<String> {
        resultados(&self.motor.conversa())
    }
}

pub fn resultados(ms: &[Mensagem]) -> Vec<String> {
    ms.iter()
        .flat_map(|m| &m.partes)
        .filter_map(|p| match p {
            Parte::Resultado(r) => Some(r.conteudo.clone()),
            _ => None,
        })
        .collect()
}
