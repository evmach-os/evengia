//! Prefabs (`*.prefab.ron`): conjuntos prontos e parametrizados (casa, ponte, acampamento...)
//! que se colocam na cena como uma entidade `Prefab`.
//!
//! - **Parâmetros** com tipo e padrão (`material: "madeira"|"pedra"`, `quebrada: bool`); o
//!   parâmetro embutido `seed` (sorteios da instância) e o `id` (id da instância) estão sempre
//!   disponíveis.
//! - **Entidades condicionais**: `quando: Some("quebrada == true")` e `chance: Some(0.5)`.
//! - **Substituição** `${param}` em qualquer texto (`material: "${material}"`); um texto que é
//!   só `${param}` vira o próprio valor (número, vetor...).
//! - **Herança viva**: a expansão relê o original sempre que o arquivo muda; a instância só
//!   guarda parâmetros e sobrescritas por id de entidade, e só o que foi sobrescrito difere do
//!   original.
//! - **Regras de jogo** do prefab ([`SceneGame`]) são instanciadas com o prefixo da instância e
//!   a transformação, e funcionam onde o prefab for colocado.
//! - **Regiões**: cenas referenciadas (`referencias`) são montadas do mesmo jeito, com prefixo e
//!   transformação composta ([`resolve_scene`]).

pub mod expr;

use crate::error::{WorldError, WorldResult};
use crate::format::{from_ron_str, read_text, to_ron_pretty, write_text};
use crate::project::paths::ProjectPaths;
use crate::scene::{
    EntityKind, ID_SEPARATOR, SCENE_FORMAT_VERSION, Scene, SceneEntity, SceneGame, migracao,
    read_scene_version, transform_camera,
};
use crate::value::{Value, ValueMap};
use serde::{Deserialize, Serialize};
use sim_core::{DetRng, Transform};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Profundidade máxima de prefabs dentro de prefabs (e regiões dentro de regiões).
pub const MAX_NESTING: usize = 16;

/// Tipo de um parâmetro de prefab.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ParamType {
    /// Verdadeiro ou falso.
    Bool,
    /// Inteiro.
    Inteiro,
    /// Número real (aceita inteiro).
    Real,
    /// Texto.
    Texto,
    /// Vetor 3D.
    Vetor,
    /// Lista.
    Lista,
    /// Mapa.
    Mapa,
}

impl ParamType {
    /// O valor serve para este tipo.
    pub fn accepts(self, v: &Value) -> bool {
        match self {
            ParamType::Bool => matches!(v, Value::Bool(_)),
            ParamType::Inteiro => v.as_i64().is_some() && !matches!(v, Value::Bool(_)),
            ParamType::Real => v.as_f64().is_some(),
            ParamType::Texto => matches!(v, Value::Text(_)),
            ParamType::Vetor => v.as_vec3().is_some(),
            ParamType::Lista => matches!(v, Value::List(_)),
            ParamType::Mapa => matches!(v, Value::Map(_)),
        }
    }

    /// Converte para a forma canônica do tipo (inteiro → real, lista de 3 → vetor).
    pub fn coerce(self, v: Value) -> Value {
        match self {
            ParamType::Real => v.as_f64().map(Value::Float).unwrap_or(v),
            ParamType::Inteiro => v.as_i64().map(Value::Int).unwrap_or(v),
            ParamType::Vetor => v.as_vec3().map(Value::Vec3).unwrap_or(v),
            _ => v,
        }
    }
}

/// Definição de um parâmetro.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParamDef {
    /// Tipo.
    pub tipo: ParamType,
    /// Valor padrão.
    pub padrao: Value,
    /// Valores permitidos (vazio = qualquer um do tipo).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub opcoes: Vec<Value>,
    /// Mínimo (números).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    /// Máximo (números).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    /// Descrição (inspetor do compositor).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub descricao: String,
}

