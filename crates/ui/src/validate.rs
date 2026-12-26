//! Leitura e validação de `*.ui.ron` com diagnósticos `arquivo:linha:coluna` (os mesmos
//! `world::Diagnostic` do validador de cenas).

use crate::expr::{self, Modelo, RAIZES};
use crate::format::*;
use crate::theme::TemaResolvido;
use std::collections::BTreeSet;
use std::path::{Component, Path};
use world::Diagnostic;
use world::diag::SourceLocator;

/// O que a validação de um documento sabe do resto do projeto.
#[derive(Clone, Debug, Default)]
pub struct ContextoValidacao {
    /// Telas definidas em outros arquivos (alvos de `AbrirTela`).
    pub telas_externas: BTreeSet<String>,
    /// Telas já definidas por outros arquivos (redefinir é erro `tela-duplicada`).
    pub telas_reservadas: BTreeSet<String>,
    /// Tema somado dos outros arquivos (cores e estilos nomeados).
    pub tema: Option<TemaResolvido>,
    /// Pasta `ui/` (confere se as imagens existem).
    pub pasta: Option<std::path::PathBuf>,
    /// Acusa `AbrirTela` para telas que não existem (desligue ao validar um arquivo isolado).
    pub checar_alvos: bool,
}

/// Lê o texto de um documento, migrando versões antigas.
pub fn ler_documento(texto: &str, arquivo: &str) -> (Option<UiDocumento>, Vec<Diagnostic>) {
    let mut diags = Vec::new();
    let doc: UiDocumento = match ron::Options::default().from_str(texto) {
        Ok(d) => d,
        Err(e) => {
            diags.push(Diagnostic::from_ron(arquivo, &e));
            return (None, diags);
        }
    };
    let loc = SourceLocator::new(texto);
    let mut doc = doc;
    if loc.field("version").is_none() {
        diags.push(Diagnostic::aviso(
            arquivo,
            (1, 1),
            "versao-ausente",
            format!("sem 'version': lido como versão {UI_FORMAT_VERSION}"),
        ));
        doc.version = UI_FORMAT_VERSION;
    } else if doc.version > UI_FORMAT_VERSION {
        diags.push(Diagnostic::erro(
            arquivo,
            loc.field("version").unwrap_or((1, 1)),
            "versao-futura",
            format!(
                "versão {} é mais nova que a suportada ({UI_FORMAT_VERSION}); atualize a engine",
                doc.version
            ),
        ));
        return (None, diags);
    } else if doc.version == 0 {
        // v0 → v1: mesmo esquema, só a versão passou a ser obrigatória
        diags.push(Diagnostic::aviso(
            arquivo,
            loc.field("version").unwrap_or((1, 1)),
            "versao-migrada",
            "versão 0 migrada para 1",
        ));
        doc.version = UI_FORMAT_VERSION;
    }
    (Some(doc), diags)
}

struct V<'a> {
    arquivo: &'a str,
    loc: SourceLocator<'a>,
    tema: TemaResolvido,
    telas: BTreeSet<String>,
    ctx: &'a ContextoValidacao,
    diags: Vec<Diagnostic>,
}

