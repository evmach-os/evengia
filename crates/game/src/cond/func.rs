//! Funções da linguagem de condições: nomes, parâmetros, tipos e documentação.

/// Tipo estático de um valor da linguagem.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tipo {
    /// Verdadeiro ou falso.
    Bool,
    /// Número (inteiro ou real).
    Num,
    /// Texto.
    Texto,
    /// Vetor 3D (com `.x`, `.y`, `.z`).
    Vetor,
    /// Qualquer (só se sabe ao avaliar: `var`, `prop`).
    Qualquer,
}

impl Tipo {
    /// Nome em português.
    pub fn nome(self) -> &'static str {
        match self {
            Tipo::Bool => "booleano",
            Tipo::Num => "número",
            Tipo::Texto => "texto",
            Tipo::Vetor => "vetor",
            Tipo::Qualquer => "valor",
        }
    }
}

/// O que um parâmetro de função nomeia (usado na checagem, na análise e para renomear ids
/// quando a seção de jogo de um prefab é instanciada).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParamKind {
    /// Id de entidade (`"player"`, `"@ator"`, `"casa1/porta"`).
    Entidade,
    /// Entidade ou vetor (`distance`).
    EntidadeOuVetor,
    /// Região: id de gatilho, de checkpoint ou de entidade com volume.
    Regiao,
    /// Id de gatilho.
    Gatilho,
    /// Id de objetivo.
    Objetivo,
    /// Id de máquina de estados.
    Maquina,
    /// Etiqueta.
    Tag,
    /// Nome de material.
    Material,
    /// Nome de variável de jogo.
    Variavel,
    /// Id de item.
    Item,
    /// Tipo de evento.
    Evento,
    /// Origem de evento (id de gatilho, entidade, objetivo...).
    Origem,
    /// Id de corrida.
    Corrida,
    /// Texto livre.
    Texto,
    /// Número.
    Numero,
    /// Valor qualquer.
    Valor,
}

impl ParamKind {
    /// Tipo esperado do argumento.
    pub fn tipo(self) -> Tipo {
        match self {
            ParamKind::Numero => Tipo::Num,
            ParamKind::Valor => Tipo::Qualquer,
            ParamKind::EntidadeOuVetor => Tipo::Qualquer,
            _ => Tipo::Texto,
        }
    }

    /// Nome em português.
    pub fn nome(self) -> &'static str {
        match self {
            ParamKind::Entidade => "entidade",
            ParamKind::EntidadeOuVetor => "entidade ou vetor",
            ParamKind::Regiao => "região",
            ParamKind::Gatilho => "gatilho",
            ParamKind::Objetivo => "objetivo",
            ParamKind::Maquina => "máquina",
            ParamKind::Tag => "etiqueta",
            ParamKind::Material => "material",
            ParamKind::Variavel => "variável",
            ParamKind::Item => "item",
            ParamKind::Evento => "evento",
            ParamKind::Origem => "origem",
            ParamKind::Corrida => "corrida",
            ParamKind::Texto => "texto",
            ParamKind::Numero => "número",
            ParamKind::Valor => "valor",
        }
    }
}

