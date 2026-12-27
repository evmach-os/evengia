//! Registro de materiais: nome ↔ id, definição e tabela física para o solver.

use crate::def::{ChamaDef, DeformacaoDef, MaterialDef, QueimaDef, SuperficieDef, VisualDef};
use crate::ligante::LiganteDef;
use serde::{Deserialize, Serialize};
use sim_core::{MaterialId, MaterialParams, MaterialTable};
use std::collections::BTreeMap;
use std::sync::OnceLock;

/// Registro de materiais. O id 0 é sempre `desconhecido`.
///
/// Guarda também as propriedades de ligação dos materiais que são ligantes (seção `ligante` do
/// arquivo; [`crate::ligante`]). Elas não vão no snapshot: um registro sem nenhum ligante (vindo
/// de um snapshot ou de [`MaterialRegistry::from_defs`]) usa os ligantes da biblioteca embutida
/// pelo nome.
///
/// `deformacao` e `superficie` também ficam fora do texto gravado, que assim é o mesmo de antes de existirem e
/// abre os estados antigos: vão à parte ([`MaterialRegistry::marcas`]). Sem elas, valem as da biblioteca
/// embutida, pelo nome. `queima`, `chama` e `respingo` não são gravadas: valem as do projeto aberto
/// ([`MaterialRegistry::completar_queima`], [`MaterialRegistry::completar_chama`],
/// [`MaterialRegistry::completar_respingo`]) ou as embutidas.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(from = "RegistroGravado", into = "RegistroGravado")]
pub struct MaterialRegistry {
    defs: Vec<MaterialDef>,
    by_name: BTreeMap<String, MaterialId>,
    ligantes: BTreeMap<String, LiganteDef>,
}

/// O registro como vai no snapshot. A ordem dos campos é o formato: não muda.
#[derive(Serialize, Deserialize)]
struct RegistroGravado {
    defs: Vec<DefGravada>,
    by_name: BTreeMap<String, MaterialId>,
}

#[derive(Serialize, Deserialize)]
struct DefGravada {
    version: u32,
    name: String,
    display_name: String,
    sound: String,
    physics: MaterialParams,
    visual: VisualDef,
}

impl From<MaterialRegistry> for RegistroGravado {
    fn from(r: MaterialRegistry) -> Self {
        Self {
            defs: r
                .defs
                .into_iter()
                .map(|d| DefGravada {
                    version: d.version,
                    name: d.name,
                    display_name: d.display_name,
                    sound: d.sound,
                    physics: d.physics,
                    visual: d.visual,
                })
                .collect(),
            by_name: r.by_name,
        }
    }
}

impl From<RegistroGravado> for MaterialRegistry {
    fn from(r: RegistroGravado) -> Self {
        let defs = r.defs.into_iter().map(|d| {
            let (deformacao, superficie, queima) = marcas_embutidas(&d.name);
            let chama = chama_embutida(&d.name);
            MaterialDef {
                version: d.version,
                name: d.name,
                display_name: d.display_name,
                sound: d.sound,
                physics: d.physics,
                visual: d.visual,
                deformacao,
                superficie,
                chama,
                queima,
                respingo: Default::default(),
            }
        });
        Self {
            defs: defs.collect(),
            by_name: r.by_name,
            ligantes: BTreeMap::new(),
        }
    }
}

type Marcas = (DeformacaoDef, SuperficieDef, QueimaDef);

fn marcas_embutidas(nome: &str) -> Marcas {
    static TABELA: OnceLock<BTreeMap<String, Marcas>> = OnceLock::new();
    TABELA
        .get_or_init(|| {
            MaterialRegistry::builtin()
                .defs
                .into_iter()
                .map(|d| (d.name, (d.deformacao, d.superficie, d.queima)))
                .collect()
        })
        .get(nome)
        .copied()
        .unwrap_or_default()
}

fn chama_embutida(nome: &str) -> ChamaDef {
    static TABELA: OnceLock<BTreeMap<String, ChamaDef>> = OnceLock::new();
    TABELA
        .get_or_init(|| {
            MaterialRegistry::builtin()
                .defs
                .into_iter()
                .map(|d| (d.name, d.chama))
                .collect()
        })
        .get(nome)
        .cloned()
        .unwrap_or_default()
}

impl Default for MaterialRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl MaterialRegistry {
    /// Registro só com o `desconhecido`.
    pub fn new() -> Self {
        let unknown = MaterialDef::default();
        let mut by_name = BTreeMap::new();
        by_name.insert(unknown.name.clone(), MaterialId::UNKNOWN);
        Self {
            defs: vec![unknown],
            by_name,
            ligantes: BTreeMap::new(),
        }
    }