impl ParamDef {
    /// Confere um valor.
    pub fn check(&self, nome: &str, v: &Value) -> Result<(), String> {
        if !self.tipo.accepts(v) {
            return Err(format!(
                "parâmetro '{nome}' espera {:?}, recebeu {} ({})",
                self.tipo,
                v.type_name(),
                v.to_ron()
            ));
        }
        let v = self.tipo.coerce(v.clone());
        if !self.opcoes.is_empty() && !self.opcoes.iter().any(|o| self.tipo.coerce(o.clone()) == v)
        {
            let ops: Vec<String> = self.opcoes.iter().map(Value::to_ron).collect();
            return Err(format!(
                "parâmetro '{nome}' = {} não está entre as opções [{}]",
                v.to_ron(),
                ops.join(", ")
            ));
        }
        if let Some(x) = v.as_f64()
            && (self.min.is_some_and(|m| x < m) || self.max.is_some_and(|m| x > m))
        {
            return Err(format!(
                "parâmetro '{nome}' = {x} fora do intervalo [{}, {}]",
                self.min.map_or("-∞".into(), |m| m.to_string()),
                self.max.map_or("+∞".into(), |m| m.to_string())
            ));
        }
        Ok(())
    }
}

/// Parâmetros embutidos (não precisam ser declarados).
pub const BUILTIN_PARAMS: [&str; 2] = ["seed", "id"];

/// Prefab: cena referenciável com parâmetros.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    deny_unknown_fields,
    bound(serialize = "G: SceneGame", deserialize = "G: SceneGame")
)]
pub struct PrefabDef<G: SceneGame = ()> {
    /// Versão do formato (a mesma das cenas; ausente = 0, migrada ao salvar).
    #[serde(default)]
    pub version: u32,
    /// Nome para exibir.
    pub nome: String,
    /// Descrição.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub descricao: String,
    /// Categoria na biblioteca (`construcao`, `encontro`...).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub categoria: String,
    /// Parâmetros.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, ParamDef>,
    /// Entidades (ids locais; viram `instancia/id` ao expandir).
    #[serde(default)]
    pub entidades: Vec<SceneEntity>,
    /// Regras de jogo do prefab (gatilhos, spawns, objetivos).
    #[serde(default, skip_serializing_if = "SceneGame::is_empty")]
    pub game: G,
}

impl<G: SceneGame> PrefabDef<G> {
    /// Prefab vazio.
    pub fn new(nome: &str) -> Self {
        Self {
            version: SCENE_FORMAT_VERSION,
            nome: nome.to_string(),
            descricao: String::new(),
            categoria: String::new(),
            params: BTreeMap::new(),
            entidades: Vec::new(),
            game: G::default(),
        }
    }

    /// Lê de texto RON.
    pub fn from_ron_str(texto: &str, arquivo: &str) -> WorldResult<Self> {
        let v = read_scene_version(texto, arquivo)?;
        if v > SCENE_FORMAT_VERSION {
            return Err(WorldError::Versao {
                formato: "prefab",
                versao: v,
                suportada: SCENE_FORMAT_VERSION,
            });
        }
        let def: Self = from_ron_str(texto, arquivo)?;
        if v == SCENE_FORMAT_VERSION {
            return Ok(def);
        }
        from_ron_str(&migracao::migrar_texto(texto, arquivo)?.0, arquivo)
    }

    /// Texto RON legível (sempre no formato atual).
    pub fn to_ron_string(&self) -> WorldResult<String> {
        let mut d = self.clone();
        d.version = SCENE_FORMAT_VERSION;
        to_ron_pretty(&d)
    }

    /// Salva num arquivo.
    pub fn save(&self, caminho: &Path) -> WorldResult<()> {
        write_text(caminho, &self.to_ron_string()?)
    }

    /// Erros dos parâmetros de uma instância (desconhecidos, tipo, opções, intervalo).
    pub fn check_params(&self, dados: &ValueMap) -> Vec<String> {
        let mut erros = Vec::new();
        for (k, v) in dados {
            match self.params.get(k) {
                Some(p) => {
                    if let Err(e) = p.check(k, v) {
                        erros.push(e);
                    }
                }
                None if k == "seed" => {
                    if v.as_i64().is_none() {
                        erros.push("parâmetro 'seed' precisa ser inteiro".into());
                    }
                }
                None => erros.push(format!(
                    "parâmetro desconhecido '{k}' (o prefab '{}' aceita: {})",
                    self.nome,
                    self.params.keys().cloned().collect::<Vec<_>>().join(", ")
                )),
            }
        }
        erros
    }