/// Função embutida.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Func {
    /// `alive("x")`: a entidade existe e está viva.
    Alive,
    /// `dead("x")`: a entidade morreu ou não existe mais.
    Dead,
    /// `exists("x")`: a entidade está no mundo.
    Exists,
    /// `pos("x")`: posição (vetor).
    Pos,
    /// `distance(a, b)`: distância entre entidades ou vetores, m.
    Distance,
    /// `inside("ent", "regiao")`.
    Inside,
    /// `count_alive("tag")`: entidades vivas com a etiqueta.
    CountAlive,
    /// `count_in("tag", "regiao")`: entidades vivas com a etiqueta dentro da região.
    CountIn,
    /// `occupants("gatilho")`: quantas entidades estão dentro do gatilho.
    Occupants,
    /// `health("x")`: vida (propriedade `vida`; sem ela, 100 viva e 0 morta).
    Health,
    /// `dano_de("x")` ou `dano_de("x", "parte")`: dano do modelo, 0..1.
    DanoDe,
    /// `sujeira("x", "lama")`: quanto do canal cobre o modelo, 0..1.
    Sujeira,
    /// `molhado("x")`: quanto do modelo está molhado, 0..1.
    Molhado,
    /// `prop("x", "chave")`: propriedade de jogo da entidade.
    Prop,
    /// `var("nome")` ou `var("nome", padrao)`: variável de jogo (ausente = 0 ou o padrão).
    Var,
    /// `has("ent", "item")` ou `has("ent", "item", n)`.
    Has,
    /// `quantity("ent", "item")`.
    Quantity,
    /// `material_in("material", "regiao")`: massa do material dentro da região, kg.
    MaterialIn,
    /// `particles_in("material", "regiao")`: partículas do material dentro da região.
    ParticlesIn,
    /// `temperature_in("regiao")`: temperatura média das partículas na região (sem partículas:
    /// a do ar), °C.
    TemperatureIn,
    /// `water_depth("regiao")`: maior altura de coluna de líquido na região, m.
    WaterDepth,
    /// `moisture_in("regiao")`: umidade média (0..1) das partículas na região.
    MoistureIn,
    /// `burning_in("regiao")`: partículas em combustão na região.
    BurningIn,
    /// `time()`: tempo de simulação, s.
    Time,
    /// `step()`: passo da simulação.
    Step,
    /// `hour()`: hora do dia do relógio do mundo, 0..24.
    Hour,
    /// `objective("id")`: `"locked"`, `"active"`, `"done"` ou `"failed"`.
    Objective,
    /// `objectives_done()`: todos os objetivos obrigatórios concluídos.
    ObjectivesDone,
    /// `state("maquina")`: estado atual de uma máquina de estados.
    State,
    /// `event("tipo")` ou `event("tipo", "origem")`: houve o evento no último passo.
    Event,
    /// `deaths()`: mortes do jogador nesta partida.
    Deaths,
    /// `music()`: estado atual da música.
    Music,
    /// `dialog()`: id do diálogo ativo (vazio sem diálogo).
    Dialog,
    /// `ammo("ent")`: tiros no pente da arma empunhada (-1 = não gasta munição).
    Ammo,
    /// `weapon("ent")`: arma empunhada (vazio sem arma).
    Weapon,
    /// `sensor("id")`: o sensor de partículas está ativo.
    Sensor,
    /// `daytime()`: é dia, pelo ciclo da fase.
    Daytime,
    /// `race_position("ent", "corrida")`: posição (1 = primeiro; 0 = não corre).
    RacePosition,
    /// `race_lap("ent", "corrida")`: voltas completas.
    RaceLap,
    /// `race_finished("ent", "corrida")`: já chegou.
    RaceFinished,
    /// `race_time("corrida")`: tempo desde a largada, s.
    RaceTime,
    /// `random()`: sorteio determinístico em [0, 1).
    Random,
    /// `vec(x, y, z)`: vetor.
    Vec,
    /// `abs(x)`.
    Abs,
    /// `min(a, b)`.
    Min,
    /// `max(a, b)`.
    Max,
    /// `floor(x)`.
    Floor,
    /// `ceil(x)`.
    Ceil,
    /// `round(x)`.
    Round,
    /// `sqrt(x)`.
    Sqrt,
    /// `clamp(x, min, max)`.
    Clamp,
}

/// Assinatura de uma função.
#[derive(Clone, Copy, Debug)]
pub struct Assinatura {
    /// Função.
    pub func: Func,
    /// Nome na linguagem.
    pub nome: &'static str,
    /// Parâmetros.
    pub params: &'static [ParamKind],
    /// Quantos dos últimos parâmetros são opcionais.
    pub opcionais: usize,
    /// Tipo do resultado.
    pub retorno: Tipo,
    /// Descrição curta.
    pub doc: &'static str,
}

impl Assinatura {
    /// Mínimo de argumentos.
    pub fn min_args(&self) -> usize {
        self.params.len() - self.opcionais
    }

    /// Exemplo de uso (`has(entidade, item[, número])`).
    pub fn uso(&self) -> String {
        let mut s = format!("{}(", self.nome);
        for (i, p) in self.params.iter().enumerate() {
            if i == self.min_args() {
                s.push('[');
            }
            if i > 0 {
                s.push_str(", ");
            }
            s.push_str(p.nome());
        }
        if self.opcionais > 0 {
            s.push(']');
        }
        s.push(')');
        s
    }
}

use ParamKind as P;

