//! Validador de cenas e prefabs: diagnósticos com arquivo:linha:coluna.

use super::{
    EntityKind, FisicaDef, FormaColisor, ID_SEPARATOR, PersonagemDef, Region, SCENE_FORMAT_VERSION,
    Scene, SceneEntity, SceneGame, SourceDef, TipoCorpo, camera_entity_refs, migrate_scene_text,
};
use crate::diag::{Diagnostic, SourceLocator};
use crate::error::WorldError;
use crate::prefab::{PrefabLibrary, expr};
use crate::project::paths::check_relative;
use crate::value::Value;
use generators::{GeneratorSpec, TreeParams, TreeSpecies};
use materials::MaterialRegistry;
use sim_core::Dim;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Contexto da validação: o que se sabe além do próprio arquivo.
pub struct ValidationContext<'a, G: SceneGame = ()> {
    /// Nome do arquivo nos diagnósticos (relativo ao projeto quando possível).
    pub arquivo: String,
    /// Pasta do projeto (para conferir caminhos relativos). Sem ela, só a forma é conferida.
    pub raiz: Option<&'a Path>,
    /// Biblioteca de prefabs (para conferir parâmetros e sobrescritas).
    pub prefabs: Option<&'a mut PrefabLibrary<G>>,
    /// Materiais conhecidos (para avisar de nomes sem tabela).
    pub materiais: Option<&'a MaterialRegistry>,
    /// O arquivo é um prefab (`quando`/`chance` permitidos, `${param}` em textos).
    pub eh_prefab: bool,
}

impl<'a, G: SceneGame> ValidationContext<'a, G> {
    /// Contexto mínimo (só o nome do arquivo).
    pub fn new(arquivo: &str) -> Self {
        Self {
            arquivo: arquivo.to_string(),
            raiz: None,
            prefabs: None,
            materiais: None,
            eh_prefab: false,
        }
    }

    /// Com a pasta do projeto.
    pub fn with_root(mut self, raiz: &'a Path) -> Self {
        self.raiz = Some(raiz);
        self
    }

    /// Com a biblioteca de prefabs.
    pub fn with_prefabs(mut self, prefabs: &'a mut PrefabLibrary<G>) -> Self {
        self.prefabs = Some(prefabs);
        self
    }

    /// Com os materiais conhecidos.
    pub fn with_materials(mut self, materiais: &'a MaterialRegistry) -> Self {
        self.materiais = Some(materiais);
        self
    }
}

/// Lê e valida um texto de cena. Devolve a cena (se o RON for legível) e os diagnósticos.
pub fn validate_scene_text<G: SceneGame>(
    texto: &str,
    ctx: &mut ValidationContext<'_, G>,
) -> (Option<Scene<G>>, Vec<Diagnostic>) {
    match migrate_scene_text::<G>(texto, &ctx.arquivo) {
        Ok((cena, mut diags)) => {
            diags.extend(validate_scene(&cena, Some(texto), ctx));
            (Some(cena), diags)
        }
        Err(WorldError::Ron(d)) => (None, vec![d]),
        Err(WorldError::Versao {
            versao, suportada, ..
        }) => {
            let loc = SourceLocator::new(texto);
            let pos = loc.field("version").unwrap_or((1, 1));
            (
                None,
                vec![Diagnostic::erro(
                    &ctx.arquivo,
                    pos,
                    "versao-nao-suportada",
                    format!(
                        "versão {versao} do formato de cena é mais nova que a suportada ({suportada})"
                    ),
                )],
            )
        }
        Err(e) => (
            None,
            vec![Diagnostic::erro(
                &ctx.arquivo,
                (0, 0),
                "leitura",
                e.to_string(),
            )],
        ),
    }
}

struct Checker<'t, 'c, 'a, G: SceneGame> {
    ctx: &'c mut ValidationContext<'a, G>,
    loc: Option<SourceLocator<'t>>,
    diags: Vec<Diagnostic>,
    ids_vistos: BTreeMap<String, usize>,
}

