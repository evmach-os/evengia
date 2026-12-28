//! Constantes do solver. São as mesmas na CPU e na GPU: o cabeçalho WGSL é gerado a partir
//! daqui por [`wgsl_constants`], então mudar um valor muda os dois lados.

/// Compliance a partir da qual a restrição é considerada desligada (compliance "infinita").
pub const COMPLIANCE_OFF: f32 = 1.0e30;
/// Alcance de interação além do contato, em múltiplos de `r_i + r_j` (coesão granular, repulsão
/// de gás, calor e umidade). Também define o lado mínimo da célula da grade.
pub const INTERACTION_FACTOR: f32 = 1.25;
/// Raio do kernel do PBF em múltiplos do raio médio do par.
pub const FLUID_KERNEL_FACTOR: f32 = 3.5;
/// Relaxação (CFM) do PBF, relativa ao denominador de referência da rede em repouso.
pub const PBF_RELAXATION: f32 = 2.0;
/// Intensidade da correção de pressão artificial (instabilidade de tração).
pub const PBF_SCORR_K: f32 = 0.02;
/// Distância de referência da correção artificial, fração do raio do kernel.
pub const PBF_SCORR_DQ: f32 = 0.25;
/// Peso de uma partícula sólida vizinha na densidade de um líquido (fronteira), por volume dela sobre o
/// da partícula de líquido.
pub const PBF_SOLID_WEIGHT: f32 = 1.0;
/// Maior razão de volumes contada nesse peso (uma pedra enorme encosta num ponto só).
pub const PBF_SOLID_MAX: f32 = 8.0;
/// Comprimento capilar da água, m. A tensão superficial de uma partícula maior que ele cai com o quadrado
/// da razão (número de Bond): numa poça de metros ela praticamente não existe.
pub const CAPILLARY_LENGTH: f32 = 0.0027;
/// Alcance da adesão de um líquido a uma superfície, em raios além do contato.
pub const ADHESION_RANGE: f32 = 0.25;
/// Parte da velocidade relativa que um par de partículas de pasta desfaz por subpasso (Jacobi: cada uma
/// tem umas doze vizinhas encostadas).
pub const YIELD_SHARE: f32 = 0.125;
/// Altura de coluna (em raios) a partir da qual uma partícula de líquido conta como apoiada, para o limite
/// de escoamento: em queda livre não há em que se segurar.
pub const YIELD_SUPPORT: f32 = 0.5;
/// Aceleração, em múltiplos da gravidade, que a pressão pode dar a uma partícula de líquido além do que ela
/// já andava. O resto da correção de densidade só muda a posição: desfazer um amontoado (numa quina, ao
/// nascer) não pode virar um jato.
pub const PBF_MAX_ACCEL: f32 = 8.0;
/// Fração das partículas soltas de líquido e de grão que pode passar da condição CFL sem aumentar os
/// subpassos de todas: um respingo rápido não custa um passo inteiro mais caro (os colisores são contínuos).
pub const CFL_OUTLIERS: f32 = 0.005;
/// Fração da velocidade que um líquido quase parado (abaixo do dobro do limiar do sono) perde por
/// [`SHAPE_REF_DT`]. Num declive de 1° ele ainda escorre a quase 1 cm/s, então a superfície nivela.
pub const LIQUID_REST_DAMPING: f32 = 0.3;
/// Viscosidade XSPH mínima (estabilidade).
pub const XSPH_BASE: f32 = 0.02;
/// Viscosidade XSPH extra por unidade de `MaterialParams::viscosity`.
pub const XSPH_VISCOSITY: f32 = 0.45;
/// Tensão superficial dos líquidos, por unidade de coesão: fração da folga além do contato
/// fechada por iteração entre duas partículas da superfície. Só age na superfície (densidade
/// abaixo da de repouso, ver [`LIQUID_SURFACE_DENSITY`]) e só até o alcance de interação
/// (`INTERACTION_FACTOR × (r_i + r_j)`): puxar toda vizinha do kernel, também no meio da
/// água, fazia uma rede de molas e o líquido virava geleia (a coluna do `agua_barragem` não
/// desabava).
pub const LIQUID_COHESION: f32 = 0.05;
/// Elasticidade dos líquidos (coesão de volume, todas as vizinhas do kernel) por unidade de
/// `RheologyPoint::elasticity`: fração da folga além do contato fechada por `SHAPE_REF_DT`.
/// Gelatina, lama que segura a forma; a água tem elasticidade 0.
pub const LIQUID_ELASTICITY: f32 = 0.3;
/// Filme: água rasa encostada em algo sólido se mantém junta. Cada vizinha do kernel puxa (se passa de [`FILM_REST`]) ou
/// empurra (se está mais perto que o contato) com esta aceleração, em múltiplos da gravidade por raio de folga. Fraca de
/// propósito: a lâmina rompe fácil.
pub const FILM_PULL: f32 = 1.0;
/// Distância, em contatos, até onde o filme puxa. Puxadas até o contato, as gotas ocupavam menos chão do que cobriram ao
/// se espalhar, e o que faltava virava um vazio no meio da poça.
pub const FILM_REST: f32 = 1.3;
/// Densidade (relativa ao repouso) abaixo da qual a camada do chão é água rasa: a do fundo de um recipiente fica
/// logo abaixo de 1 e não pode ser puxada para os lados.
pub const FILM_DENSITY: f32 = 0.9;
/// Atrito do filme no que ele molha, parte turbulenta: tensão `FILM_DRAG × ρ v²`. É o do chão liso (0,004) numa lâmina de
/// 2,7 mm, que é o que uma partícula sozinha no chão representa, e não uma camada de `2r`.
pub const FILM_DRAG: f32 = 0.15;
/// Parte viscosa, 1/s: `3 ν / e²` da mesma lâmina de 2,7 mm. Cai com o quadrado da altura da água, `(2r / H)²`: segura o
/// miolo da poça, que corre devagar, e some sozinha em água funda.
pub const FILM_FRICTION: f32 = 0.4;
/// Densidade relativa abaixo da qual uma partícula de líquido conta como superfície: a tensão
/// superficial cresce de 0 (densidade 1) até o máximo (densidade 1 − este valor).
pub const LIQUID_SURFACE_DENSITY: f32 = 0.35;
/// Coesão entre grãos, por unidade de coesão efetiva.
pub const GRANULAR_COHESION: f32 = 0.35;
/// Relaxação sucessiva da média dos contatos (Jacobi): escala = min(1, ω / contatos).
pub const CONTACT_OMEGA: f32 = 1.5;
/// Atrito estático = atrito do material × fator (o dinâmico é o próprio atrito do material).
pub const STATIC_FRICTION_FACTOR: f32 = 1.3;
/// Folga relativa ao raio para considerar contato na fase de velocidades.
pub const CONTACT_SLOP: f32 = 0.05;
/// Arrasto do gás em direção à velocidade do vento, 1/s.
pub const GAS_DRAG: f32 = 2.5;
/// Razão máxima de empuxo (densidade do ar / densidade efetiva do gás).
pub const GAS_BUOYANCY_MAX: f32 = 3.0;
/// Amplitude da turbulência do gás, m/s².
pub const GAS_TURBULENCE: f32 = 1.5;
/// Repulsão suave entre partículas de gás (fração da sobreposição por subpasso).
pub const GAS_REPULSION: f32 = 0.08;
/// Coeficiente de arrasto do ar das partículas (esfera).
pub const AIR_DRAG_CD: f32 = 0.47;
/// Penetração aceita, em raios do grão, de um corpo solto pesado apoiado em grãos bem menores. Define os
/// subpassos dele e dos grãos em volta (`solver::carga`).
pub const LOAD_PENETRATION: f32 = 0.25;
/// Razão de raios a partir da qual a carga de um corpo solto sobre grãos é conferida.
pub const LOAD_RATIO: f32 = 4.0;
/// Teto de subpassos pedidos pela carga.
pub const LOAD_MAX_SUBSTEPS: u32 = 48;
/// Constante medida da penetração em regime: `pen / r = LOAD_K · (M / m) / (R / r) · g h² / r`.
pub const LOAD_K: f32 = 5.0;
/// Margem em volta de uma ilha com mais subpassos em que as partículas soltas a acompanham, m.
pub const FAST_HALO: f32 = 0.15;
/// Por quanto tempo o corpo rígido atingido por algo rápido guarda os subpassos da batida, s. Com menos de 0,08 s o muro
/// que balança sobre a quina ainda sente a troca.
pub const BATIDA_TEMPO: f32 = 0.1;
/// Condição CFL dos subpassos adaptativos: `v_max * h <= CFL * r_min`.
pub const CFL_FACTOR: f32 = 0.4;
/// Raio mínimo, m, das partículas de corpos estruturais (marcadas `NO_SELF_COLLIDE`: árvores,
/// construções, corpos) na condição CFL dos subpassos adaptativos. As pontas de galho (6 mm)
/// balançando no vento pediam 32 subpassos; presas pelas restrições do corpo, elas não
/// atravessam nada que importe na escala do próprio raio.
pub const CFL_BODY_MIN_RADIUS: f32 = 0.03;
/// Passo de referência da rigidez do shape matching (a rigidez é "por 1/60 s").
pub const SHAPE_REF_DT: f32 = 1.0 / 60.0;
/// Subpasso de referência da medida de fratura por impacto em grupos rígidos.
pub const FRACTURE_REF_H: f32 = 1.0 / 480.0;
/// Taxa de dano por excesso de deformação, 1/s.
pub const DAMAGE_STRAIN_RATE: f32 = 2.0;
/// Dano somado às duas partículas quando uma ligação quebra.
pub const DAMAGE_ON_BREAK: f32 = 0.25;
/// Variação de velocidade num impacto acima da qual há dano, m/s.
pub const DAMAGE_IMPACT_SPEED: f32 = 6.0;
/// Dano por m/s de variação de velocidade acima do limite.
pub const DAMAGE_IMPACT_RATE: f32 = 0.02;
/// Deformação de impacto (grupo rígido) acima da qual há dano por partícula.
pub const DAMAGE_IMPACT_STRAIN: f32 = 0.05;
/// Dano por unidade de deformação de impacto acima do limite.
pub const DAMAGE_IMPACT_STRAIN_RATE: f32 = 0.5;
/// Enfraquecimento: limite de quebra efetivo = limite × (1 - fator × dano).
pub const DAMAGE_WEAKEN: f32 = 0.5;
/// Deformação relativa de uma restrição ligada a uma partícula dormindo que a acorda.
pub const WAKE_STRAIN: f32 = 0.05;
/// Velocidade de aproximação de líquido que gera respingo, m/s.
pub const SPLASH_SPEED: f32 = 2.5;
/// Velocidade máxima de encurtamento da fibra, comprimentos ótimos por segundo.
pub const MUSCLE_VMAX: f32 = 10.0;
/// Largura da curva gaussiana força-comprimento ativa.
pub const MUSCLE_FL_WIDTH: f32 = 0.45;
/// Constante de forma da hipérbole de Hill (encurtamento).
pub const MUSCLE_AF: f32 = 0.25;
/// Força máxima relativa no alongamento excêntrico.
pub const MUSCLE_FV_ECC: f32 = 1.8;
/// Rigidez exponencial da força passiva.
pub const MUSCLE_KPE: f32 = 4.0;
/// Deformação da fibra em que a força passiva vale a força máxima.
pub const MUSCLE_E0: f32 = 0.6;
/// Coeficiente de convecção com o ambiente (sólidos e líquidos), W/(m²·K).
pub const H_CONV: f32 = 10.0;
/// Coeficiente de convecção com o ambiente para gases, W/(m²·K).
pub const H_CONV_GAS: f32 = 40.0;
/// Fração máxima do equilíbrio térmico de um par trocada por passo (estabilidade).
pub const THERMAL_MAX_FRACTION: f32 = 0.08;
/// Difusão de umidade entre materiais absorventes, 1/s.
pub const MOISTURE_DIFFUSION: f32 = 0.5;
/// Velocidade com que líquido em contato molha um material absorvente, 1/s.
pub const WETTING_RATE: f32 = 0.8;
/// Secagem base (evaporação na temperatura ambiente com ar seco), 1/s.
pub const EVAP_BASE: f32 = 0.002;
/// Secagem extra por calor (por 80 °C acima de 20 °C), 1/s.
pub const EVAP_HEAT: f32 = 0.02;
/// Calor latente de vaporização da água, J/kg.
pub const LATENT_HEAT: f32 = 2.26e6;
/// Fração de massa de água numa partícula com umidade 1.
pub const WATER_FRACTION: f32 = 0.2;
/// Velocidade máxima de separação que desfazer uma sobreposição pode deixar, m/s. A posição é corrigida
/// por inteiro; o limite vale na fase de velocidades.
pub const DEPENETRATION_SPEED: f32 = 1.0;
/// O mesmo para um grão, e o que a batida dele devolve no máximo se a restituição der menos, m/s: desfazer a sobreposição
/// do choque não o lança, nem o põe a pular até passar da borda de um recipiente que treme. Sem folga nenhuma, um grão
/// que cai entre outros nunca os afasta, e o monte fica em pé.
pub const GRAIN_SLACK: f32 = 0.3;
/// Sobreposição com um colisor parado, em raios, abaixo da qual quem foi posto dentro dele já saiu.
pub const SAIU: f32 = 0.01;
/// Sobreposição entre partículas do mesmo corpo, em raios, a partir da qual elas nasceram uma dentro da outra: tábuas e
/// pregos de uma construção que a escala esticou. Menos que isso é o aperto de duas peças encostadas.
pub const PECA_DENTRO: f32 = 0.1;
/// Fração por segundo com que o que não escoa sai da sobreposição que já tinha com um colisor parado: inteira a cada
/// subpasso até 240 por segundo (4 a 60 Hz) e, com subpassos mais curtos, no mesmo ritmo. Inteira também neles, ela
/// viraria uma velocidade tanto maior quanto mais curto o subpasso, e um muro parado pularia ao subir de subpassos.
pub const DEPENETRATION_RATE: f32 = 240.0;
/// Fração do que o atrito estático segura (`atrito × carga × h`, a carga sendo pelo menos o próprio peso)
/// abaixo da qual um sólido apoiado fica parado no lugar: o atrito de uma passada de Jacobi deixa um
/// resto de deslocamento que faria a pilha escorrer, tanto mais quanto mais carregada.
pub const REST_FACTOR: f32 = 0.35;
/// Penetração (fração do menor raio) que acorda uma partícula dormindo empurrada devagar.
pub const WAKE_PENETRATION: f32 = 0.1;
/// Diferença de temperatura com uma vizinha acordada que acorda a que dorme, °C.
pub const WAKE_HEAT: f32 = 20.0;
/// Diferença de saturação com uma vizinha acordada que acorda a que dorme.
pub const WAKE_MOISTURE: f32 = 0.1;
/// Fração máxima da massa de uma gota que um vizinho absorve por passo.
pub const WETTING_MAX_FRACTION: f32 = 0.02;
/// Raio mínimo de uma gota que molha, em múltiplos do raio de quem absorve.
pub const WETTING_MIN_RADIUS: f32 = 0.5;
/// Iterações da busca do ponto de entrada num colisor (colisão contínua).
pub const CCD_ITERS: u32 = 16;
/// Fração da distância andada por iteração da colisão contínua num campo de distância em grade.
pub const CAMPO_PASSO: f32 = 0.9;
/// Iterações máximas da extração de rotação (Müller et al. 2016).
pub const POLAR_ITERS: u32 = 12;
/// Vizinhos da lista base de cada partícula. Se houver mais, ficam os de superfície mais próxima, e os
/// pares que só o outro lado listou vão para uma lista de excedentes sem teto — igual na GPU.
pub const MAX_NEIGHBORS: usize = 64;
/// Folga da lista de vizinhos, em frações do raio: o raio da lista de um par é o alcance de
/// interação mais `NEIGHBOR_MARGIN × (r_i + r_j)`. A grade e as listas são refeitas no começo de
/// cada passo e, dentro do passo, só quando alguma partícula andou mais que
/// `NEIGHBOR_MARGIN × r_i` desde a última construção — assim nenhum par que entre no alcance fica
/// de fora (as interações conferem a distância real).
pub const NEIGHBOR_MARGIN: f32 = 0.25;
/// Folga mínima, m, de uma partícula que não colide com o próprio corpo (carne, osso, galho): a lista
/// dela só tem vizinhas de fora, então uma folga maior custa pouco e evita refazer listas quando o corpo
/// se mexe.
pub const BODY_MARGIN: f32 = 0.01;
/// Tamanho do workgroup das reduções por grupo (CPU usa a mesma ordem de soma).
pub const GROUP_WG: usize = 64;
/// Tamanho do workgroup dos kernels por partícula/restrição.
pub const WG: u32 = 128;
/// Lado da célula de agregação de eventos de impacto e respingo, m.
pub const EVENT_CELL: f32 = 0.5;
/// Máximo de eventos de impacto e de respingo por passo (cada).
pub const MAX_EVENTS_PER_STEP: usize = 128;
/// A cada quantos passos as restrições quebradas são compactadas.
pub const COMPACT_INTERVAL: u64 = 120;