/// Todas as funções da linguagem.
pub const FUNCOES: &[Assinatura] = &[
    Assinatura {
        func: Func::Alive,
        nome: "alive",
        params: &[P::Entidade],
        opcionais: 0,
        retorno: Tipo::Bool,
        doc: "a entidade existe e está viva",
    },
    Assinatura {
        func: Func::Dead,
        nome: "dead",
        params: &[P::Entidade],
        opcionais: 0,
        retorno: Tipo::Bool,
        doc: "a entidade morreu ou não existe mais",
    },
    Assinatura {
        func: Func::Exists,
        nome: "exists",
        params: &[P::Entidade],
        opcionais: 0,
        retorno: Tipo::Bool,
        doc: "a entidade está no mundo",
    },
    Assinatura {
        func: Func::Pos,
        nome: "pos",
        params: &[P::Entidade],
        opcionais: 0,
        retorno: Tipo::Vetor,
        doc: "posição da entidade (vetor com .x, .y, .z), m",
    },
    Assinatura {
        func: Func::Distance,
        nome: "distance",
        params: &[P::EntidadeOuVetor, P::EntidadeOuVetor],
        opcionais: 0,
        retorno: Tipo::Num,
        doc: "distância entre duas entidades ou pontos, m",
    },
    Assinatura {
        func: Func::Inside,
        nome: "inside",
        params: &[P::Entidade, P::Regiao],
        opcionais: 0,
        retorno: Tipo::Bool,
        doc: "a entidade está dentro da região (gatilho, checkpoint ou entidade com volume)",
    },
    Assinatura {
        func: Func::CountAlive,
        nome: "count_alive",
        params: &[P::Tag],
        opcionais: 0,
        retorno: Tipo::Num,
        doc: "quantas entidades vivas têm a etiqueta",
    },
    Assinatura {
        func: Func::CountIn,
        nome: "count_in",
        params: &[P::Tag, P::Regiao],
        opcionais: 0,
        retorno: Tipo::Num,
        doc: "quantas entidades vivas com a etiqueta estão dentro da região",
    },
    Assinatura {
        func: Func::Occupants,
        nome: "occupants",
        params: &[P::Gatilho],
        opcionais: 0,
        retorno: Tipo::Num,
        doc: "quantas entidades (do filtro do gatilho) estão dentro dele",
    },
    Assinatura {
        func: Func::Health,
        nome: "health",
        params: &[P::Entidade],
        opcionais: 0,
        retorno: Tipo::Num,
        doc: "vida da entidade (propriedade 'vida'; sem ela, 100 viva e 0 morta)",
    },
    Assinatura {
        func: Func::DanoDe,
        nome: "dano_de",
        params: &[P::Entidade, P::Texto],
        opcionais: 1,
        retorno: Tipo::Num,
        doc: "dano do modelo ou de uma parte solta dele, 0 (intacto) a 1 (perdido)",
    },
    Assinatura {
        func: Func::Sujeira,
        nome: "sujeira",
        params: &[P::Entidade, P::Texto],
        opcionais: 0,
        retorno: Tipo::Num,
        doc: "quanto cobre o modelo, 0..1: lama, poeira, molhado, fuligem, neve, arranhao ou extra",
    },
    Assinatura {
        func: Func::Molhado,
        nome: "molhado",
        params: &[P::Entidade],
        opcionais: 0,
        retorno: Tipo::Num,
        doc: "quanto do modelo está molhado, 0..1",
    },
    Assinatura {
        func: Func::Prop,
        nome: "prop",
        params: &[P::Entidade, P::Texto],
        opcionais: 0,
        retorno: Tipo::Qualquer,
        doc: "propriedade de jogo da entidade (ausente = 0)",
    },
    Assinatura {
        func: Func::Var,
        nome: "var",
        params: &[P::Variavel, P::Valor],
        opcionais: 1,
        retorno: Tipo::Qualquer,
        doc: "variável de jogo (ausente = 0 ou o padrão dado)",
    },
    Assinatura {
        func: Func::Has,
        nome: "has",
        params: &[P::Entidade, P::Item, P::Numero],
        opcionais: 1,
        retorno: Tipo::Bool,
        doc: "o inventário da entidade tem o item (ao menos n unidades)",
    },
    Assinatura {
        func: Func::Quantity,
        nome: "quantity",
        params: &[P::Entidade, P::Item],
        opcionais: 0,
        retorno: Tipo::Num,
        doc: "unidades do item no inventário da entidade",
    },
    Assinatura {
        func: Func::MaterialIn,
        nome: "material_in",
        params: &[P::Material, P::Regiao],
        opcionais: 0,
        retorno: Tipo::Num,
        doc: "massa do material dentro da região, kg",
    },
    Assinatura {
        func: Func::ParticlesIn,
        nome: "particles_in",
        params: &[P::Material, P::Regiao],
        opcionais: 0,
        retorno: Tipo::Num,
        doc: "partículas do material dentro da região",
    },
    Assinatura {
        func: Func::TemperatureIn,
        nome: "temperature_in",
        params: &[P::Regiao],
        opcionais: 0,
        retorno: Tipo::Num,
        doc: "temperatura média das partículas na região (sem partículas, a do ar), °C",
    },
    Assinatura {
        func: Func::WaterDepth,
        nome: "water_depth",
        params: &[P::Regiao],
        opcionais: 0,
        retorno: Tipo::Num,
        doc: "maior altura de coluna de líquido dentro da região, m",
    },
    Assinatura {
        func: Func::MoistureIn,
        nome: "moisture_in",
        params: &[P::Regiao],
        opcionais: 0,
        retorno: Tipo::Num,
        doc: "umidade média das partículas na região (sem partículas, a do ar), 0..1",
    },
    Assinatura {
        func: Func::BurningIn,
        nome: "burning_in",
        params: &[P::Regiao],
        opcionais: 0,
        retorno: Tipo::Num,
        doc: "partículas em combustão dentro da região",
    },
    Assinatura {
        func: Func::Time,
        nome: "time",
        params: &[],
        opcionais: 0,
        retorno: Tipo::Num,
        doc: "tempo de simulação decorrido, s",
    },
    Assinatura {
        func: Func::Step,
        nome: "step",
        params: &[],
        opcionais: 0,
        retorno: Tipo::Num,
        doc: "passo da simulação",
    },
    Assinatura {
        func: Func::Hour,
        nome: "hour",
        params: &[],
        opcionais: 0,
        retorno: Tipo::Num,
        doc: "hora do dia no relógio do mundo, 0..24",
    },
    Assinatura {
        func: Func::Objective,
        nome: "objective",
        params: &[P::Objetivo],
        opcionais: 0,
        retorno: Tipo::Texto,
        doc: "estado do objetivo: \"locked\", \"active\", \"done\" ou \"failed\"",
    },
    Assinatura {
        func: Func::ObjectivesDone,
        nome: "objectives_done",
        params: &[],
        opcionais: 0,
        retorno: Tipo::Bool,
        doc: "todos os objetivos obrigatórios foram concluídos",
    },
    Assinatura {
        func: Func::State,
        nome: "state",
        params: &[P::Maquina],
        opcionais: 0,
        retorno: Tipo::Texto,
        doc: "estado atual da máquina de estados",
    },
    Assinatura {
        func: Func::Event,
        nome: "event",
        params: &[P::Evento, P::Origem],
        opcionais: 1,
        retorno: Tipo::Bool,
        doc: "houve o evento (tipo exato, 'familia.' ou 'familia') no último passo, opcionalmente com a origem dada",
    },
    Assinatura {
        func: Func::Deaths,
        nome: "deaths",
        params: &[],
        opcionais: 0,
        retorno: Tipo::Num,
        doc: "mortes do jogador nesta partida",
    },
    Assinatura {
        func: Func::Music,
        nome: "music",
        params: &[],
        opcionais: 0,
        retorno: Tipo::Texto,
        doc: "estado atual da música",
    },
    Assinatura {
        func: Func::Dialog,
        nome: "dialog",
        params: &[],
        opcionais: 0,
        retorno: Tipo::Texto,
        doc: "id do diálogo ativo (vazio sem diálogo)",
    },
    Assinatura {
        func: Func::Ammo,
        nome: "ammo",
        params: &[P::Entidade],
        opcionais: 0,
        retorno: Tipo::Num,
        doc: "tiros no pente da arma empunhada (-1 = não gasta munição)",
    },
    Assinatura {
        func: Func::Weapon,
        nome: "weapon",
        params: &[P::Entidade],
        opcionais: 0,
        retorno: Tipo::Texto,
        doc: "arma empunhada (vazio sem arma)",
    },
    Assinatura {
        func: Func::Sensor,
        nome: "sensor",
        params: &[P::Regiao],
        opcionais: 0,
        retorno: Tipo::Bool,
        doc: "o sensor de partículas está ativo",
    },
    Assinatura {
        func: Func::Daytime,
        nome: "daytime",
        params: &[],
        opcionais: 0,
        retorno: Tipo::Bool,
        doc: "é dia, pelo ciclo da fase",
    },
    Assinatura {
        func: Func::RacePosition,
        nome: "race_position",
        params: &[P::Entidade, P::Corrida],
        opcionais: 0,
        retorno: Tipo::Num,
        doc: "posição na corrida (1 = primeiro; 0 = não corre)",
    },
    Assinatura {
        func: Func::RaceLap,
        nome: "race_lap",
        params: &[P::Entidade, P::Corrida],
        opcionais: 0,
        retorno: Tipo::Num,
        doc: "voltas completas na corrida",
    },
    Assinatura {
        func: Func::RaceFinished,
        nome: "race_finished",
        params: &[P::Entidade, P::Corrida],
        opcionais: 0,
        retorno: Tipo::Bool,
        doc: "já terminou a corrida",
    },
    Assinatura {
        func: Func::RaceTime,
        nome: "race_time",
        params: &[P::Corrida],
        opcionais: 0,
        retorno: Tipo::Num,
        doc: "tempo desde a largada, s",
    },
    Assinatura {
        func: Func::Random,
        nome: "random",
        params: &[],
        opcionais: 0,
        retorno: Tipo::Num,
        doc: "sorteio determinístico em [0, 1)",
    },
    Assinatura {
        func: Func::Vec,
        nome: "vec",
        params: &[P::Numero, P::Numero, P::Numero],
        opcionais: 0,
        retorno: Tipo::Vetor,
        doc: "vetor (x, y, z)",
    },
    Assinatura {
        func: Func::Abs,
        nome: "abs",
        params: &[P::Numero],
        opcionais: 0,
        retorno: Tipo::Num,
        doc: "valor absoluto",
    },
    Assinatura {
        func: Func::Min,
        nome: "min",
        params: &[P::Numero, P::Numero],
        opcionais: 0,
        retorno: Tipo::Num,
        doc: "menor de dois números",
    },
    Assinatura {
        func: Func::Max,
        nome: "max",
        params: &[P::Numero, P::Numero],
        opcionais: 0,
        retorno: Tipo::Num,
        doc: "maior de dois números",
    },
    Assinatura {
        func: Func::Floor,
        nome: "floor",
        params: &[P::Numero],
        opcionais: 0,
        retorno: Tipo::Num,
        doc: "arredonda para baixo",
    },
    Assinatura {
        func: Func::Ceil,
        nome: "ceil",
        params: &[P::Numero],
        opcionais: 0,
        retorno: Tipo::Num,
        doc: "arredonda para cima",
    },
    Assinatura {
        func: Func::Round,
        nome: "round",
        params: &[P::Numero],
        opcionais: 0,
        retorno: Tipo::Num,
        doc: "arredonda para o inteiro mais próximo",
    },
    Assinatura {
        func: Func::Sqrt,
        nome: "sqrt",
        params: &[P::Numero],
        opcionais: 0,
        retorno: Tipo::Num,
        doc: "raiz quadrada",
    },
    Assinatura {
        func: Func::Clamp,
        nome: "clamp",
        params: &[P::Numero, P::Numero, P::Numero],
        opcionais: 0,
        retorno: Tipo::Num,
        doc: "limita x ao intervalo [min, max]",
    },
];