impl<G: SceneGame> Checker<'_, '_, '_, G> {
    fn pos_entidade(&self, id: &str, n: usize) -> (u32, u32) {
        self.loc
            .as_ref()
            .and_then(|l| l.field_value("id", id, n))
            .unwrap_or((0, 0))
    }

    fn pos_texto(&self, s: &str, fallback: (u32, u32)) -> (u32, u32) {
        self.loc
            .as_ref()
            .and_then(|l| l.string(s))
            .unwrap_or(fallback)
    }

    fn pos_campo(&self, campo: &str) -> (u32, u32) {
        self.loc
            .as_ref()
            .and_then(|l| l.field(campo))
            .unwrap_or((0, 0))
    }

    fn erro(&mut self, pos: (u32, u32), codigo: &str, msg: impl Into<String>) {
        let d = Diagnostic::erro(&self.ctx.arquivo, pos, codigo, msg);
        self.diags.push(d);
    }

    fn aviso(&mut self, pos: (u32, u32), codigo: &str, msg: impl Into<String>) {
        let d = Diagnostic::aviso(&self.ctx.arquivo, pos, codigo, msg);
        self.diags.push(d);
    }

    fn material(&mut self, nome: &str, pos: (u32, u32)) {
        if nome.contains("${") {
            return;
        }
        if nome.trim().is_empty() {
            self.erro(pos, "material-vazio", "nome de material vazio");
            return;
        }
        if let Some(reg) = self.ctx.materiais
            && reg.try_id(nome).is_none()
        {
            self.aviso(
                pos,
                "material-desconhecido",
                format!("material '{nome}' não existe na biblioteca (vira 'desconhecido', rosa)"),
            );
        }
    }

    fn caminho(&mut self, caminho: &str, pos: (u32, u32), extensoes: &[&str]) -> bool {
        if caminho.contains("${") {
            return true;
        }
        if let Err(e) = check_relative(caminho) {
            self.erro(pos, "caminho-invalido", e.to_string());
            return false;
        }
        if !extensoes.is_empty() && !extensoes.iter().any(|x| caminho.ends_with(x)) {
            self.aviso(
                pos,
                "extensao",
                format!(
                    "'{caminho}' não tem uma extensão esperada ({})",
                    extensoes.join(", ")
                ),
            );
        }
        if let Some(raiz) = self.ctx.raiz
            && !raiz.join(caminho).exists()
        {
            self.erro(
                pos,
                "caminho-inexistente",
                format!("arquivo '{caminho}' não existe na pasta do projeto"),
            );
            return false;
        }
        true
    }
}