    /// Valores finais dos parâmetros: padrões, mais os da instância, mais `seed` e `id`. Em
    /// erro, as mensagens de [`PrefabDef::check_params`] juntas.
    pub fn resolve_params(
        &self,
        dados: &ValueMap,
        seed: u64,
        id: &str,
    ) -> Result<ValueMap, String> {
        let erros = self.check_params(dados);
        if !erros.is_empty() {
            return Err(erros.join("; "));
        }
        let mut out = ValueMap::new();
        for (k, p) in &self.params {
            let v = dados.get(k).cloned().unwrap_or_else(|| p.padrao.clone());
            out.insert(k.clone(), p.tipo.coerce(v));
        }
        out.insert("seed".into(), Value::Int(seed as i64));
        out.insert("id".into(), Value::Text(id.to_string()));
        Ok(out)
    }
}

/// Resultado da expansão de uma instância de prefab.
#[derive(Clone, Debug)]
pub struct PrefabExpansion<G: SceneGame = ()> {
    /// Entidades finais (ids com prefixo, transformação composta, sem prefabs aninhados).
    pub entidades: Vec<SceneEntity>,
    /// Instâncias aninhadas (id com prefixo → ids das entidades finais que geraram).
    pub grupos: BTreeMap<String, Vec<String>>,
    /// Entidades `Prefab` das instâncias aninhadas (id com prefixo, transformação composta).
    pub instancias: BTreeMap<String, SceneEntity>,
    /// Seção de jogo instanciada (do prefab e dos aninhados).
    pub game: G,
    /// Parâmetros finais usados.
    pub params: ValueMap,
}

#[derive(Clone, Debug)]
struct CacheEntry<G: SceneGame> {
    modificado: Option<SystemTime>,
    tamanho: u64,
    def: PrefabDef<G>,
}

/// Biblioteca de prefabs: pasta `prefabs/` do projeto e a biblioteca padrão da engine.
#[derive(Clone, Debug)]
pub struct PrefabLibrary<G: SceneGame = ()> {
    raiz: Option<PathBuf>,
    pastas: Vec<PathBuf>,
    cache: BTreeMap<PathBuf, CacheEntry<G>>,
    memoria: BTreeMap<String, PrefabDef<G>>,
}

impl<G: SceneGame> PrefabLibrary<G> {
    /// Biblioteca do projeto em `raiz` (busca por nome em `<raiz>/prefabs`).
    pub fn new(raiz: Option<&Path>) -> Self {
        let mut pastas = Vec::new();
        if let Some(r) = raiz {
            pastas.push(r.join("prefabs"));
        }
        Self {
            raiz: raiz.map(Path::to_path_buf),
            pastas,
            cache: BTreeMap::new(),
            memoria: BTreeMap::new(),
        }
    }

    /// Acrescenta uma pasta de busca (ex.: biblioteca padrão da engine), depois das do projeto.
    pub fn with_default_dir(mut self, pasta: &Path) -> Self {
        self.pastas.push(pasta.to_path_buf());
        self
    }

    /// Pasta do projeto.
    pub fn root(&self) -> Option<&Path> {
        self.raiz.as_deref()
    }

    /// Define um prefab em memória (sobrepõe o arquivo de mesmo caminho/nome).
    pub fn insert(&mut self, caminho: &str, def: PrefabDef<G>) {
        self.memoria.insert(caminho.to_string(), def);
    }

    /// Esquece o que foi lido (força reler os arquivos na próxima expansão).
    pub fn invalidate(&mut self) {
        self.cache.clear();
    }

    /// Acha o arquivo de um prefab: caminho relativo ao projeto (seguro, sem sair da pasta) ou
    /// nome (`casa` → `prefabs/casa.prefab.ron`, depois a biblioteca padrão).
    pub fn resolve(&self, caminho: &str) -> WorldResult<PathBuf> {
        let eh_nome =
            !caminho.contains('/') && !caminho.contains('\\') && !caminho.ends_with(".ron");
        if eh_nome {
            for p in &self.pastas {
                let c = p.join(format!("{caminho}.prefab.ron"));
                if c.is_file() {
                    return Ok(c);
                }
            }
            return Err(WorldError::Prefab(format!(
                "prefab '{caminho}' não encontrado nas pastas de prefabs"
            )));
        }
        if let Some(raiz) = &self.raiz {
            let p = ProjectPaths::new(raiz).resolve(caminho)?;
            if p.is_file() {
                return Ok(p);
            }
        } else {
            let p = PathBuf::from(caminho);
            if p.is_file() {
                return Ok(p);
            }
        }
        for pasta in self.pastas.iter().skip(usize::from(self.raiz.is_some())) {
            let c = pasta.join(caminho);
            if c.is_file() {
                return Ok(c);
            }
        }
        Err(WorldError::Prefab(format!(
            "arquivo de prefab '{caminho}' não existe"
        )))
    }

