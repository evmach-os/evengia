//! Máquina do roteiro do canal de controle: um passo depois do outro, com vitória, derrota e
//! limite de tempo olhados em todo quadro.

use super::{JogoControlado, PrintEmCurso, TocadorEntradas};
use crossbeam_channel::TryRecvError;
use runtime::controle::{
    AcaoMenu, EstadoRoteiro, FaseRoteiro, LINHA_MAX, PassoRoteiro, PrintJogo, RoteiroJogo,
};

/// Limite de tempo quando o roteiro não diz, s.
const LIMITE_PADRAO_S: f64 = 120.0;
/// Quanto um passo de menu espera o elemento aparecer, s.
const ESPERA_MENU_S: f64 = 5.0;
/// Quanto um print pode demorar, s.
const ESPERA_PRINT_S: f64 = 10.0;
/// Quadros depois de uma ação de menu (a tela muda no quadro seguinte).
const QUADROS_MENU: u64 = 2;
/// Soma dos prints em base64 que cabe numa resposta.
const PRINTS_BYTES_MAX: usize = LINHA_MAX - (1 << 20);

/// O que o passo atual está fazendo.
#[derive(Debug)]
enum Andamento {
    /// Ainda não começou.
    Novo,
    Entradas(TocadorEntradas),
    /// A ação foi feita; segue no quadro dado.
    MenuFeito(u64),
    Print(String, PrintEmCurso),
}

/// Roteiro em andamento.
#[derive(Debug)]
pub struct Roteiro {
    r: RoteiroJogo,
    passo: usize,
    andamento: Andamento,
    inicio: f64,
    fim: Option<f64>,
    passo_inicio: f64,
    /// Leitura do mundo no começo do passo: uma condição só vale se avaliada depois dela.
    passo_leitura: u64,
    /// Leitura do mundo no começo do roteiro.
    leitura_inicial: u64,
    fase: FaseRoteiro,
    motivo: String,
    /// Último erro de avaliação da condição que o passo espera.
    erro_condicao: Option<String>,
    prints: Vec<(String, PrintJogo)>,
    prints_bytes: usize,
    /// O jogo foi visto sem resultado: um resultado de antes do roteiro não conta.
    partida_aberta: bool,
    resultado: String,
    log_desde: u64,
}

impl Roteiro {
    /// Confere e começa.
    pub fn new(r: RoteiroJogo, agora: f64, leitura: u64) -> Result<Self, String> {
        if !r.limite_s.is_finite() || r.limite_s < 0.0 {
            return Err("`limite_s` precisa ser zero ou mais".into());
        }
        let conferir = |onde: &str, c: &str| {
            game::cond::check(c).map_err(|e| format!("{onde}: condição inválida: {}", e.apontar()))
        };
        for (nome, c) in [("vitoria", &r.vitoria), ("derrota", &r.derrota)] {
            if !c.trim().is_empty() {
                conferir(nome, c)?;
            }
        }
        for (i, p) in r.passos.iter().enumerate() {
            let onde = format!("passo {i}");
            match p {
                PassoRoteiro::Entrada(e) => {
                    TocadorEntradas::new(std::slice::from_ref(e))
                        .map_err(|m| format!("{onde}: {m}"))?;
                }
                PassoRoteiro::Esperar { condicao, limite_s } => {
                    if !limite_s.is_finite() || *limite_s <= 0.0 {
                        return Err(format!("{onde}: `limite_s` precisa ser maior que zero"));
                    }
                    conferir(&onde, condicao)?;
                }
                PassoRoteiro::Conferir { condicao } => conferir(&onde, condicao)?,
                PassoRoteiro::Menu(_) | PassoRoteiro::Print(_) => {}
            }
        }
        Ok(Self {
            r,
            passo: 0,
            andamento: Andamento::Novo,
            inicio: agora,
            fim: None,
            passo_inicio: agora,
            passo_leitura: leitura,
            leitura_inicial: leitura,
            fase: FaseRoteiro::Rodando,
            motivo: String::new(),
            erro_condicao: None,
            prints: Vec::new(),
            prints_bytes: 0,
            partida_aberta: false,
            resultado: String::new(),
            log_desde: 0,
        })
    }

    /// Erros do log só contam depois desta sequência.
    pub fn marcar_log(&mut self, seq: u64) {
        self.log_desde = seq;
    }

    /// Sequência de [`Roteiro::marcar_log`].
    pub fn log_desde(&self) -> u64 {
        self.log_desde
    }

    /// O roteiro falha com erros de C# ou da engine.
    pub fn quer_erros(&self) -> bool {
        self.r.falhar_com_erros
    }