/// Valida uma cena já lida. `texto` (o RON original) dá linha e coluna aos diagnósticos.
pub fn validate_scene<G: SceneGame>(
    cena: &Scene<G>,
    texto: Option<&str>,
    ctx: &mut ValidationContext<'_, G>,
) -> Vec<Diagnostic> {
    let mut c = Checker {
        ctx,
        loc: texto.map(SourceLocator::new),
        diags: Vec::new(),
        ids_vistos: BTreeMap::new(),
    };

    if cena.version > SCENE_FORMAT_VERSION {
        let p = c.pos_campo("version");
        c.erro(
            p,
            "versao-nao-suportada",
            format!("versão {} desconhecida", cena.version),
        );
    }
    if cena.nome.trim().is_empty() {
        let p = c.pos_campo("nome");
        c.aviso(p, "nome-vazio", "a cena não tem nome");
    }
    check_sim(&mut c, cena);

    let ids = cena.entity_ids();
    let instancias: BTreeSet<&str> = cena
        .entidades
        .iter()
        .filter(|e| matches!(e.kind, EntityKind::Prefab { .. }))
        .map(|e| e.id.as_str())
        .chain(cena.referencias.iter().map(|r| r.id.as_str()))
        .collect();

    for e in &cena.entidades {
        check_entity(&mut c, cena, e, &ids, &instancias);
    }

    if let Some(ativa) = &cena.camera_ativa {
        let p = c.pos_texto(ativa, c.pos_campo("camera_ativa"));
        match cena.entity(ativa) {
            None => c.erro(
                p,
                "camera-ativa",
                format!("câmera ativa '{ativa}' não existe"),
            ),
            Some(e) if !matches!(e.kind, EntityKind::Camera(_)) => c.erro(
                p,
                "camera-ativa",
                format!("'{ativa}' não é uma câmera ({})", e.kind_name()),
            ),
            _ => {}
        }
    }

    let mut ref_ids = BTreeSet::new();
    for r in &cena.referencias {
        let p = c.pos_texto(&r.caminho, c.pos_campo("referencias"));
        if r.id.is_empty() || r.id.contains(ID_SEPARATOR) {
            c.erro(
                p,
                "id-invalido",
                format!("id de região '{}' inválido", r.id),
            );
        }
        if ids.contains(&r.id) || !ref_ids.insert(r.id.clone()) {
            c.erro(
                p,
                "id-duplicado",
                format!("id de região '{}' repetido", r.id),
            );
        }
        if c.caminho(&r.caminho, p, &[".scene.ron"])
            && c.ctx.arquivo.replace('\\', "/").ends_with(&r.caminho)
        {
            c.erro(p, "referencia-circular", "a cena referencia a si mesma");
        }
    }

    for nome in cena.variaveis.keys() {
        if nome.trim().is_empty() {
            let p = c.pos_campo("variaveis");
            c.erro(p, "variavel-sem-nome", "variável com nome vazio");
        }
    }

    // ids de dentro das instâncias de prefab (quando há biblioteca)
    let mut aninhados: BTreeSet<String> = BTreeSet::new();
    if let Some(lib) = c.ctx.prefabs.as_deref_mut() {
        for e in &cena.entidades {
            if matches!(e.kind, EntityKind::Prefab { .. })
                && let Ok(exp) = lib.expand(e, cena)
            {
                aninhados.extend(exp.entidades.iter().map(|x| x.id.clone()));
                aninhados.extend(exp.grupos.keys().cloned());
            }
        }
    }
    if cena
        .rigidos
        .is_some_and(|r| !(r.distancia_suspensao.is_finite() && r.distancia_suspensao >= 0.0))
    {
        let p = c.pos_campo("distancia_suspensao");
        c.erro(
            p,
            "rigidos",
            "distancia_suspensao precisa ser 0 (nunca suspende) ou mais",
        );
    }
    for msg in cena.game.validate_with_nested(&ids, &aninhados) {
        let p = c.pos_campo("game");
        c.erro(p, "jogo", msg);
    }
    // recursos citados pela seção de jogo (áudios, clipes, expressões, música): avisos
    if let Some(raiz) = c.ctx.raiz {
        let campo = c.pos_campo("game");
        for (citado, msg) in cena.game.check_resources(raiz) {
            let p = c.pos_texto(&citado, campo);
            c.aviso(p, "jogo-recurso", msg);
        }
    }
    c.diags
}

/// Não é um número positivo (inclui NaN).
fn not_positive(x: f32) -> bool {
    x.is_nan() || x <= 0.0
}