    /// Definição atual de um prefab (relê o arquivo se ele mudou desde a última leitura).
    pub fn get(&mut self, caminho: &str) -> WorldResult<&PrefabDef<G>> {
        if self.memoria.contains_key(caminho) {
            return self
                .memoria
                .get(caminho)
                .ok_or_else(|| WorldError::Prefab(caminho.to_string()));
        }
        let arquivo = self.resolve(caminho)?;
        let meta = std::fs::metadata(&arquivo).map_err(|e| WorldError::io(&arquivo, e))?;
        let modificado = meta.modified().ok();
        let tamanho = meta.len();
        let valido = self
            .cache
            .get(&arquivo)
            .is_some_and(|c| c.modificado == modificado && c.tamanho == tamanho);
        if !valido {
            let texto = read_text(&arquivo)?;
            let def = PrefabDef::<G>::from_ron_str(&texto, caminho)?;
            self.cache.insert(
                arquivo.clone(),
                CacheEntry {
                    modificado,
                    tamanho,
                    def,
                },
            );
        }
        self.cache
            .get(&arquivo)
            .map(|c| &c.def)
            .ok_or_else(|| WorldError::Prefab(caminho.to_string()))
    }

    /// Converte as sobrescritas marcadas com [`crate::EntityOverride::frente_antiga`] das instâncias
    /// da cena. Instância cujo prefab não abre fica marcada, e é convertida ao expandir.
    pub fn converter_frentes(&mut self, cena: &mut Scene<G>) {
        let seed = cena.seed;
        for e in &mut cena.entidades {
            let EntityKind::Prefab { overrides, .. } = &e.kind else {
                continue;
            };
            let marcadas: Vec<String> = overrides
                .iter()
                .filter(|(_, o)| o.frente_antiga)
                .map(|(k, _)| k.clone())
                .collect();
            let mut novas = Vec::new();
            for k in marcadas {
                let base = self.entidade_base(e, &k, seed, 0);
                if let (Some(b), EntityKind::Prefab { overrides, .. }) = (base, &e.kind)
                    && let Some(Ok(o)) = overrides.get(&k).map(|o| o.convertida(&b))
                {
                    novas.push((k, o));
                }
            }
            if let EntityKind::Prefab { overrides, .. } = &mut e.kind {
                overrides.extend(novas);
            }
        }
    }

    /// Entidade do prefab que a sobrescrita `chave` (`porta`, `sala/porta`) atinge, com os
    /// parâmetros da instância e sem a própria sobrescrita.
    fn entidade_base(
        &mut self,
        inst: &SceneEntity,
        chave: &str,
        cena_seed: u64,
        nivel: usize,
    ) -> Option<SceneEntity> {
        let EntityKind::Prefab {
            caminho, params, ..
        } = &inst.kind
        else {
            return None;
        };
        if nivel >= MAX_NESTING {
            return None;
        }
        let def = self.get(caminho).ok()?.clone();
        let seed = params
            .get("seed")
            .and_then(Value::as_i64)
            .map_or_else(|| derive_seed(cena_seed, &inst.id), |s| s as u64);
        let vals = def.resolve_params(params, seed, &inst.id).ok()?;
        let (local, resto) = match chave.split_once(ID_SEPARATOR) {
            Some((l, r)) => (l, Some(r)),
            None => (chave, None),
        };
        let e = def.entidades.iter().find(|e| e.id == local)?;
        let mut e = substitute_params(e, &vals).ok()?;
        e.converter_frente();
        let Some(resto) = resto else {
            return Some(e);
        };
        // ao expandir, a sobrescrita de fora substitui a que o prefab do meio tiver na mesma
        // entidade: a base é a do prefab mais interno
        e.id = format!("{}{ID_SEPARATOR}{}", inst.id, e.id);
        self.entidade_base(&e, resto, cena_seed, nivel + 1)
    }