impl Func {
    /// Assinatura da função.
    pub fn assinatura(self) -> &'static Assinatura {
        FUNCOES
            .iter()
            .find(|a| a.func == self)
            .unwrap_or(&FUNCOES[0])
    }

    /// Nome na linguagem.
    pub fn nome(self) -> &'static str {
        self.assinatura().nome
    }

    /// Função pelo nome.
    pub fn pelo_nome(nome: &str) -> Option<Func> {
        FUNCOES.iter().find(|a| a.nome == nome).map(|a| a.func)
    }
}

/// Distância de edição (Levenshtein) entre dois textos curtos.
pub(crate) fn distancia_edicao(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = vec![i + 1; b.len() + 1];
        for (j, cb) in b.iter().enumerate() {
            let custo = usize::from(ca != cb);
            cur[j + 1] = (prev[j] + custo).min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        prev = cur;
    }
    prev[b.len()]
}

/// Função de nome parecido (para "você quis dizer").
pub(crate) fn sugestao(nome: &str) -> Option<&'static str> {
    let alias = match nome {
        "vivo" | "is_alive" => Some("alive"),
        "morto" | "is_dead" => Some("dead"),
        "posicao" | "position" => Some("pos"),
        "distancia" | "dist" => Some("distance"),
        "dentro" | "in" | "within" => Some("inside"),
        "tem" | "possui" => Some("has"),
        "tempo" | "elapsed" => Some("time()"),
        "objetivo" => Some("objective"),
        "vida" | "hp" => Some("health"),
        "variavel" | "variable" => Some("var"),
        "temperatura" | "temp" => Some("temperature_in"),
        "agua" | "water" => Some("water_depth"),
        "aleatorio" | "rand" => Some("random"),
        _ => None,
    };
    if alias.is_some() {
        return alias;
    }
    FUNCOES
        .iter()
        .map(|a| (distancia_edicao(nome, a.nome), a.nome))
        .filter(|(d, n)| *d <= 2.max(n.len() / 3))
        .min_by_key(|(d, _)| *d)
        .map(|(_, n)| n)
}