    /// Insere ou substitui (mesmo nome mantém o id) e devolve o id.
    pub fn insert(&mut self, def: MaterialDef) -> MaterialId {
        if let Some(&id) = self.by_name.get(&def.name) {
            self.defs[id.index()] = def;
            return id;
        }
        let id = MaterialId(self.defs.len() as u16);
        self.by_name.insert(def.name.clone(), id);
        self.defs.push(def);
        id
    }

    /// Id pelo nome (aceita `mb:`); nome sem tabela → `MaterialId::UNKNOWN`.
    pub fn id(&self, name: &str) -> MaterialId {
        self.by_name
            .get(crate::strip_mb_prefix(name))
            .copied()
            .unwrap_or(MaterialId::UNKNOWN)
    }

    /// Id pelo nome, se existir.
    pub fn try_id(&self, name: &str) -> Option<MaterialId> {
        self.by_name.get(crate::strip_mb_prefix(name)).copied()
    }

    /// Deformação e superfície de cada material, em ordem de id, para gravar ao lado do registro.
    pub fn marcas(&self) -> Vec<(DeformacaoDef, SuperficieDef)> {
        self.defs
            .iter()
            .map(|d| (d.deformacao, d.superficie))
            .collect()
    }

    /// Repõe o que [`MaterialRegistry::marcas`] gravou.
    pub fn repor_marcas(&mut self, marcas: &[(DeformacaoDef, SuperficieDef)]) {
        for (d, m) in self.defs.iter_mut().zip(marcas) {
            (d.deformacao, d.superficie) = *m;
        }
    }

    /// Deformação e superfície de um estado salvo antes de elas existirem: pelo nome, as de `biblioteca` (a do
    /// projeto aberto, por cima da embutida). Quem não está nela fica como a leitura deixou: a embutida ou neutro.
    pub fn completar_marcas(&mut self, biblioteca: &MaterialRegistry) {
        for d in &mut self.defs {
            if let Some(id) = biblioteca.try_id(&d.name) {
                let b = biblioteca.get(id);
                (d.deformacao, d.superficie) = (b.deformacao, b.superficie);
            }
        }
    }

    /// A chama de cada material vem de `biblioteca` (a do projeto aberto, por cima da embutida), pelo nome.
    pub fn completar_chama(&mut self, biblioteca: &MaterialRegistry) {
        for d in &mut self.defs {
            if let Some(id) = biblioteca.try_id(&d.name) {
                d.chama = biblioteca.get(id).chama.clone();
            }
        }
    }

    /// A queima de cada material vem de `biblioteca` (a do projeto aberto, por cima da embutida), pelo nome.
    pub fn completar_queima(&mut self, biblioteca: &MaterialRegistry) {
        for d in &mut self.defs {
            if let Some(id) = biblioteca.try_id(&d.name) {
                d.queima = biblioteca.get(id).queima;
            }
        }
    }

    /// O respingo de cada material vem de `biblioteca` (a do projeto aberto, por cima da embutida), pelo nome.
    pub fn completar_respingo(&mut self, biblioteca: &MaterialRegistry) {
        for d in &mut self.defs {
            if let Some(id) = biblioteca.try_id(&d.name) {
                d.respingo = biblioteca.get(id).respingo;
            }
        }
    }

    /// Definição pelo id (ids inválidos caem no `desconhecido`).
    pub fn get(&self, id: MaterialId) -> &MaterialDef {
        self.defs.get(id.index()).unwrap_or(&self.defs[0])
    }

    /// Nome pelo id.
    pub fn name(&self, id: MaterialId) -> &str {
        &self.get(id).name
    }

    /// Todas as definições, em ordem de id.
    pub fn defs(&self) -> &[MaterialDef] {
        &self.defs
    }

    /// Quantidade de materiais.
    pub fn len(&self) -> usize {
        self.defs.len()
    }

    /// Sempre falso (há o `desconhecido`).
    pub fn is_empty(&self) -> bool {
        self.defs.is_empty()
    }

    /// Tabela física para o solver, na ordem dos ids.
    pub fn table(&self) -> MaterialTable {
        MaterialTable {
            params: self.defs.iter().map(|d| d.physics).collect(),
        }
    }

    /// Registro com a biblioteca padrão embutida no binário (`assets/materials`).
    pub fn builtin() -> Self {
        crate::library::MaterialLibrary::builtin()
            .registry()
            .clone()
    }