    /// Prefabs disponíveis (nome → arquivo), projeto primeiro; nomes repetidos ficam com o do
    /// projeto.
    pub fn list(&self) -> Vec<(String, PathBuf)> {
        let mut vistos = BTreeSet::new();
        let mut out = Vec::new();
        for pasta in &self.pastas {
            if !pasta.is_dir() {
                continue;
            }
            for ent in walkdir::WalkDir::new(pasta)
                .sort_by_file_name()
                .into_iter()
                .filter_map(Result::ok)
            {
                let nome = ent.file_name().to_string_lossy().to_string();
                if let Some(base) = nome.strip_suffix(".prefab.ron")
                    && vistos.insert(base.to_string())
                {
                    out.push((base.to_string(), ent.path().to_path_buf()));
                }
            }
        }
        for k in self.memoria.keys() {
            if vistos.insert(k.clone()) {
                out.push((k.clone(), PathBuf::from(k)));
            }
        }
        out
    }

    /// Expande uma instância (entidade `Prefab`) colocada na cena.
    pub fn expand(
        &mut self,
        instancia: &SceneEntity,
        cena: &Scene<G>,
    ) -> WorldResult<PrefabExpansion<G>> {
        self.expand_rec(instancia, cena.seed, &mut Vec::new())
    }

    fn expand_rec(
        &mut self,
        inst: &SceneEntity,
        cena_seed: u64,
        pilha: &mut Vec<String>,
    ) -> WorldResult<PrefabExpansion<G>> {
        let EntityKind::Prefab {
            caminho,
            params,
            overrides,
        } = &inst.kind
        else {
            return Err(WorldError::Prefab(format!(
                "'{}' não é uma instância de prefab",
                inst.id
            )));
        };
        if pilha.iter().any(|p| p == caminho) {
            return Err(WorldError::Prefab(format!(
                "ciclo de prefabs: {} → {caminho}",
                pilha.join(" → ")
            )));
        }
        if pilha.len() >= MAX_NESTING {
            return Err(WorldError::Prefab("prefabs aninhados demais".into()));
        }
        let def = self.get(caminho)?.clone();
        let seed = params
            .get("seed")
            .and_then(Value::as_i64)
            .map_or_else(|| derive_seed(cena_seed, &inst.id), |s| s as u64);
        let vals = def
            .resolve_params(params, seed, &inst.id)
            .map_err(|e| WorldError::Prefab(format!("instância '{}': {e}", inst.id)))?;
        let mut rng = DetRng::new(seed);
        let locais: BTreeSet<String> = def.entidades.iter().map(|e| e.id.clone()).collect();
        let prefixo = inst.id.clone();
        let renomear = |id: &str| -> String {
            let raiz = id.split(ID_SEPARATOR).next().unwrap_or(id);
            if locais.contains(raiz) {
                format!("{prefixo}{ID_SEPARATOR}{id}")
            } else {
                id.to_string()
            }
        };

        let mut out = PrefabExpansion {
            entidades: Vec::new(),
            grupos: BTreeMap::new(),
            instancias: BTreeMap::new(),
            game: def
                .game
                .instantiate_with_params(&inst.id, &inst.transform, &vals),
            params: vals.clone(),
        };
        pilha.push(caminho.clone());
        for e in &def.entidades {
            if let Some(q) = &e.quando {
                let ok = expr::eval_condition(q, &vals).map_err(|err| {
                    WorldError::Prefab(format!("'{caminho}', entidade '{}': {err}", e.id))
                })?;
                if !ok {
                    continue;
                }
            }
            if let Some(ch) = e.chance
                && rng.next_f32() >= ch
            {
                continue;
            }
            let mut ent = substitute_params(e, &vals).map_err(|err| {
                WorldError::Prefab(format!("'{caminho}', entidade '{}': {err}", e.id))
            })?;
            ent.quando = None;
            ent.chance = None;
            ent.converter_frente();
            let local_id = ent.id.clone();
            if let Some(ov) = overrides.get(&local_id) {
                if ov.removida {
                    continue;
                }
                ov.apply(&mut ent).map_err(|err| {
                    WorldError::Prefab(format!("sobrescrita de '{}/{local_id}': {err}", inst.id))
                })?;
            }
            ent.transform = inst.transform.mul(&ent.transform);
            ent.id = format!("{prefixo}{ID_SEPARATOR}{local_id}");
            if let EntityKind::Camera(c) = &mut ent.kind {
                let mut nova = transform_camera(c, &inst.transform, &renomear);
                nova.id = ent.id.clone();
                *c = nova;
            }
            if let EntityKind::Prefab {
                overrides: ov_aninhado,
                ..
            } = &mut ent.kind
            {
                let pref = format!("{local_id}{ID_SEPARATOR}");
                for (k, v) in overrides {
                    if let Some(resto) = k.strip_prefix(&pref) {
                        ov_aninhado.insert(resto.to_string(), v.clone());
                    }
                }
                let sub = self.expand_rec(&ent, cena_seed, pilha)?;
                out.grupos.insert(
                    ent.id.clone(),
                    sub.entidades.iter().map(|x| x.id.clone()).collect(),
                );
                out.grupos.extend(sub.grupos);
                out.instancias.extend(sub.instancias);
                out.instancias.insert(ent.id.clone(), ent.clone());
                out.entidades.extend(sub.entidades);
                out.game.merge(sub.game);
                continue;
            }
            out.entidades.push(ent);
        }
        pilha.pop();
        Ok(out)
    }
}