fn check_sim<G: SceneGame>(c: &mut Checker<'_, '_, '_, G>, cena: &Scene<G>) {
    let s = &cena.sim;
    if not_positive(s.dt) {
        let p = c.pos_campo("dt");
        c.erro(p, "sim-dt", "dt precisa ser positivo");
    } else if s.dt > 0.1 {
        let p = c.pos_campo("dt");
        c.aviso(
            p,
            "sim-dt",
            format!("dt de {} s é grande e pode instabilizar o solver", s.dt),
        );
    }
    if s.substeps == 0 {
        let p = c.pos_campo("substeps");
        c.erro(p, "sim-subpassos", "substeps precisa ser pelo menos 1");
    }
    if let Some(b) = s.bounds
        && !(b.min.cmplt(b.max).all())
    {
        let p = c.pos_campo("bounds");
        c.erro(
            p,
            "sim-limites",
            "bounds: min precisa ser menor que max em todos os eixos",
        );
    }
    let a = &cena.ambiente;
    if let super::Horizonte::Altura(y) = a.horizonte
        && !(y.is_finite() && y.abs() <= 10_000.0)
    {
        let p = c.pos_campo("horizonte");
        c.erro(
            p,
            "ambiente",
            "horizonte: a altura precisa estar entre -10000 e 10000 m",
        );
    }
    if !(0.0..=24.0).contains(&a.hora_inicial) {
        let p = c.pos_campo("hora_inicial");
        c.erro(p, "ambiente", "hora_inicial fora de 0..24");
    }
    if !(0.0..=366.0).contains(&a.dia_do_ano) {
        let p = c.pos_campo("dia_do_ano");
        c.erro(p, "ambiente", "dia_do_ano fora de 0..366");
    }
    if !(0.0..=1.0).contains(&a.umidade_base) {
        let p = c.pos_campo("umidade_base");
        c.erro(p, "ambiente", "umidade_base fora de 0..1");
    }
    if not_positive(a.grade_clima.celula) {
        let p = c.pos_campo("celula");
        c.erro(p, "clima", "célula da grade do clima precisa ser positiva");
    }
    if a.aceleracao_tempo.is_nan() || a.aceleracao_tempo <= 0.0 {
        let p = c.pos_campo("aceleracao_tempo");
        c.erro(p, "ambiente", "aceleracao_tempo precisa ser positiva");
    }
}