    /// Condições a avaliar na próxima leitura do mundo.
    pub fn condicoes(&self) -> Vec<String> {
        let do_passo = match self.r.passos.get(self.passo) {
            Some(PassoRoteiro::Esperar { condicao, .. } | PassoRoteiro::Conferir { condicao }) => {
                Some(condicao)
            }
            _ => None,
        };
        [&self.r.vitoria, &self.r.derrota]
            .into_iter()
            .chain(do_passo)
            .filter(|c| !c.trim().is_empty())
            .cloned()
            .collect()
    }

    /// Andamento.
    pub fn estado(&self, agora: f64) -> EstadoRoteiro {
        EstadoRoteiro {
            fase: self.fase,
            passo: self.passo as u32,
            passos: self.r.passos.len() as u32,
            segundos: (self.fim.unwrap_or(agora) - self.inicio) as f32,
            motivo: self.motivo.clone(),
            resultado: self.resultado.clone(),
            erros: Vec::new(),
            prints: if self.fase == FaseRoteiro::Rodando {
                Vec::new()
            } else {
                self.prints.clone()
            },
        }
    }

    /// Interrompe.
    pub fn cancelar(&mut self) {
        self.terminar(FaseRoteiro::Cancelado, "cancelado");
    }

    fn terminar(&mut self, fase: FaseRoteiro, motivo: impl Into<String>) {
        self.fase = fase;
        self.motivo = motivo.into();
    }

    fn falhar(&mut self, motivo: impl std::fmt::Display) {
        let m = format!("passo {}: {motivo}", self.passo);
        self.terminar(FaseRoteiro::Falha, m);
    }

    fn avancar(&mut self, jogo: &dyn JogoControlado) {
        self.passo += 1;
        self.andamento = Andamento::Novo;
        self.passo_inicio = jogo.agora();
        self.passo_leitura = jogo.leitura();
        self.erro_condicao = None;
    }

    /// Um quadro. `erro` = erro novo de C# ou da engine. Devolve `true` quando terminou.
    pub fn quadro(&mut self, jogo: &mut dyn JogoControlado, erro: Option<String>) -> bool {
        self.conferir_fim(jogo, erro);
        if self.fase == FaseRoteiro::Rodando {
            self.andar(jogo);
        }
        if self.fase == FaseRoteiro::Rodando {
            return false;
        }
        self.fim.get_or_insert(jogo.agora());
        true
    }

    fn conferir_fim(&mut self, jogo: &dyn JogoControlado, erro: Option<String>) {
        let resultado = jogo.estado().resultado;
        self.partida_aberta |= resultado.is_empty();
        if self.partida_aberta {
            self.resultado.clone_from(&resultado);
        }
        if let Some(e) = erro {
            return self.terminar(FaseRoteiro::Falha, format!("erro no jogo: {e}"));
        }
        let nova = jogo.leitura() > self.leitura_inicial + 1;
        let vale = |c: &str| nova && matches!(jogo.condicao(c), Some(Ok(true)));
        let (v, d) = (self.r.vitoria.trim(), self.r.derrota.trim());
        // a derrota primeiro: no empate, o roteiro não passa
        if !d.is_empty() && vale(&self.r.derrota) {
            let m = format!("derrota: {d}");
            return self.terminar(FaseRoteiro::Falha, m);
        }
        if d.is_empty() && self.partida_aberta && resultado == "derrota" {
            return self.terminar(FaseRoteiro::Falha, "o jogo terminou em derrota");
        }
        if !v.is_empty() && vale(&self.r.vitoria) {
            let m = format!("vitória: {v}");
            return self.terminar(FaseRoteiro::Vitoria, m);
        }
        if v.is_empty() && self.partida_aberta && resultado == "vitoria" {
            return self.terminar(FaseRoteiro::Vitoria, "o jogo terminou em vitória");
        }
        let limite = if self.r.limite_s > 0.0 {
            f64::from(self.r.limite_s)
        } else {
            LIMITE_PADRAO_S
        };
        if jogo.agora() - self.inicio > limite {
            let mut m = if self.passo >= self.r.passos.len() {
                let falta = if v.is_empty() {
                    "a vitória do jogo não veio".to_string()
                } else {
                    format!("a vitória pedida ('{v}') não veio")
                };
                format!(
                    "cumpriu todos os passos, mas {falta} em {limite:.0} s; confira as regras de vitória, ou dê em `vitoria` a condição que este roteiro prova"
                )
            } else {
                format!("passou de {limite:.0} s no passo {}", self.passo)
            };
            for c in [&self.r.vitoria, &self.r.derrota] {
                if let Some(Err(e)) = jogo.condicao(c) {
                    m.push_str(&format!("; '{c}': {e}"));
                }
            }
            self.terminar(FaseRoteiro::Tempo, m);
        }
    }