/// Seed de uma instância derivado do seed da cena e do id (estável entre máquinas).
pub fn derive_seed(cena_seed: u64, id: &str) -> u64 {
    let mut h = blake3::Hasher::new();
    h.update(&cena_seed.to_le_bytes());
    h.update(id.as_bytes());
    let b = h.finalize();
    let b = b.as_bytes();
    u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}

/// Troca `${param}` pelos valores em todos os textos da entidade.
pub fn substitute_params(e: &SceneEntity, vals: &ValueMap) -> Result<SceneEntity, String> {
    let mut v = Value::from_serialize(e).map_err(|x| x.to_string())?;
    let mut erro: Option<String> = None;
    v.visit_texts_mut(&mut |s: &str| {
        if !s.contains("${") {
            return None;
        }
        if let Some(nome) = s.strip_prefix("${").and_then(|r| r.strip_suffix('}'))
            && !nome.contains("${")
            && !nome.contains('}')
        {
            return match vals.get(nome) {
                Some(val) => Some(val.clone()),
                None => {
                    erro.get_or_insert_with(|| format!("parâmetro desconhecido em '${{{nome}}}'"));
                    None
                }
            };
        }
        let mut out = String::new();
        let mut resto = s;
        while let Some(i) = resto.find("${") {
            out.push_str(&resto[..i]);
            let depois = &resto[i + 2..];
            match depois.find('}') {
                Some(j) => {
                    let nome = &depois[..j];
                    match vals.get(nome) {
                        Some(val) => out.push_str(&val.to_string()),
                        None => {
                            erro.get_or_insert_with(|| {
                                format!("parâmetro desconhecido em '${{{nome}}}'")
                            });
                        }
                    }
                    resto = &depois[j + 1..];
                }
                None => {
                    out.push_str(&resto[i..]);
                    resto = "";
                }
            }
        }
        out.push_str(resto);
        Some(Value::Text(out))
    });
    if let Some(e) = erro {
        return Err(e);
    }
    v.deserialize_into::<SceneEntity>()
        .map_err(|x| x.to_string())
}

/// Cena resolvida: prefabs e regiões expandidos numa lista plana de entidades.
#[derive(Clone, Debug)]
pub struct ResolvedScene<G: SceneGame = ()> {
    /// Entidades finais (sem `Prefab`), ids com prefixo de instância/região.
    pub entidades: Vec<SceneEntity>,
    /// Instâncias e regiões (id → ids das entidades finais).
    pub grupos: BTreeMap<String, Vec<String>>,
    /// Instâncias de prefab, inclusive aninhadas (id → entidade `Prefab` com transformação
    /// composta).
    pub instancias: BTreeMap<String, SceneEntity>,
    /// Regiões montadas (id → transformação).
    pub regioes: BTreeMap<String, Transform>,
    /// Seção de jogo combinada (cena + prefabs + regiões).
    pub game: G,
    /// Variáveis iniciais combinadas (as da cena ganham das regiões).
    pub variaveis: ValueMap,
}