fn check_entity<G: SceneGame>(
    c: &mut Checker<'_, '_, '_, G>,
    cena: &Scene<G>,
    e: &SceneEntity,
    ids: &BTreeSet<String>,
    instancias: &BTreeSet<&str>,
) {
    let n = *c.ids_vistos.get(&e.id).unwrap_or(&0);
    c.ids_vistos.insert(e.id.clone(), n + 1);
    let pos = c.pos_entidade(&e.id, n);
    if e.id.trim().is_empty() {
        c.erro(pos, "id-vazio", "entidade sem id");
    } else if e.id.contains(ID_SEPARATOR) {
        c.erro(
            pos,
            "id-invalido",
            format!(
                "id '{}' não pode conter '{ID_SEPARATOR}' (reservado para instâncias)",
                e.id
            ),
        );
    }
    if n > 0 {
        c.erro(
            pos,
            "id-duplicado",
            format!("id '{}' repetido ({}ª ocorrência)", e.id, n + 1),
        );
    }
    if e.transform.scale.cmpeq(glam::Vec3::ZERO).any() {
        c.aviso(
            pos,
            "escala-zero",
            format!("entidade '{}' tem escala zero num eixo", e.id),
        );
    }
    if (e.transform.rotation.length() - 1.0).abs() > 1e-3 {
        c.aviso(
            pos,
            "rotacao",
            format!("rotação de '{}' não está normalizada", e.id),
        );
    }
    // personagem: `colocacao` mede a queda até o que está embaixo; instância de prefab não se assenta
    let folga = e.transform.translation.y;
    let assenta = match &e.kind {
        EntityKind::Gerador { .. }
        | EntityKind::Sdf { .. }
        | EntityKind::Asset { .. }
        | EntityKind::Corpo { .. } => true,
        EntityKind::Modelo(m) => m.personagem.is_none(),
        _ => false,
    };
    // árvore e construção têm a origem no pé, e a rocha no meio: qualquer folga aparece
    let limite = match &e.kind {
        EntityKind::Gerador { tipo, params } => match tipo.as_str() {
            "arvore" | "construcao" | "construção" => 0.1,
            "rocha" => {
                let p: generators::RockParams = params.deserialize_into().unwrap_or_default();
                0.5 * p.tamanho.y + 0.1 + 1e-3
            }
            _ => super::colocacao::QUEDA,
        },
        _ => super::colocacao::QUEDA,
    };
    if assenta && folga > limite && e.tags.iter().any(|t| t == crate::world::TAG_NO_CHAO) {
        c.aviso(
            pos,
            "no-chao-alto",
            format!(
                "'{}' fica {folga:.2} m acima do chão: com a etiqueta `no_chao`, a altura é a folga \
                 sobre o chão, não a altura no mundo",
                e.id
            ),
        );
    }
    if cena.dim == Dim::D2
        && (e.transform.translation.z - cena.sim.plane_z).abs() > 1e-4
        && !matches!(e.kind, EntityKind::Camera(_) | EntityKind::Luz(_))
    {
        c.aviso(
            pos,
            "fora-do-plano",
            format!(
                "cena 2D: '{}' está em z = {} (o plano é z = {})",
                e.id, e.transform.translation.z, cena.sim.plane_z
            ),
        );
    }
    if !c.ctx.eh_prefab && (e.quando.is_some() || e.chance.is_some()) {
        c.aviso(
            pos,
            "so-em-prefab",
            "'quando' e 'chance' só têm efeito em prefabs",
        );
    }
    if let Some(q) = &e.quando
        && let Err(err) = expr::parse(q)
    {
        let p = c.pos_texto(q, pos);
        c.erro(p, "condicao", format!("condição inválida: {err}"));
    }
    if let Some(ch) = e.chance
        && !(0.0..=1.0).contains(&ch)
    {
        c.erro(pos, "chance", "chance fora de 0..1");
    }

    match &e.kind {
        EntityKind::Asset { caminho, materiais } => {
            let p = c.pos_texto(caminho, pos);
            c.caminho(
                caminho,
                p,
                &[
                    ".asset.ron",
                    ".evpart",
                    ".glb",
                    ".gltf",
                    ".sdf.ron",
                    ".gen.ron",
                    ".mhm",
                    ".osim",
                    ".body.ron",
                ],
            );
            for novo in materiais.values() {
                c.material(novo, p);
            }
        }
        EntityKind::Gerador { tipo, params } => {
            if tipo.trim().is_empty() {
                c.erro(pos, "gerador-tipo", "gerador sem tipo");
            }
            if !matches!(params, Value::Map(_)) {
                c.aviso(
                    pos,
                    "gerador-params",
                    "parâmetros de gerador costumam ser um mapa",
                );
            }
            // o que o mundo só recusaria ao abrir a cena; parâmetro de prefab (`${nome}`) ainda é texto
            let especie = match tipo.as_str() {
                "arvore" => params.deserialize_into::<TreeParams>().ok(),
                "spec" => match params.deserialize_into::<GeneratorSpec>() {
                    Ok(GeneratorSpec::Arvore(p)) => Some(p),
                    _ => None,
                },
                _ => None,
            }
            .map(|p| p.especie);
            if let Some(Err(m)) = especie.map(TreeSpecies::exigir_particulas) {
                c.erro(pos, "gerador-especie", format!("'{}': {m}", e.id));
            }
            if tipo == crate::build::AGUA_CENARIO
                && let Ok(a) = params.deserialize_into::<generators::AguaCenario>()
                && let Err(m) = a.margem()
            {
                c.erro(pos, "gerador-forma", format!("'{}': {m}", e.id));
            }
            if tipo == crate::build::MATA {
                let r = (params.deserialize_into::<generators::mata::MataParams>())
                    .map_err(|m| m.to_string())
                    .and_then(|p| p.validar().map_err(|m| m.to_string()));
                if let Err(m) = r {
                    c.erro(pos, "gerador-mata", format!("'{}': {m}", e.id));
                }
            }
            if let Some(m) = params.get("material").and_then(Value::as_str) {
                let m = m.to_string();
                let p = c.pos_texto(&m, pos);
                c.material(&m, p);
            }
        }
        EntityKind::Sdf { forma, material } => {
            if !matches!(forma, Value::Map(_) | Value::Text(_)) {
                c.erro(
                    pos,
                    "sdf-forma",
                    "forma SDF precisa ser um mapa (árvore) ou texto",
                );
            }
            let p = c.pos_texto(material, pos);
            c.material(material, p);
        }
        EntityKind::Corpo { def, .. } => {
            if let Value::Text(caminho) = def {
                let p = c.pos_texto(caminho, pos);
                c.caminho(caminho, p, &[".body.ron", ".mhm", ".osim"]);
            } else if let Value::Map(m) = def {
                // humano do MPFB com músculos do OpenSim, ou definição em arquivo
                for (chave, ext) in [
                    ("osim", &[".osim"][..]),
                    ("mhm", &[".mhm"]),
                    ("arquivo", &[".body.ron", ".mhm", ".osim"]),
                    ("aparencia", &[".glb", ".gltf"]),
                ] {
                    if let Some(caminho) = m.get(chave).and_then(Value::as_str) {
                        let p = c.pos_texto(caminho, pos);
                        c.caminho(caminho, p, ext);
                    }
                }
            } else {
                c.erro(
                    pos,
                    "corpo-def",
                    "definição de corpo precisa ser um mapa ou um caminho",
                );
            }
        }
        EntityKind::Prefab {
            caminho,
            params,
            overrides,
        } => check_prefab(c, e, caminho, params, overrides, pos),
        EntityKind::Camera(cam) => {
            if cam.id != e.id {
                c.erro(
                    pos,
                    "camera-id",
                    format!(
                        "câmera com id '{}' dentro da entidade '{}' (precisam ser iguais)",
                        cam.id, e.id
                    ),
                );
            }
            if !(1.0..179.0).contains(&cam.fov_deg) {
                c.erro(pos, "camera-fov", "fov_deg fora de 1..179");
            }
            if !(cam.near > 0.0 && cam.far > cam.near) {
                c.erro(pos, "camera-planos", "precisa de 0 < near < far");
            }
            for alvo in camera_entity_refs(cam) {
                let existe = ids.contains(alvo)
                    || alvo
                        .split_once(ID_SEPARATOR)
                        .is_some_and(|(inst, _)| instancias.contains(inst));
                if !existe {
                    let p = c.pos_texto(alvo, pos);
                    c.aviso(
                        p,
                        "camera-alvo",
                        format!("câmera '{}' aponta para '{alvo}', que não existe na cena (pode surgir em jogo)", e.id),
                    );
                }
            }
        }
        EntityKind::Fonte(f) => check_source(c, f, pos),
        EntityKind::PinturaMaterial {
            regiao,
            material,
            apenas,
        } => {
            let p = c.pos_texto(material, pos);
            c.material(material, p);
            if let Some(a) = apenas {
                c.material(a, p);
            }
            match regiao {
                Region::Caixa { min, max } if !min.cmple(*max).all() => {
                    c.erro(pos, "regiao", "caixa com min maior que max")
                }
                Region::Esfera { raio, .. } if not_positive(*raio) => {
                    c.erro(pos, "regiao", "esfera com raio não positivo")
                }
                Region::Poligono {
                    pontos,
                    y_min,
                    y_max,
                } if pontos.len() < 3 || y_min > y_max => c.erro(
                    pos,
                    "regiao",
                    "polígono precisa de 3 pontos e y_min <= y_max",
                ),
                _ => {}
            }
        }
        EntityKind::Marcador { tipo, .. } => {
            if tipo.trim().is_empty() {
                c.aviso(pos, "marcador-tipo", "marcador sem tipo");
            }
        }
        EntityKind::Luz(l) => {
            if l.intensidade < 0.0 || l.alcance < 0.0 {
                c.erro(pos, "luz", "intensidade e alcance não podem ser negativos");
            }
        }
        EntityKind::Modelo(m) => {
            if m.caminho.trim().is_empty() {
                c.erro(pos, "modelo", "modelo sem caminho");
            } else if !m.caminho.starts_with("forma:") {
                let p = c.pos_texto(&m.caminho, pos);
                c.caminho(&m.caminho, p, &[".glb", ".gltf", ".fbx", ".obj", ".blend"]);
            }
            if !m.material.is_empty() {
                let p = c.pos_texto(&m.material, pos);
                c.material(&m.material, p);
            }
            if m.personagem.is_some() && m.veiculo.is_some() {
                c.erro(pos, "modelo", "personagem e veículo não podem estar juntos");
            }
            check_fisica(c, m.fisica.as_ref(), m.personagem.as_ref(), pos);
            if let Some(raiz) = c.ctx.raiz {
                for a in crate::ext::rigidos::conferir_modelo(raiz, m, e.transform.scale) {
                    c.aviso(pos, "colisor-diferente", format!("'{}': {a}", e.id));
                }
            }
            if m.veiculo.as_ref().is_some_and(|v| v.rodas.is_empty()) {
                c.erro(pos, "veiculo", "veículo sem rodas");
            }
            if !c.ctx.eh_prefab {
                for j in m.juntas.iter().filter(|j| !j.com.is_empty()) {
                    // dentro de uma instância a entidade só aparece na expansão
                    let topo = j.com.split(ID_SEPARATOR).next().unwrap_or_default();
                    if !ids.contains(topo) {
                        let p = c.pos_texto(&j.com, pos);
                        c.erro(
                            p,
                            "junta",
                            format!("a junta liga a '{}', que não existe na cena", j.com),
                        );
                    }
                }
            }
        }
        EntityKind::Sprite(s) => {
            if s.folha.0 == 0 || s.folha.1 == 0 {
                c.erro(
                    pos,
                    "sprite",
                    "a folha precisa de ao menos 1 coluna e 1 linha",
                );
            }
            let p = c.pos_texto(&s.imagem, pos);
            c.caminho(&s.imagem, p, &[".png"]);
            check_fisica(c, s.fisica.as_ref(), s.personagem.as_ref(), pos);
        }
        EntityKind::Emissor(e) => {
            if e.taxa < 0.0 || e.vida.0 <= 0.0 || e.vida.1 < e.vida.0 {
                c.erro(
                    pos,
                    "emissor",
                    "a taxa não pode ser negativa e a vida precisa de mínimo > 0 e <= máximo",
                );
            }
        }
    }
}