impl V<'_> {
    fn pos_str(&self, s: &str) -> (u32, u32) {
        self.loc.string(s).unwrap_or((0, 0))
    }

    fn erro(&mut self, pos: (u32, u32), cod: &str, msg: String) {
        self.diags
            .push(Diagnostic::erro(self.arquivo, pos, cod, msg));
    }

    fn aviso(&mut self, pos: (u32, u32), cod: &str, msg: String) {
        self.diags
            .push(Diagnostic::aviso(self.arquivo, pos, cod, msg));
    }

    fn caminhos(&mut self, e: &expr::Expr, fonte: &str, base: (u32, u32)) {
        for (c, p) in e.caminhos() {
            let raiz = c[0].as_str();
            if !RAIZES.contains(&raiz) {
                let pos = (base.0, base.1 + 1 + p as u32);
                self.erro(
                    pos,
                    "caminho-desconhecido",
                    format!(
                        "'{}' em \"{fonte}\": raiz desconhecida (use {})",
                        c.join("."),
                        RAIZES.join(", ")
                    ),
                );
            } else if raiz == "var" && c.len() < 2 {
                let pos = (base.0, base.1 + 1 + p as u32);
                self.erro(
                    pos,
                    "caminho-desconhecido",
                    format!("'var' sem nome de variável em \"{fonte}\""),
                );
            } else if let (Some(campos), Some(campo)) = (expr::campos(raiz), c.get(1))
                && !campos.contains(&campo.as_str())
            {
                let pos = (base.0, base.1 + 1 + p as u32);
                self.aviso(
                    pos,
                    "campo-desconhecido",
                    format!(
                        "'{}' em \"{fonte}\": '{raiz}' tem {}",
                        c.join("."),
                        campos.join(", ")
                    ),
                );
            }
        }
    }

    fn expr(&mut self, s: &str, campo: &str) {
        if s.trim().is_empty() {
            return;
        }
        let base = self.pos_str(s);
        match expr::parse(s) {
            Ok(e) => self.caminhos(&e, s, base),
            Err(e) => {
                let pos = (base.0, base.1 + 1 + e.posicao as u32);
                self.erro(
                    pos,
                    "expressao-invalida",
                    format!("{campo} \"{s}\": {}", e.mensagem),
                );
            }
        }
    }

    fn modelo(&mut self, s: &str, campo: &str) {
        if !s.contains('$') {
            return;
        }
        let base = self.pos_str(s);
        match Modelo::parse(s) {
            Ok(m) => {
                for e in m.expressoes() {
                    self.caminhos(e, s, base);
                }
            }
            Err(e) => {
                let pos = (base.0, base.1 + 1 + e.posicao as u32);
                self.erro(
                    pos,
                    "modelo-invalido",
                    format!("{campo} \"{s}\": {}", e.mensagem),
                );
            }
        }
    }

    fn cor(&mut self, s: &str, campo: &str) {
        if s.trim().is_empty() || self.tema.cor_valida(s) {
            return;
        }
        let pos = self.pos_str(s);
        self.erro(
            pos,
            "cor-invalida",
            format!("{campo} \"{s}\": use #RGB, #RRGGBB, #RRGGBBAA ou um nome de cor do tema"),
        );
    }

    fn tamanho(&mut self, t: Tamanho, campo: &str, id: &str) {
        let ruim = match t {
            Tamanho::Fixo(v) => !(v.is_finite() && v >= 0.0),
            Tamanho::Fracao(f) => !(f.is_finite() && f > 0.0 && f <= 1.0),
            _ => false,
        };
        if ruim {
            let pos = self.loc.field(campo).unwrap_or((0, 0));
            self.erro(
                pos,
                "tamanho-invalido",
                format!("{campo} {t:?} em '{id}': Fixo >= 0 e Fração em (0, 1]"),
            );
        }
    }

    fn imagem(&mut self, caminho: &str) {
        if caminho.is_empty() {
            return;
        }
        let p = Path::new(caminho);
        let pos = self.pos_str(caminho);
        let inseguro = p.is_absolute()
            || p.components().any(|c| {
                matches!(
                    c,
                    Component::ParentDir | Component::Prefix(_) | Component::RootDir
                )
            });
        if inseguro {
            self.erro(
                pos,
                "caminho-inseguro",
                format!("imagem \"{caminho}\": use um caminho relativo à pasta ui/, sem '..'"),
            );
            return;
        }
        if let Some(pasta) = &self.ctx.pasta
            && !pasta.join(p).is_file()
        {
            self.aviso(
                pos,
                "imagem-inexistente",
                format!("imagem \"{caminho}\" não encontrada em {}", pasta.display()),
            );
        }
    }

    fn acao(&mut self, a: &Acao) {
        match a {
            Acao::AbrirTela(id) => {
                if self.ctx.checar_alvos && !self.telas.contains(id) {
                    let pos = self.pos_str(id);
                    self.erro(
                        pos,
                        "tela-inexistente",
                        format!("AbrirTela(\"{id}\"): tela não definida"),
                    );
                }
            }
            Acao::IniciarJogo(c) if c.trim().is_empty() => {
                self.erro((0, 0), "cena-vazia", "IniciarJogo sem cena".into());
            }
            Acao::IniciarJogo(c) => self.modelo(c, "IniciarJogo"),
            Acao::DefinirLocal(n, _) if n.trim().is_empty() => {
                self.erro((0, 0), "local-vazio", "DefinirLocal sem nome".into());
            }
            Acao::DefinirVariavel(n, _) | Acao::AlternarVariavel(n) if n.trim().is_empty() => {
                self.erro(
                    (0, 0),
                    "variavel-vazia",
                    "ação com nome de variável vazio".into(),
                );
            }
            Acao::EmitirEvento(t, _) if t.trim().is_empty() => {
                self.erro((0, 0), "evento-vazio", "EmitirEvento sem tipo".into());
            }
            Acao::Varias(v) => {
                for x in v {
                    self.acao(x);
                }
            }
            _ => {}
        }
    }

    fn faixas(&mut self, l: &[FaixaCor]) {
        for f in l {
            self.cor(&f.cor, "cor");
        }
        if l.windows(2).any(|p| p[0].ate >= p[1].ate) {
            self.erro(
                self.loc.field("faixas").unwrap_or((0, 0)),
                "faixas-fora-de-ordem",
                "faixas: 'ate' precisa crescer de uma para a outra".into(),
            );
        }
    }

    fn widget(
        &mut self,
        w: &Widget,
        ids: &mut BTreeSet<String>,
        focaveis: &mut usize,
        n_ids: &mut usize,
    ) {
        let c = w.comum();
        if !c.id.is_empty() {
            let n = *n_ids;
            *n_ids += 1;
            if !ids.insert(c.id.to_string()) {
                let pos = self
                    .loc
                    .field_value("id", c.id, 1)
                    .or_else(|| self.loc.field_value("id", c.id, 0))
                    .unwrap_or((0, 0));
                let _ = n;
                self.erro(
                    pos,
                    "id-duplicado",
                    format!("id de widget '{}' repetido na tela", c.id),
                );
            }
        }
        self.expr(c.visivel, "visivel");
        if !c.estilo.is_empty() && !self.tema.tem_estilo(c.estilo) {
            let pos = self.pos_str(c.estilo);
            self.aviso(
                pos,
                "estilo-inexistente",
                format!("estilo '{}' não definido no tema", c.estilo),
            );
        }
        let id = if c.id.is_empty() { w.tipo() } else { c.id };
        self.tamanho(c.largura, "largura", id);
        self.tamanho(c.altura, "altura", id);
        if w.focavel() {
            *focaveis += 1;
        }
        match w {
            Widget::Painel(p) => self.cor(&p.fundo, "fundo"),
            Widget::Coluna(p) | Widget::Linha(p) => self.cor(&p.fundo, "fundo"),
            Widget::Grade(g) => {
                if g.colunas == 0 {
                    let pos = self.loc.field("colunas").unwrap_or((0, 0));
                    self.erro(pos, "grade-sem-colunas", "Grade com 0 colunas".into());
                }
            }
            Widget::Texto(t) => {
                self.modelo(&t.texto, "texto");
                self.cor(&t.cor, "cor");
            }
            Widget::Botao(b) => {
                self.modelo(&b.texto, "texto");
                self.acao(&b.acao);
                self.imagem(&b.icone);
                self.expr(&b.selecionado, "selecionado");
                self.expr(&b.habilitado, "habilitado");
            }
            Widget::Barra(b) => {
                if b.valor.trim().is_empty() {
                    self.erro(
                        self.loc.field("valor").unwrap_or((0, 0)),
                        "barra-sem-valor",
                        "Barra sem expressão de valor".into(),
                    );
                }
                self.expr(&b.valor, "valor");
                self.expr(&b.maximo, "maximo");
                self.cor(&b.cor, "cor");
                self.cor(&b.cor_baixa, "cor_baixa");
                self.faixas(&b.faixas);
                self.modelo(&b.texto, "texto");
            }
            Widget::Imagem(i) => {
                if i.caminho.is_empty() {
                    self.erro(
                        self.loc.field("caminho").unwrap_or((0, 0)),
                        "imagem-sem-caminho",
                        "Imagem sem caminho".into(),
                    );
                }
                self.imagem(&i.caminho);
                self.cor(&i.cor, "cor");
            }
            Widget::ListaItens(l) => {
                if l.colunas == 0 {
                    self.erro(
                        self.loc.field("colunas").unwrap_or((0, 0)),
                        "grade-sem-colunas",
                        "ListaItens com 0 colunas".into(),
                    );
                }
                if l.entidade.trim().is_empty() {
                    self.erro(
                        self.pos_str(&l.entidade),
                        "lista-sem-entidade",
                        "ListaItens sem entidade".into(),
                    );
                }
            }
            Widget::Lista(l) => {
                if !(l.altura_linha > 0.0 && l.altura_linha.is_finite() && l.espacamento >= 0.0) {
                    self.erro(
                        self.loc.field("altura_linha").unwrap_or((0, 0)),
                        "lista-invalida",
                        format!("Lista '{id}': precisa de altura_linha > 0 e espacamento >= 0"),
                    );
                }
                self.expr(&l.filtro, "filtro");
                self.expr(&l.barra, "barra");
                self.expr(&l.destaque, "destaque");
                self.expr(&l.habilitado, "habilitado");
                self.modelo(&l.titulo, "titulo");
                self.modelo(&l.detalhe, "detalhe");
                self.modelo(&l.direita, "direita");
                self.modelo(&l.vazio, "vazio");
                self.faixas(&l.faixas);
                if !acao_combina(l) {
                    self.erro(
                        self.loc.field("acao").unwrap_or((0, 0)),
                        "acao-incompativel",
                        format!(
                            "Lista '{id}': a ação {:?} não vale para a fonte {:?}",
                            l.acao, l.fonte
                        ),
                    );
                }
            }
            Widget::Minimapa(m) => {
                if !(m.tamanho_marca > 0.0 && m.tamanho_marca.is_finite()) {
                    self.erro(
                        self.loc.field("tamanho_marca").unwrap_or((0, 0)),
                        "tamanho-invalido",
                        format!("Minimapa '{id}': precisa de tamanho_marca > 0"),
                    );
                }
            }
            Widget::IconeItem(i) => {
                self.modelo(&i.item, "item");
                self.modelo(&i.nome, "nome");
                self.imagem(&i.icone);
            }
            Widget::Mira(m) => {
                self.cor(&m.cor, "cor");
                if [m.abertura, m.comprimento, m.espessura]
                    .iter()
                    .any(|v| !(v.is_finite() && *v >= 0.0))
                {
                    self.erro(
                        self.loc.field("abertura").unwrap_or((0, 0)),
                        "tamanho-invalido",
                        format!("Mira '{id}': abertura, comprimento e espessura >= 0"),
                    );
                }
            }
            Widget::ContagemRegressiva(k) => {
                self.expr(&k.valor, "valor");
                self.expr(&k.depois, "depois");
                self.modelo(&k.texto_final, "texto_final");
            }
            Widget::Slider(s) => {
                if !(s.maximo > s.minimo && s.passo > 0.0) {
                    let pos = self
                        .loc
                        .field("passo")
                        .or(self.loc.field("maximo"))
                        .unwrap_or((0, 0));
                    self.erro(
                        pos,
                        "slider-invalido",
                        format!("Slider '{id}': precisa de maximo > minimo e passo > 0"),
                    );
                }
                if let LigacaoNumero::Variavel(n) = &s.ligacao
                    && n.trim().is_empty()
                {
                    self.erro(
                        (0, 0),
                        "variavel-vazia",
                        "Slider ligado a variável sem nome".into(),
                    );
                }
                self.modelo(&s.rotulo, "rotulo");
            }
            Widget::Alternador(a) => {
                if a.ligacao == LigacaoBool::Variavel && a.variavel.trim().is_empty() {
                    self.erro(
                        self.loc.field("variavel").unwrap_or((0, 0)),
                        "variavel-vazia",
                        format!("Alternador '{id}' sem variável"),
                    );
                }
                self.modelo(&a.rotulo, "rotulo");
            }
            Widget::Seletor(s) => {
                if s.opcoes.is_empty()
                    && !matches!(
                        s.ligacao,
                        LigacaoTexto::Qualidade | LigacaoTexto::PlacaVideo
                    )
                {
                    self.erro(
                        self.loc.field("opcoes").unwrap_or((0, 0)),
                        "seletor-sem-opcoes",
                        format!("Seletor '{id}' sem opções"),
                    );
                }
                self.modelo(&s.rotulo, "rotulo");
            }
            Widget::SeletorDeControle(s) => {
                if s.acao.trim().is_empty() {
                    self.erro(
                        self.loc.field("acao").unwrap_or((0, 0)),
                        "controle-sem-acao",
                        "SeletorDeControle sem ação".into(),
                    );
                }
            }
            Widget::IndicadorDeInteracao(i) => self.modelo(&i.formato, "formato"),
            Widget::ObjetivoAtual(o) => self.modelo(&o.titulo, "titulo"),
            Widget::CaixaDeDialogo(_) | Widget::Espaco(_) => {}
        }
        for f in w.filhos() {
            self.widget(f, ids, focaveis, n_ids);
        }
    }
}