    fn andar(&mut self, jogo: &mut dyn JogoControlado) {
        let Some(p) = self.r.passos.get(self.passo).cloned() else {
            // fim dos passos: vence quem não tem outra forma de vencer
            if self.r.vitoria.trim().is_empty() && !jogo.tem_regra_de_vitoria() {
                self.terminar(FaseRoteiro::Vitoria, "chegou ao fim dos passos");
            }
            return;
        };
        // com a tela de carregamento na frente ninguém jogaria nem veria a condição; o prazo do passo também espera
        let espera = matches!(
            p,
            PassoRoteiro::Esperar { .. } | PassoRoteiro::Conferir { .. }
        ) || matches!(p, PassoRoteiro::Entrada(_))
            && matches!(self.andamento, Andamento::Novo);
        if espera && jogo.estado().carregando {
            self.passo_inicio = jogo.agora();
            return;
        }
        let decorrido = jogo.agora() - self.passo_inicio;
        match p {
            PassoRoteiro::Entrada(e) => {
                if matches!(self.andamento, Andamento::Novo) {
                    // só aqui: a cena aberta pode ter ações próprias
                    if let Some(m) = e.acoes.keys().find_map(|a| jogo.conferir_acao(a).err()) {
                        return self.falhar(m);
                    }
                    match TocadorEntradas::new(std::slice::from_ref(&e)) {
                        Ok(t) => self.andamento = Andamento::Entradas(t),
                        Err(m) => return self.falhar(m),
                    }
                }
                if let Andamento::Entradas(t) = &mut self.andamento {
                    match t.proximo() {
                        Some(q) => jogo.apertar(q),
                        None => self.avancar(jogo),
                    }
                }
            }
            PassoRoteiro::Menu(a) => match self.andamento {
                Andamento::MenuFeito(ate) if jogo.quadro() >= ate => self.avancar(jogo),
                Andamento::MenuFeito(_) => {}
                _ if a == AcaoMenu::Ver => self.avancar(jogo),
                _ => match jogo.menu(&a) {
                    Ok(()) => {
                        self.andamento = Andamento::MenuFeito(jogo.quadro() + QUADROS_MENU);
                    }
                    Err(m) if decorrido > ESPERA_MENU_S => self.falhar(m),
                    Err(_) => {}
                },
            },
            PassoRoteiro::Esperar { condicao, limite_s } => {
                match self.avaliar(jogo, &condicao) {
                    Some(Ok(true)) => return self.avancar(jogo),
                    Some(Ok(false)) => self.erro_condicao = None,
                    Some(Err(e)) => self.erro_condicao = Some(e),
                    None => {}
                }
                if decorrido > f64::from(limite_s) {
                    let m = match self.erro_condicao.take() {
                        Some(e) => format!("esperou {limite_s} s por '{condicao}': {e}"),
                        None => format!("esperou {limite_s} s por '{condicao}'"),
                    };
                    self.falhar(m);
                }
            }
            PassoRoteiro::Conferir { condicao } => match self.avaliar(jogo, &condicao) {
                Some(Ok(true)) => self.avancar(jogo),
                Some(Ok(false)) => self.falhar(format!("'{condicao}' é falso")),
                Some(Err(e)) => self.falhar(format!("'{condicao}': {e}")),
                None => {}
            },
            PassoRoteiro::Print(nome) => {
                if matches!(self.andamento, Andamento::Novo) {
                    self.andamento = Andamento::Print(nome, jogo.pedir_print());
                    return;
                }
                let Andamento::Print(nome, rx) = &self.andamento else {
                    return;
                };
                match rx.try_recv() {
                    Ok(Ok(img)) => {
                        self.prints_bytes += img.png.len();
                        if self.prints_bytes > PRINTS_BYTES_MAX {
                            return self.falhar("os prints passaram do tamanho de uma resposta");
                        }
                        self.prints.push((nome.clone(), img));
                        self.avancar(jogo);
                    }
                    Ok(Err(m)) => self.falhar(format!("print: {m}")),
                    Err(TryRecvError::Empty) if decorrido <= ESPERA_PRINT_S => {}
                    Err(_) => self.falhar(super::SEM_PRINT),
                }
            }
        }
    }

    /// Condição avaliada numa leitura começada depois do passo (a seguinte pode ter começado
    /// antes, na fila da engine).
    fn avaliar(&self, jogo: &dyn JogoControlado, c: &str) -> Option<Result<bool, String>> {
        if jogo.leitura() <= self.passo_leitura + 1 {
            return None;
        }
        jogo.condicao(c)
    }
}