fn check_fisica<G: SceneGame>(
    c: &mut Checker<'_, '_, '_, G>,
    fisica: Option<&FisicaDef>,
    personagem: Option<&PersonagemDef>,
    pos: (u32, u32),
) {
    if let Some(f) = fisica {
        if f.forma == FormaColisor::Malha && f.tipo == TipoCorpo::Dinamico {
            c.erro(
                pos,
                "colisor",
                "a forma Malha só vale em corpo estático; use Convexo ou Decomposto no dinâmico",
            );
        }
        if f.massa.is_some_and(|m| !(m.is_finite() && m > 0.0)) {
            c.erro(pos, "massa", "a massa precisa ser maior que 0");
        }
    }
    if let Some(p) = personagem
        && p.raio > p.altura * 0.5
    {
        c.erro(
            pos,
            "personagem",
            "o raio do personagem não pode passar da metade da altura",
        );
    }
}

fn check_prefab<G: SceneGame>(
    c: &mut Checker<'_, '_, '_, G>,
    e: &SceneEntity,
    caminho: &str,
    params: &crate::value::ValueMap,
    overrides: &BTreeMap<String, crate::scene::EntityOverride>,
    pos: (u32, u32),
) {
    let p = c.pos_texto(caminho, pos);
    let eh_nome = !caminho.contains('/') && !caminho.contains('\\') && !caminho.ends_with(".ron");
    if !eh_nome && !c.caminho(caminho, p, &[".prefab.ron"]) {
        return;
    }
    let Some(lib) = c.ctx.prefabs.as_deref_mut() else {
        return;
    };
    // Valores com `${...}` (prefab dentro de prefab) só se conhecem na expansão.
    let conferiveis: crate::value::ValueMap = params
        .iter()
        .filter(|(_, v)| !matches!(v, Value::Text(t) if t.contains("${")))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let resultado = lib.get(caminho).map(|def| {
        let erros = def.check_params(&conferiveis);
        let locais: BTreeSet<String> = def.entidades.iter().map(|x| x.id.clone()).collect();
        let orfaos: Vec<String> = overrides
            .keys()
            .filter(|k| {
                let raiz = k.split(ID_SEPARATOR).next().unwrap_or(k);
                !locais.contains(raiz)
            })
            .cloned()
            .collect();
        (erros, orfaos)
    });
    match resultado {
        Ok((erros, orfaos)) => {
            for msg in erros {
                c.erro(p, "prefab-params", format!("instância '{}': {msg}", e.id));
            }
            for k in orfaos {
                let pk = c.pos_texto(&k, p);
                c.aviso(
                    pk,
                    "override-orfao",
                    format!(
                        "instância '{}' sobrescreve '{k}', que não existe mais no prefab",
                        e.id
                    ),
                );
            }
        }
        Err(err) => c.erro(p, "prefab-invalido", format!("prefab '{caminho}': {err}")),
    }
}