/// Resolve uma cena: expande prefabs (com herança viva) e monta as regiões referenciadas.
pub fn resolve_scene<G: SceneGame>(
    cena: &Scene<G>,
    lib: &mut PrefabLibrary<G>,
) -> WorldResult<ResolvedScene<G>> {
    resolve_rec(
        cena,
        lib,
        "",
        &Transform::IDENTITY,
        cena.seed,
        &mut Vec::new(),
    )
}

fn resolve_rec<G: SceneGame>(
    cena: &Scene<G>,
    lib: &mut PrefabLibrary<G>,
    prefixo: &str,
    t: &Transform,
    seed_raiz: u64,
    pilha: &mut Vec<String>,
) -> WorldResult<ResolvedScene<G>> {
    let pref = |id: &str| -> String {
        if prefixo.is_empty() {
            id.to_string()
        } else {
            format!("{prefixo}{ID_SEPARATOR}{id}")
        }
    };
    let ids_locais = cena.entity_ids();
    let renomear = |id: &str| -> String {
        let raiz = id.split(ID_SEPARATOR).next().unwrap_or(id);
        if ids_locais.contains(raiz) {
            pref(id)
        } else {
            id.to_string()
        }
    };
    let mut out = ResolvedScene {
        entidades: Vec::new(),
        grupos: BTreeMap::new(),
        instancias: BTreeMap::new(),
        regioes: BTreeMap::new(),
        game: if prefixo.is_empty() {
            cena.game.clone()
        } else {
            cena.game.instantiate(prefixo, t)
        },
        variaveis: cena.variaveis.clone(),
    };
    for e in &cena.entidades {
        let mut ent = e.clone();
        ent.transform = t.mul(&e.transform);
        ent.id = pref(&e.id);
        if let EntityKind::Camera(c) = &mut ent.kind {
            let mut nova = transform_camera(c, t, &renomear);
            nova.id = ent.id.clone();
            *c = nova;
        }
        if matches!(ent.kind, EntityKind::Prefab { .. }) {
            let exp = lib.expand_rec(&ent, seed_raiz, &mut Vec::new())?;
            out.grupos.insert(
                ent.id.clone(),
                exp.entidades.iter().map(|x| x.id.clone()).collect(),
            );
            out.grupos.extend(exp.grupos);
            out.entidades.extend(exp.entidades);
            out.game.merge(exp.game);
            out.instancias.extend(exp.instancias);
            out.instancias.insert(ent.id.clone(), ent);
            continue;
        }
        out.entidades.push(ent);
    }
    for r in &cena.referencias {
        if pilha.iter().any(|p| p == &r.caminho) || pilha.len() >= MAX_NESTING {
            return Err(WorldError::Prefab(format!(
                "referência circular de cenas: {} → {}",
                pilha.join(" → "),
                r.caminho
            )));
        }
        let raiz = lib.root().map(Path::to_path_buf).ok_or_else(|| {
            WorldError::Prefab(format!(
                "a região '{}' precisa da pasta do projeto para ser lida",
                r.id
            ))
        })?;
        let arquivo = ProjectPaths::new(&raiz).resolve(&r.caminho)?;
        let sub_cena = Scene::<G>::load(&arquivo)?;
        pilha.push(r.caminho.clone());
        let id_regiao = pref(&r.id);
        let t_regiao = t.mul(&r.transform);
        let sub = resolve_rec(&sub_cena, lib, &id_regiao, &t_regiao, seed_raiz, pilha)?;
        pilha.pop();
        out.grupos.insert(
            id_regiao.clone(),
            sub.entidades.iter().map(|x| x.id.clone()).collect(),
        );
        out.regioes.insert(id_regiao, t_regiao);
        out.grupos.extend(sub.grupos);
        out.instancias.extend(sub.instancias);
        out.regioes.extend(sub.regioes);
        out.entidades.extend(sub.entidades);
        out.game.merge(sub.game);
        for (k, v) in sub.variaveis {
            out.variaveis.entry(k).or_insert(v);
        }
    }
    Ok(out)
}