    /// Registro a partir de definições: `desconhecido` no id 0 e as demais em ordem de nome
    /// (ids estáveis para o mesmo conjunto de materiais). Nomes repetidos: vale a última.
    pub fn from_defs(defs: impl IntoIterator<Item = MaterialDef>) -> Self {
        let mut by: BTreeMap<String, MaterialDef> = BTreeMap::new();
        for d in defs {
            by.insert(crate::strip_mb_prefix(&d.name).to_string(), d);
        }
        let mut reg = Self::new();
        if let Some(u) = by.remove(crate::UNKNOWN_MATERIAL) {
            reg.insert(u);
        }
        for (_, d) in by {
            reg.insert(d);
        }
        reg
    }

    /// Impressão digital dos nomes na ordem dos ids (muda quando um material entra ou troca de
    /// id; usada para recompilar regras).
    pub fn fingerprint(&self) -> u64 {
        let mut h = sim_core::hash::StateHasher::default();
        h.write_u64(self.defs.len() as u64);
        for d in &self.defs {
            h.write(d.name.as_bytes());
            h.write(&[0]);
        }
        h.finish()
    }

    /// Nomes em ordem de id.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.defs.iter().map(|d| d.name.as_str())
    }

    /// Propriedades de ligação do material `id`, se for um ligante. Sem nenhum ligante
    /// registrado, cai nos ligantes da biblioteca embutida pelo nome.
    pub fn ligante(&self, id: MaterialId) -> Option<LiganteDef> {
        if id == MaterialId::UNKNOWN || id.index() >= self.defs.len() {
            return None;
        }
        self.ligante_por_nome(&self.defs[id.index()].name)
    }

    /// Propriedades de ligação pelo nome do material (aceita `mb:`), com a mesma regra de
    /// [`MaterialRegistry::ligante`].
    pub fn ligante_por_nome(&self, name: &str) -> Option<LiganteDef> {
        let name = crate::strip_mb_prefix(name);
        if self.ligantes.is_empty() {
            crate::ligante::builtin_ligante(name)
        } else {
            self.ligantes.get(name).copied()
        }
    }

    /// Ligantes registrados explicitamente (nome → propriedades), em ordem de nome.
    pub fn ligantes(&self) -> &BTreeMap<String, LiganteDef> {
        &self.ligantes
    }

    /// Marca (ou desmarca, com `None`) o material `name` como ligante.
    pub fn set_ligante(&mut self, name: &str, ligante: Option<LiganteDef>) {
        let name = crate::strip_mb_prefix(name).to_string();
        match ligante {
            Some(l) => {
                self.ligantes.insert(name, l);
            }
            None => {
                self.ligantes.remove(&name);
            }
        }
    }

    /// Troca todos os ligantes registrados.
    pub fn set_ligantes(&mut self, ligantes: BTreeMap<String, LiganteDef>) {
        self.ligantes = ligantes;
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    /// O registro gravado é byte a byte o de antes de `deformacao` e `superficie` existirem, e as marcas de um
    /// material do projeto voltam pela lista à parte.
    #[test]
    fn o_formato_gravado_e_o_de_antes() {
        #[derive(Serialize)]
        struct Antigo<'a>(Vec<DefAntiga<'a>>, &'a BTreeMap<String, MaterialId>);
        #[derive(Serialize)]
        struct DefAntiga<'a>(
            u32,
            &'a str,
            &'a str,
            &'a str,
            MaterialParams,
            &'a VisualDef,
        );
        let mut r = MaterialRegistry::builtin();
        let mut meu = r.get(r.id("ferro")).clone();
        meu.name = "meu".into();
        meu.deformacao.limite = 123.0;
        meu.superficie.segura = 0.875;
        r.insert(meu);
        let velho = Antigo(
            r.defs()
                .iter()
                .map(|d| {
                    let (a, b, c) = (&d.name, &d.display_name, &d.sound);
                    DefAntiga(d.version, a, b, c, d.physics, &d.visual)
                })
                .collect(),
            &r.by_name,
        );
        let velho = postcard::to_allocvec(&velho).expect("antigo");
        assert_eq!(postcard::to_allocvec(&r).expect("novo"), velho);
        let mut volta: MaterialRegistry = postcard::from_bytes(&velho).expect("abrir");
        let id = r.id("ferro");
        assert_eq!(
            volta.get(id),
            r.get(id),
            "sem a lista, a biblioteca embutida"
        );
        assert_ne!(volta.defs(), r.defs());
        // a lista vai ao snapshot no mesmo formato binário, com materiais que não sujam no meio
        let lista = postcard::to_allocvec(&r.marcas()).expect("gravar");
        let lista: Vec<(DeformacaoDef, SuperficieDef)> =
            postcard::from_bytes(&lista).expect("ler as marcas");
        volta.repor_marcas(&lista);
        assert_eq!(volta.defs(), r.defs());
    }
}