/// A ação da lista usa o id do tipo de dado que ela mostra.
fn acao_combina(l: &Lista) -> bool {
    match l.acao {
        AcaoLista::Nenhuma => true,
        AcaoLista::Fabricar => l.fonte == FonteLista::Receitas,
        AcaoLista::Construir => l.fonte == FonteLista::Construcoes,
        AcaoLista::Comprar | AcaoLista::Vender => l.fonte == FonteLista::Loja,
        AcaoLista::Empunhar => l.fonte == FonteLista::Armas,
        AcaoLista::Carregar | AcaoLista::Salvar => l.fonte == FonteLista::Saves,
        AcaoLista::Usar => matches!(l.fonte, FonteLista::Inventario(_)),
    }
}

/// Valida um documento já lido.
pub fn validar_documento(
    doc: &UiDocumento,
    texto: &str,
    arquivo: &str,
    ctx: &ContextoValidacao,
) -> Vec<Diagnostic> {
    let mut tema = ctx.tema.clone().unwrap_or_default();
    tema.juntar(&doc.tema);
    let mut telas: BTreeSet<String> = ctx.telas_externas.clone();
    let mut v = V {
        arquivo,
        loc: SourceLocator::new(texto),
        tema,
        telas: BTreeSet::new(),
        ctx,
        diags: Vec::new(),
    };
    for (k, val) in &doc.tema.cores {
        if crate::theme::Cor::hex(val).is_none() && !v.tema.cor_valida(val) {
            let pos = v.pos_str(val);
            v.erro(
                pos,
                "cor-invalida",
                format!("cor '{k}' = \"{val}\" inválida"),
            );
        }
    }
    for (nome, e) in &doc.tema.estilos {
        for (campo, c) in [
            ("cor_texto", &e.cor_texto),
            ("cor_fundo", &e.cor_fundo),
            ("cor_foco", &e.cor_foco),
            ("cor_texto_foco", &e.cor_texto_foco),
            ("cor_borda", &e.cor_borda),
            ("cor_destaque", &e.cor_destaque),
        ] {
            v.cor(c, &format!("{nome}.{campo}"));
        }
        if !e.herda.is_empty() && !v.tema.tem_estilo(&e.herda) {
            let pos = v.pos_str(&e.herda);
            v.aviso(
                pos,
                "estilo-inexistente",
                format!("estilo '{nome}' herda de '{}', que não existe", e.herda),
            );
        }
    }
    let mut locais = BTreeSet::new();
    for (k, t) in doc.telas.iter().enumerate() {
        if t.id.trim().is_empty() {
            v.erro(
                v.loc.field("telas").unwrap_or((0, 0)),
                "tela-sem-id",
                format!("tela {} sem id", k + 1),
            );
            continue;
        }
        if !locais.insert(t.id.clone()) || ctx.telas_reservadas.contains(&t.id) {
            let pos = v.loc.field_value("id", &t.id, 0).unwrap_or((0, 0));
            v.erro(
                pos,
                "tela-duplicada",
                format!("tela '{}' definida mais de uma vez", t.id),
            );
        }
    }
    telas.extend(locais);
    v.telas = telas;
    for t in &doc.telas {
        v.cor(&t.fundo, "fundo");
        if let Some(a) = &t.ao_voltar {
            v.acao(a);
        }
        let mut ids = BTreeSet::new();
        let mut focaveis = 0usize;
        let mut n_ids = 0usize;
        v.widget(&t.raiz, &mut ids, &mut focaveis, &mut n_ids);
        if !t.foco_inicial.is_empty() && !ids.contains(&t.foco_inicial) {
            let pos = v.pos_str(&t.foco_inicial);
            v.erro(
                pos,
                "foco-inicial-inexistente",
                format!(
                    "tela '{}': foco_inicial '{}' não é id de nenhum widget",
                    t.id, t.foco_inicial
                ),
            );
        }
        if t.tipo == TipoTela::Hud
            && let Widget::Painel(p) = &t.raiz
            && (p.largura, p.altura) == (Tamanho::Preencher, Tamanho::Preencher)
            && p.fundo.is_empty()
            && v.tema.estilo("painel", &p.estilo).cor_fundo.0[3] > 0
        {
            let pos = v.loc.field_value("id", &t.id, 0).unwrap_or((0, 0));
            v.aviso(
                pos,
                "hud-cobre-o-jogo",
                format!(
                    "tela '{}': o painel da raiz ocupa a tela toda com o fundo do tema e esconde o jogo; use `estilo: \"camada\"` nele",
                    t.id
                ),
            );
        }
        if matches!(t.tipo, TipoTela::Menu | TipoTela::Modal) && focaveis == 0 {
            let pos = v.loc.field_value("id", &t.id, 0).unwrap_or((0, 0));
            v.aviso(
                pos,
                "menu-sem-focavel",
                format!("tela '{}' ({:?}) sem nenhum widget focável: não dá para navegar por teclado/controle", t.id, t.tipo),
            );
        }
    }
    v.diags
}