fn check_source<G: SceneGame>(c: &mut Checker<'_, '_, '_, G>, f: &SourceDef, pos: (u32, u32)) {
    match f {
        SourceDef::Nuvem {
            umidade,
            altitude,
            area,
            taxa,
            ..
        } => {
            if !(0.0..=1.0).contains(umidade) {
                c.erro(pos, "fonte-nuvem", "umidade da nuvem fora de 0..1");
            }
            if not_positive(*altitude) {
                c.erro(pos, "fonte-nuvem", "altitude da nuvem precisa ser positiva");
            }
            if not_positive(area.x) || area.y.is_nan() || area.y < 0.0 {
                c.erro(pos, "fonte-nuvem", "área da nuvem precisa ser positiva");
            }
            if *taxa < 0.0 {
                c.erro(pos, "fonte-nuvem", "taxa de chuva negativa");
            }
        }
        SourceDef::Nascente { taxa, material, .. } => {
            if *taxa < 0.0 {
                c.erro(pos, "fonte-nascente", "vazão negativa");
            }
            let p = c.pos_texto(material, pos);
            c.material(material, p);
        }
        SourceDef::Vento {
            direcao,
            velocidade,
            ..
        } => {
            if *velocidade < 0.0 {
                c.erro(pos, "fonte-vento", "velocidade negativa");
            }
            if direcao.length_squared() < 1e-12 {
                c.erro(pos, "fonte-vento", "direção do vento nula");
            }
        }
        SourceDef::Ignicao { raio, .. } => {
            if not_positive(*raio) {
                c.erro(pos, "fonte-ignicao", "raio de ignição precisa ser positivo");
            }
        }
        SourceDef::Temperatura { curva, .. } => {
            if curva
                .por_hora
                .iter()
                .any(|(h, _)| !(0.0..=24.0).contains(h))
            {
                c.erro(pos, "fonte-temperatura", "hora fora de 0..24 na curva");
            }
            if curva
                .por_estacao
                .iter()
                .any(|(d, _)| !(0.0..=366.0).contains(d))
            {
                c.erro(pos, "fonte-temperatura", "dia fora de 0..366 na curva");
            }
        }
    }
}