/// Cabeçalho WGSL com as mesmas constantes (incluído antes dos kernels).
pub fn wgsl_constants() -> String {
    let f = [
        ("INTERACTION_FACTOR", INTERACTION_FACTOR),
        ("FLUID_KERNEL_FACTOR", FLUID_KERNEL_FACTOR),
        ("PBF_RELAXATION", PBF_RELAXATION),
        ("PBF_SCORR_K", PBF_SCORR_K),
        ("PBF_SCORR_DQ", PBF_SCORR_DQ),
        ("PBF_SOLID_WEIGHT", PBF_SOLID_WEIGHT),
        ("PBF_SOLID_MAX", PBF_SOLID_MAX),
        ("CAPILLARY_LENGTH", CAPILLARY_LENGTH),
        ("ADHESION_RANGE", ADHESION_RANGE),
        ("YIELD_SUPPORT", YIELD_SUPPORT),
        ("YIELD_SHARE", YIELD_SHARE),
        ("PBF_MAX_ACCEL", PBF_MAX_ACCEL),
        ("LIQUID_REST_DAMPING", LIQUID_REST_DAMPING),
        ("XSPH_BASE", XSPH_BASE),
        ("XSPH_VISCOSITY", XSPH_VISCOSITY),
        ("LIQUID_COHESION", LIQUID_COHESION),
        ("FILM_PULL", FILM_PULL),
        ("FILM_DENSITY", FILM_DENSITY),
        ("FILM_REST", FILM_REST),
        ("FILM_DRAG", FILM_DRAG),
        ("FILM_FRICTION", FILM_FRICTION),
        ("GRANULAR_COHESION", GRANULAR_COHESION),
        ("CONTACT_OMEGA", CONTACT_OMEGA),
        ("STATIC_FRICTION_FACTOR", STATIC_FRICTION_FACTOR),
        ("CONTACT_SLOP", CONTACT_SLOP),
        ("GAS_DRAG", GAS_DRAG),
        ("GAS_BUOYANCY_MAX", GAS_BUOYANCY_MAX),
        ("GAS_TURBULENCE", GAS_TURBULENCE),
        ("GAS_REPULSION", GAS_REPULSION),
        ("AIR_DRAG_CD", AIR_DRAG_CD),
        ("CFL_FACTOR", CFL_FACTOR),
        ("CFL_BODY_MIN_RADIUS", CFL_BODY_MIN_RADIUS),
        ("SHAPE_REF_DT", SHAPE_REF_DT),
        ("LIQUID_SURFACE_DENSITY", LIQUID_SURFACE_DENSITY),
        ("LIQUID_ELASTICITY", LIQUID_ELASTICITY),
        ("FLUIDITY_LIQUID", crate::material::FLUIDITY_LIQUID),
        ("FRACTURE_REF_H", FRACTURE_REF_H),
        ("DAMAGE_STRAIN_RATE", DAMAGE_STRAIN_RATE),
        ("DAMAGE_ON_BREAK", DAMAGE_ON_BREAK),
        ("DAMAGE_IMPACT_SPEED", DAMAGE_IMPACT_SPEED),
        ("DAMAGE_IMPACT_RATE", DAMAGE_IMPACT_RATE),
        ("DAMAGE_IMPACT_STRAIN", DAMAGE_IMPACT_STRAIN),
        ("DAMAGE_IMPACT_STRAIN_RATE", DAMAGE_IMPACT_STRAIN_RATE),
        ("DAMAGE_WEAKEN", DAMAGE_WEAKEN),
        ("WAKE_STRAIN", WAKE_STRAIN),
        ("SPLASH_SPEED", SPLASH_SPEED),
        ("MUSCLE_VMAX", MUSCLE_VMAX),
        ("MUSCLE_FL_WIDTH", MUSCLE_FL_WIDTH),
        ("MUSCLE_AF", MUSCLE_AF),
        ("MUSCLE_FV_ECC", MUSCLE_FV_ECC),
        ("MUSCLE_KPE", MUSCLE_KPE),
        ("MUSCLE_E0", MUSCLE_E0),
        ("H_CONV", H_CONV),
        ("H_CONV_GAS", H_CONV_GAS),
        ("THERMAL_MAX_FRACTION", THERMAL_MAX_FRACTION),
        ("MOISTURE_DIFFUSION", MOISTURE_DIFFUSION),
        ("WETTING_RATE", WETTING_RATE),
        ("EVAP_BASE", EVAP_BASE),
        ("EVAP_HEAT", EVAP_HEAT),
        ("LATENT_HEAT", LATENT_HEAT),
        ("WATER_FRACTION", WATER_FRACTION),
        ("NEIGHBOR_MARGIN", NEIGHBOR_MARGIN),
        ("BODY_MARGIN", BODY_MARGIN),
        ("COMPLIANCE_OFF", COMPLIANCE_OFF),
        ("DEPENETRATION_SPEED", DEPENETRATION_SPEED),
        ("GRAIN_SLACK", GRAIN_SLACK),
        ("SAIU", SAIU),
        ("PECA_DENTRO", PECA_DENTRO),
        ("DEPENETRATION_RATE", DEPENETRATION_RATE),
        ("REST_FACTOR", REST_FACTOR),
        ("CAMPO_PASSO", CAMPO_PASSO),
        ("FLUIDITY_SOLID", crate::material::FLUIDITY_SOLID),
        ("ACUM_ESCALA", super::contact::ACUM_ESCALA),
        ("WAKE_PENETRATION", WAKE_PENETRATION),
        ("WAKE_HEAT", WAKE_HEAT),
        ("WAKE_MOISTURE", WAKE_MOISTURE),
        ("WETTING_MAX_FRACTION", WETTING_MAX_FRACTION),
        ("WETTING_MIN_RADIUS", WETTING_MIN_RADIUS),
    ];
    let mut s =
        String::from("// Gerado por sim_core::solver::params::wgsl_constants — não editar.\n");
    for (name, v) in f {
        s.push_str(&format!("const {name}: f32 = {};\n", wgsl_f32(v)));
    }
    s.push_str(&format!("const MAX_NEIGHBORS: u32 = {}u;\n", MAX_NEIGHBORS));
    s.push_str(&format!("const POLAR_ITERS: u32 = {}u;\n", POLAR_ITERS));
    s.push_str(&format!("const CCD_ITERS: u32 = {}u;\n", CCD_ITERS));
    s.push_str(&format!("const GROUP_WG: u32 = {}u;\n", GROUP_WG));
    s.push_str(&format!("const WG: u32 = {}u;\n", WG));
    s
}

/// Literal WGSL exato de um f32 (sempre com ponto ou expoente).
pub fn wgsl_f32(v: f32) -> String {
    let s = format!("{v:?}");
    if s.contains('.') || s.contains('e') || s.contains("inf") || s.contains("NaN") {
        s
    } else {
        format!("{s}.0")
    }
}