/// Lê e valida um texto isolado (sem conferir alvos em outros arquivos).
pub fn validar_texto(texto: &str, arquivo: &str) -> Vec<Diagnostic> {
    let (doc, mut diags) = ler_documento(texto, arquivo);
    if let Some(d) = doc {
        diags.extend(validar_documento(
            &d,
            texto,
            arquivo,
            &ContextoValidacao::default(),
        ));
    }
    diags
}

/// Valida todos os `*.ui.ron` de uma pasta juntos (alvos de `AbrirTela` entre arquivos, telas
/// repetidas, imagens existentes).
pub fn validar_pasta(pasta: &Path) -> Vec<Diagnostic> {
    let mut rt = crate::runtime::UiRuntime::new();
    match rt.carregar_pasta(pasta) {
        Ok(()) => rt.diagnosticos().to_vec(),
        Err(e) => vec![Diagnostic::erro(
            &pasta.display().to_string(),
            (0, 0),
            "pasta-ilegivel",
            e.to_string(),
        )],
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn codigos(raiz: &str) -> Vec<String> {
        validar_texto(
            &format!("(version: 1, telas: [(id: \"t\", tipo: Hud, raiz: {raiz})])"),
            "t.ui.ron",
        )
        .into_iter()
        .map(|d| d.codigo)
        .collect()
    }

    #[test]
    fn widgets_novos_sem_problemas() {
        for w in [
            r#"Lista((fonte: Loja, filtro: "item.compra >= 0", acao: Comprar))"#,
            r#"Minimapa(())"#,
            r#"Mira((forma: Circulo))"#,
            r#"IconeItem((item: "${combate.arma}"))"#,
            r#"ContagemRegressiva(())"#,
            r#"Seletor((ligacao: PlacaVideo))"#,
            r#"Alternador((ligacao: SincroniaVertical))"#,
            r#"Botao((acao: Jogo(Comprar(loja: "l", item: "i", quantidade: 2))))"#,
        ] {
            assert_eq!(codigos(w), Vec::<String>::new(), "{w}");
        }
    }

    #[test]
    fn hud_que_esconde_o_jogo_avisa() {
        let raiz = |e: &str| format!("Painel(({e}largura: Preencher, altura: Preencher))");
        assert_eq!(codigos(&raiz("")), ["hud-cobre-o-jogo"]);
        assert_eq!(codigos(&raiz("estilo: \"camada\", ")), Vec::<String>::new());
        assert_eq!(
            codigos("Painel((largura: Preencher))"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn erros_dos_widgets_novos() {
        for (w, codigo) in [
            (
                r#"Lista((fonte: Saves, acao: Comprar))"#,
                "acao-incompativel",
            ),
            (r#"Lista((altura_linha: 0))"#, "lista-invalida"),
            (r#"Lista((filtro: "item.x >"))"#, "expressao-invalida"),
            (r#"Minimapa((tamanho_marca: 0))"#, "tamanho-invalido"),
            (r#"Mira((espessura: -1))"#, "tamanho-invalido"),
            (
                r#"Barra((valor: "1", faixas: [(ate: 0.5), (ate: 0.2)]))"#,
                "faixas-fora-de-ordem",
            ),
            (
                r#"Texto((texto: "${combate.municao}"))"#,
                "campo-desconhecido",
            ),
            (r#"Botao((acao: DefinirLocal("", 1)))"#, "local-vazio"),
            (r#"Alternador(())"#, "variavel-vazia"),
        ] {
            assert_eq!(codigos(w), [codigo], "{w}");
        }
    }
}
